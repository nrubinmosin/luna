//! The Docker CLI is the only host process this transport owns. Closing it
//! drops the relay's connection, not the guest core or anything it started.

use crate::ipc::{self, GuestIdentity, Hello, Req, Res, Welcome};
use std::io::{self, Read};
use std::process::{Child, ChildStdin, ChildStdout};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

const HELLO_MAX: usize = 16 * 1024;
const STDERR_MAX: usize = 4096;

#[derive(Debug)]
pub(super) enum AttachError {
    Unavailable(String),
    Mismatch(Box<Welcome>),
}

/// Shared with the switching thread, which can close the local child while
/// the reader or writer is blocked. Only one caller can take and reap it.
#[derive(Clone)]
pub(super) struct RelayStop(Arc<Mutex<Option<Child>>>);

impl RelayStop {
    pub(super) fn close(&self) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut child) = slot.take() {
            let _ = child.kill();
            if let Err(e) = child.wait() {
                crate::log::warn("core", &format!("cannot reap the Docker relay: {e}"));
            }
        }
    }
}

pub(super) struct Relay {
    stop: RelayStop,
    diagnostics: Arc<Mutex<Vec<u8>>>,
    err: Option<std::thread::JoinHandle<()>>,
}

impl Relay {
    pub(super) fn open(mut child: Child) -> io::Result<(Self, ChildStdout, ChildStdin)> {
        let ends = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let mut relay = Self { stop: RelayStop(Arc::new(Mutex::new(Some(child)))), diagnostics: Arc::default(), err: None };
        let (Some(input), Some(output), Some(mut err)) = ends else {
            return Err(io::Error::other("Docker relay did not have three pipes"));
        };
        let diagnostics = Arc::clone(&relay.diagnostics);
        relay.err = Some(std::thread::Builder::new().name("luna-relay-stderr".into()).spawn(move || {
            let mut chunk = [0; 1024];
            while let Ok(n) = err.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut retained = diagnostics.lock().unwrap_or_else(|e| e.into_inner());
                let room = STDERR_MAX - retained.len();
                retained.extend_from_slice(&chunk[..n.min(room)]);
            }
        })?);
        Ok((relay, output, input))
    }

    pub(super) fn stop(&self) -> RelayStop {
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
        let task = std::thread::Builder::new()
            .name("luna-relay-hello".into())
            .spawn(move || {
                let welcome = greet(&mut reader, &mut writer, guest);
                let _ = send.send(welcome.map(|core| (reader, writer, core)));
            })
            .map_err(|e| AttachError::Unavailable(e.to_string()))?;
        let result = match receive.recv_timeout(within) {
            Ok(result) => result,
            Err(_) => Err(AttachError::Unavailable("the Docker relay did not finish its hello in time".into())),
        };
        if result.is_err() {
            self.close();
        }
        let _ = task.join();
        result.map_err(|error| match error {
            AttachError::Unavailable(why) => {
                let bytes = self.diagnostics.lock().unwrap_or_else(|e| e.into_inner());
                let detail: String =
                    String::from_utf8_lossy(&bytes).trim().chars().take(500).map(|c| if c.is_control() { ' ' } else { c }).collect();
                AttachError::Unavailable(if detail.is_empty() { why } else { format!("{why} ({detail})") })
            }
            other => other,
        })
    }

    fn close(&mut self) {
        self.stop.close();
        if let Some(drain) = self.err.take() {
            let _ = drain.join();
        }
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.close();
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
    let core = handshake.map_err(|e| AttachError::Unavailable(e.to_string()))?;
    if !guest.accepts(&core) || core.refused.is_some() {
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

    fn child(slow: bool) -> Child {
        use std::process::{Command, Stdio};
        #[cfg(windows)]
        let mut cmd = {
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
        let mut cmd = {
            let mut cmd = Command::new("sleep");
            cmd.arg(if slow { "30" } else { "0" });
            cmd
        };
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
    }

    #[test]
    fn slow_relay_hello_is_cancelled_and_reaped() {
        let (mut relay, r, w) = Relay::open(child(true)).unwrap();
        let start = std::time::Instant::now();
        let result = relay.hello(r, w, GuestIdentity::expected("0".repeat(32)), Duration::from_millis(100));
        assert!(matches!(result, Err(AttachError::Unavailable(why)) if why.contains("in time")));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(relay.stop.0.lock().unwrap().is_none());
    }

    #[test]
    fn dead_relay_is_reaped_without_stopping_guest() {
        let mut guest = child(true);
        let (mut relay, r, w) = Relay::open(child(false)).unwrap();
        let result = relay.hello(r, w, GuestIdentity::expected("0".repeat(32)), Duration::from_secs(5));
        let reaped = relay.stop.0.lock().unwrap().is_none();
        let guest_alive = matches!(guest.try_wait(), Ok(None));
        let _ = guest.kill();
        let _ = guest.wait();
        assert!(matches!(result, Err(AttachError::Unavailable(why)) if !why.contains("in time")));
        assert!(reaped && guest_alive);
    }
}
