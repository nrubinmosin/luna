//! The Docker CLI is the only host process this transport owns. Closing it
//! drops the relay's connection, not the guest core or anything it started.

use crate::ipc::{self, GuestIdentity, Hello, Req, Res, Welcome};
use std::io::{self, Read};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

const HELLO_MAX: usize = 16 * 1024;
const STDERR_MAX: usize = 4096;
/// How long the end of a killed relay's stderr is waited for, for its reason.
const LAST_WORDS: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub(super) enum AttachError {
    Changed,
    StoppedAfterOutage(Option<String>),
    Unavailable(String),
    Hello { message: String, reason: &'static str },
    Mismatch(Box<Welcome>),
}

impl From<crate::environments::driver::RelayError> for AttachError {
    fn from(error: crate::environments::driver::RelayError) -> Self {
        use crate::environments::driver::RelayError;
        match error {
            RelayError::Changed => Self::Changed,
            RelayError::Unavailable(why) => Self::Unavailable(why),
        }
    }
}

/// Shared with the switching thread, which can close the local child while
/// the reader or writer is blocked. Only one caller can take it.
#[derive(Clone)]
pub(crate) struct RelayStop(Arc<Mutex<Option<Process>>>);

struct Process {
    child: Child,
    #[cfg(windows)]
    job: crate::procs::KillJob,
    /// What the reaping of a test's child waits for.
    #[cfg(test)]
    held: Option<mpsc::Receiver<()>>,
}

impl Process {
    fn spawn(mut command: Command) -> io::Result<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0004); // CREATE_NO_WINDOW | CREATE_SUSPENDED
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[allow(unused_mut)]
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        #[cfg(windows)]
        let job = match crate::procs::KillJob::new().and_then(|job| {
            job.assign(child.id())?;
            Ok(job)
        }) {
            Ok(job) if crate::procs::resume_primary(&child).is_ok() => job,
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::other("cannot supervise the Docker relay process tree"));
            }
        };
        Ok(Self {
            child,
            #[cfg(windows)]
            job,
            #[cfg(test)]
            held: None,
        })
    }

    /// Kills it and waits for nothing: a killed process can take long to end,
    /// and the caller may hold a lock. A thread of its own reaps it.
    fn close(mut self) {
        #[cfg(windows)]
        drop(self.job);
        #[cfg(unix)]
        // The freshly spawned group leader has not been reaped. This is
        // our host child's group, never an identity from the guest.
        unsafe {
            libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL);
        }
        let _ = self.child.kill();
        let reap = move || {
            #[cfg(test)]
            let _ = self.held.map(|held| held.recv());
            if let Err(e) = self.child.wait() {
                crate::log::warn("core", &format!("cannot reap the Docker relay: {e}"));
            }
        };
        if let Err(e) = std::thread::Builder::new().name("luna-relay-reap".into()).spawn(reap) {
            crate::log::warn("core", &format!("cannot reap the Docker relay: {e}"));
        }
    }
}

impl RelayStop {
    #[cfg(all(luna_test, windows))]
    pub(super) fn open(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    pub(crate) fn close(&self) {
        let process = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(process) = process {
            process.close();
        }
    }
}

pub(crate) struct Relay {
    stop: RelayStop,
    diagnostics: Arc<Mutex<Vec<u8>>>,
    /// Disconnected once stderr has ended.
    err: Option<mpsc::Receiver<()>>,
}

impl Relay {
    pub(crate) fn spawn(command: Command) -> io::Result<(Self, ChildStdout, ChildStdin)> {
        let mut process = Process::spawn(command)?;
        let child = &mut process.child;
        let ends = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let mut relay = Self { stop: RelayStop(Arc::new(Mutex::new(Some(process)))), diagnostics: Arc::default(), err: None };
        let (Some(input), Some(output), Some(mut err)) = ends else {
            return Err(io::Error::other("Docker relay did not have three pipes"));
        };
        let diagnostics = Arc::clone(&relay.diagnostics);
        let (reading, ended) = mpsc::channel();
        std::thread::Builder::new().name("luna-relay-stderr".into()).spawn(move || {
            let _reading: mpsc::Sender<()> = reading;
            let mut chunk = [0; 1024];
            while let Ok(n) = err.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut retained = diagnostics.lock().unwrap_or_else(|e| e.into_inner());
                let room = STDERR_MAX - retained.len();
                retained.extend_from_slice(&chunk[..n.min(room)]);
            }
        })?;
        relay.err = Some(ended);
        Ok((relay, output, input))
    }

    pub(crate) fn stop(&self) -> RelayStop {
        self.stop.clone()
    }

    /// Bounds the entire exchange rather than the time between reads. Killing
    /// the local pipe owner cancels a stalled read or write, including a
    /// relay that sent only part of its first frame.
    pub(super) fn hello(
        &mut self,
        mut reader: ChildStdout,
        mut writer: ChildStdin,
        guest: GuestIdentity,
        within: Duration,
    ) -> Result<(ChildStdout, ChildStdin, Welcome), AttachError> {
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("luna-relay-hello".into())
            .spawn(move || {
                let welcome = greet(&mut reader, &mut writer, guest);
                let _ = send.send(welcome.map(|core| (reader, writer, core)));
            })
            .map_err(|e| AttachError::Unavailable(e.to_string()))?;
        let result = match receive.recv_timeout(within) {
            Ok(result) => result,
            Err(_) => Err(AttachError::Hello {
                message: "the Docker relay did not finish its hello in time".into(),
                reason: "the relay hello timed out",
            }),
        };
        if result.is_err() {
            self.stop.close();
            if let Some(err) = self.err.take() {
                let _ = err.recv_timeout(LAST_WORDS);
            }
        }
        result.map_err(|error| match error {
            AttachError::Hello { message, reason } => {
                let bytes = self.diagnostics.lock().unwrap_or_else(|e| e.into_inner());
                let detail: String =
                    String::from_utf8_lossy(&bytes).trim().chars().take(500).map(|c| if c.is_control() { ' ' } else { c }).collect();
                AttachError::Hello { message: if detail.is_empty() { message } else { format!("{message} ({detail})") }, reason }
            }
            other => other,
        })
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop.close();
    }
}

fn greet(reader: &mut impl Read, writer: &mut impl io::Write, guest: GuestIdentity) -> Result<Welcome, AttachError> {
    let handshake = (|| -> io::Result<Welcome> {
        let args = serde_json::to_value(Hello {
            proto: ipc::PROTO,
            role: "guest-ui".into(),
            fingerprint: Some(env!("LUNA_CORE_FP").into()),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            guest: Some(guest.clone()),
        })?;
        ipc::send(writer, ipc::REQ, &Req { id: 1, cmd: "hello".into(), args })?;
        let (kind, bytes) = ipc::read_frame_within(reader, HELLO_MAX)?;
        let res: Res = serde_json::from_slice(&bytes)?;
        if kind != ipc::RES || res.id != 1 {
            return Err(io::Error::other("invalid response to the Docker relay hello"));
        }
        match (res.ok, res.err) {
            (Some(ok), None) => Ok(serde_json::from_value(ok)?),
            _ => Err(io::Error::other("the guest core refused its hello")),
        }
    })();
    let core = handshake.map_err(|e| AttachError::Hello {
        message: e.to_string(),
        reason: match e.kind() {
            io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe => "the relay closed during hello",
            io::ErrorKind::InvalidData => "the relay sent an invalid hello",
            _ => "the relay hello failed",
        },
    })?;
    if !core.has_incarnation() || !guest.accepts(&core) || core.refused.is_some() {
        return Err(AttachError::Mismatch(Box::new(core)));
    }
    Ok(core)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_hello_mismatch_sends_no_commands() {
        let id = GuestIdentity::expected("0123456789abcdef0123456789abcdef".into());
        let mut welcome = Welcome::of_this_process(0);
        welcome.guest = Some(id.clone());
        welcome.sessions = 1;
        // A release-only bump deliberately leaves the fingerprint unchanged.
        welcome.version = "0.0.0".into();
        let reply = ipc::encode(ipc::RES, &Res { id: 1, ok: Some(serde_json::to_value(welcome).unwrap()), err: None }).unwrap();
        let mut sent = Vec::new();
        assert!(matches!(greet(&mut reply.as_slice(), &mut sent, id), Err(AttachError::Mismatch(core)) if core.sessions == 1));
        let mut sent = sent.as_slice();
        let hello: Req = ipc::recv(&mut sent, ipc::REQ).unwrap();
        assert_eq!(hello.cmd, "hello");
        assert!(sent.is_empty());
    }

    fn child_command(slow: bool) -> Command {
        #[cfg(windows)]
        let cmd = {
            use std::os::windows::process::CommandExt;
            let mut cmd = Command::new("powershell.exe");
            cmd.creation_flags(0x0800_0000).args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                if slow { "Start-Sleep -Seconds 30" } else { "exit 0" },
            ]);
            cmd
        };
        #[cfg(unix)]
        let cmd = {
            let mut cmd = Command::new("sleep");
            cmd.arg(if slow { "30" } else { "0" });
            cmd
        };
        cmd
    }

    #[test]
    fn slow_relay_hello_is_cancelled_and_reaped() {
        let (mut relay, r, w) = Relay::spawn(child_command(true)).unwrap();
        let start = std::time::Instant::now();
        let result = relay.hello(r, w, GuestIdentity::expected("0".repeat(32)), Duration::from_millis(100));
        assert!(matches!(result, Err(AttachError::Hello { reason: "the relay hello timed out", .. })));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(relay.stop.0.lock().unwrap().is_none());
    }

    /// It is ended under locks that others wait for, and a killed process may
    /// not go for as long as the system holds it.
    #[test]
    fn a_relay_is_ended_without_a_wait_for_its_process_to_go() {
        let (relay, _r, _w) = Relay::spawn(child_command(true)).unwrap();
        let (go, held) = mpsc::channel();
        relay.stop.0.lock().unwrap().as_mut().unwrap().held = Some(held);
        let (done, ended) = mpsc::channel();
        std::thread::spawn(move || {
            relay.stop().close();
            drop(relay);
            done.send(()).unwrap();
        });
        let ended = ended.recv_timeout(Duration::from_secs(5));
        go.send(()).expect("it is reaped all the same");
        ended.expect("ending the relay waited for its process");
    }

    #[test]
    fn dead_relay_is_reaped_without_stopping_guest() {
        let mut guest = child_command(true).spawn().unwrap();
        let (mut relay, r, w) = Relay::spawn(child_command(false)).unwrap();
        let result = relay.hello(r, w, GuestIdentity::expected("0".repeat(32)), Duration::from_secs(5));
        let reaped = relay.stop.0.lock().unwrap().is_none();
        let guest_alive = matches!(guest.try_wait(), Ok(None));
        let _ = guest.kill();
        let _ = guest.wait();
        assert!(matches!(result, Err(AttachError::Hello { reason, .. }) if reason != "the relay hello timed out"));
        assert!(reaped && guest_alive);
    }

    #[test]
    fn relay_cancel_ends_descendants_that_keep_its_pipes() {
        #[cfg(windows)]
        let command = {
            use std::os::windows::process::CommandExt;
            let mut command = Command::new("cmd.exe");
            command.args(["/D", "/C"]).raw_arg("ping.exe -n 31 127.0.0.1 1>&2");
            command
        };
        #[cfg(unix)]
        let command = {
            let mut command = Command::new("sh");
            command.args(["-c", "(printf holding >&2; sleep 30) & wait"]);
            command
        };
        let (mut relay, r, w) = Relay::spawn(command).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while relay.diagnostics.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!relay.diagnostics.lock().unwrap().is_empty());
        let stop = relay.stop();
        let worker = std::thread::spawn(move || relay.hello(r, w, GuestIdentity::expected("0".repeat(32)), Duration::from_secs(10)));
        let start = std::time::Instant::now();
        stop.close();
        assert!(worker.join().unwrap().is_err());
        assert!(start.elapsed() < Duration::from_secs(4));
    }
}
