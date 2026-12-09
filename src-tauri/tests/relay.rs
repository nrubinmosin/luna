//! Real guest processes in the Linux test environment. No Docker engine,
//! accounts in use, or provider executables are needed here.
#![cfg(all(target_os = "linux", luna_test))]

use serde_json::{json, Value};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{chown, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);
// A fork in another test can briefly hold a copy's writable fd open,
// even with close-on-exec. Let the fixture copies and their execs run apart.
static PROCESS_TESTS: Mutex<()> = Mutex::new(());

struct Guest {
    dir: PathBuf,
    uid: u32,
    gid: u32,
}

impl Guest {
    fn new() -> Self {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let scratch = std::env::temp_dir().join(format!("lr-{:x}", u64::from_ne_bytes(nonce)));
        fs::create_dir(&scratch).unwrap();
        fs::set_permissions(&scratch, fs::Permissions::from_mode(0o711)).unwrap();
        let dir = scratch.join("test-build");
        fs::create_dir(&dir).unwrap();
        // The build container runs its checks as root. The guest process,
        // like the deployed one, runs as an ordinary user.
        // SAFETY: these getters have no preconditions.
        let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
        let (uid, gid) = if uid == 0 { (1000, 1000) } else { (uid, gid) };
        let guest = Self { dir, uid, gid };
        guest.own(&guest.dir, 0o700);
        let exe = guest.dir.join("luna");
        if fs::hard_link(env!("CARGO_BIN_EXE_luna"), &exe).is_err() {
            fs::copy(env!("CARGO_BIN_EXE_luna"), &exe).unwrap();
        }
        guest
    }

    fn own(&self, path: &Path, mode: u32) {
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            chown(path, Some(self.uid), Some(self.gid)).unwrap();
        }
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn discovery(&self) -> Option<Value> {
        serde_json::from_slice(&fs::read(self.dir.join("core/core.json")).ok()?).ok()
    }

    fn command(&self, exe: &Path) -> Command {
        let mut cmd = Command::new(exe);
        cmd.current_dir(&self.dir).env_clear().env("HOME", &self.dir).env("PATH", "/usr/bin:/bin");
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            cmd.uid(self.uid).gid(self.gid);
        }
        cmd
    }

    fn connection(&self, gated: bool) -> Relay {
        let mut cmd = self.command(&self.dir.join("luna"));
        cmd.arg("relay");
        if gated {
            cmd.env("LUNA_TEST_RELAY_START_GATE", "1");
        }
        Relay::new(cmd)
    }

    fn release_start_gate(&self, gate: &Path, a: &Relay, b: &Relay) {
        let deadline = Instant::now() + WAIT;
        let ready = |relay: &Relay| gate.join(format!("ready-{}", relay.process.id())).is_file();
        while !ready(a) || !ready(b) {
            assert!(Instant::now() < deadline, "both relays must reach the start gate");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(self.discovery().is_none(), "neither contender should have started the core");
        fs::write(gate.join("go"), []).unwrap();
    }

    fn stand_in(&self) -> (PathBuf, PathBuf) {
        let mut account = self.dir.clone();
        for component in ["accounts", "anthropic", "relay"] {
            account.push(component);
            fs::create_dir(&account).unwrap();
            self.own(&account, 0o700);
        }
        let project = self.dir.join("project");
        fs::create_dir(&project).unwrap();
        self.own(&project, 0o700);
        // The baseline stand-in is selected after managed CLI resolution.
        // Give that resolver a local, inert version slot, with no downloads.
        let cli = self.dir.join("claude-cli");
        let version = "999.0.0";
        let slot = cli.join("versions").join(version);
        fs::create_dir_all(&slot).unwrap();
        self.own(&cli, 0o700);
        self.own(&cli.join("versions"), 0o700);
        self.own(&slot, 0o700);
        fs::write(slot.join("claude"), b"#!/bin/sh\nexit 99\n").unwrap();
        self.own(&slot.join("claude"), 0o700);
        fs::write(cli.join("current"), version).unwrap();
        self.own(&cli.join("current"), 0o600);
        let marker = account.join("luna-test-command.json");
        fs::write(&marker, json!({"program":"/bin/sh","args":["-c", "echo relay-session-marker-$$; exec sleep 120"]}).to_string()).unwrap();
        self.own(&marker, 0o600);
        (account, project)
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        // Failure cleanup only. Signal only the process running this test's
        // copied executable, never a PID merely named by a file.
        if let Some(pid) = self.discovery().and_then(|d| d["pid"].as_u64()).and_then(|p| i32::try_from(p).ok()).filter(|&p| p > 0) {
            let exe = self.dir.join("luna");
            // A root test container can lack CAP_SYS_PTRACE for the
            // UID-1000 process's exe link. Its exact argv is still visible.
            if fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|line| {
                let mut argv = line.split(|&b| b == 0);
                argv.next() == Some(exe.as_os_str().as_encoded_bytes()) && argv.next() == Some(b"--core")
            }) {
                // SAFETY: this is the core spawned for this test.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
        let _ = fs::remove_dir_all(&self.dir);
        let _ = fs::remove_dir(self.dir.parent().unwrap());
    }
}

struct Relay {
    process: Child,
    input: Option<ChildStdin>,
    output: Receiver<io::Result<(u8, Value)>>,
}

impl Relay {
    fn new(mut cmd: Command) -> Self {
        let mut process = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let input = process.stdin.take();
        let mut stdout = process.stdout.take().unwrap();
        let (tx, output) = channel();
        std::thread::spawn(move || loop {
            let frame = read_frame(&mut stdout);
            let ended = frame.is_err();
            if tx.send(frame).is_err() || ended {
                break;
            }
        });
        Self { process, input, output }
    }

    fn send(&mut self, id: u64, cmd: &str, args: Value) {
        let bytes = serde_json::to_vec(&json!({"id":id,"cmd":cmd,"args":args})).unwrap();
        let input = self.input.as_mut().unwrap();
        input.write_all(&(bytes.len() as u32).to_le_bytes()).unwrap();
        input.write_all(&[1]).unwrap();
        input.write_all(&bytes).unwrap();
    }

    fn hello(&mut self) {
        self.send(1, "hello", json!({"proto":2,"role":"ui"}));
    }

    fn response(&self, id: u64) -> Value {
        self.find(|kind, body| {
            (kind == 2 && body["id"] == id).then(|| body.get("ok").unwrap_or_else(|| panic!("request failed: {body}")).clone())
        })
    }

    fn find<T>(&self, mut check: impl FnMut(u8, Value) -> Option<T>) -> T {
        let deadline = Instant::now() + WAIT;
        loop {
            let (kind, body) = self.output.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap().unwrap();
            if let Some(got) = check(kind, body) {
                return got;
            }
        }
    }

    fn wait(&mut self) {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.process.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                return;
            }
            assert!(Instant::now() < deadline, "relay did not exit");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn stdout_eof(&self) {
        // The core must not inherit either relay's stdout pipe.
        let deadline = Instant::now() + WAIT;
        loop {
            if let Err(e) = self.output.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap() {
                assert_eq!(e.kind(), io::ErrorKind::UnexpectedEof);
                break;
            }
        }
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn read_frame(reader: &mut impl Read) -> io::Result<(u8, Value)> {
    let mut head = [0; 5];
    if reader.read(&mut head[..1])? == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "relay stdout closed"));
    }
    reader.read_exact(&mut head[1..]).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    if len > 8 << 20 {
        return Err(io::Error::other(format!("not a protocol header: {head:?}")));
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok((head[4], serde_json::from_slice(&body)?))
}

#[test]
fn relay_concurrent_starts_share_one_core_and_reattach_to_its_live_session() {
    let _test = PROCESS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let guest = Guest::new();
    let (account, project) = guest.stand_in();
    let gate = guest.dir.join("relay-start-gate");
    fs::create_dir(&gate).unwrap();
    guest.own(&gate, 0o700);
    let mut a = guest.connection(true);
    let mut b = guest.connection(true);
    a.hello();
    b.hello();
    guest.release_start_gate(&gate, &a, &b);
    let first = a.response(1);
    let second = b.response(1);
    assert_eq!(first["pid"], second["pid"]);
    assert_eq!(first["started"], second["started"]);
    assert!(first["refused"].is_null(), "{first}");
    let discovery = guest.discovery().unwrap();
    assert_eq!(discovery["pid"], first["pid"]);
    assert!(discovery["startTicks"].is_u64(), "{discovery}");
    assert!(discovery["bootId"].is_string(), "{discovery}");
    b.input.take();
    b.wait();
    b.stdout_eof();

    let args = json!({
        "id":"relay-test-chat","folder":project,"accountPath":account,"model":"claude-sonnet-5",
        "effort":"medium","permissionMode":"default","worktree":false
    });
    a.send(2, "ensure_claude_session", args.clone());
    // The marker includes the stand-in's PID, so a replacement is visible
    // even if it runs the same command and supplies the same fixed prefix.
    let mut output = String::new();
    let marker = a.find(|kind, frame| {
        if kind == 2 && frame["id"] == 2 {
            assert!(frame.get("ok").is_some(), "starting the stand-in failed: {frame}");
        } else if kind == 3 && frame["payload"]["id"] == "relay-test-chat" {
            output.push_str(frame["payload"]["data"].as_str()?);
            let (line, _) = output.split_once('\n')?;
            let pid = line.trim().strip_prefix("relay-session-marker-")?.parse::<u32>().ok()?;
            return Some(format!("relay-session-marker-{pid}"));
        }
        None
    });
    a.input.take();
    a.wait();
    a.stdout_eof();

    let mut c = guest.connection(false);
    c.hello();
    let again = c.response(1);
    assert_eq!(again["pid"], first["pid"]);
    assert_eq!(again["started"], first["started"]);
    assert_eq!(again["sessions"], 1);
    assert_eq!(guest.discovery().unwrap(), discovery);
    c.send(2, "ensure_claude_session", args);
    assert!(c.response(2)["backlog"].as_str().unwrap().contains(&marker));
    c.send(3, "shutdown", json!({}));
    c.wait(); // The host stdin stays open, but EOF on the core ends the relay.
    assert!(guest.discovery().is_none());
}

#[test]
fn relay_recovers_discovery_when_the_pid_now_belongs_to_another_uid() {
    // The Linux test container runs the harness as root and the relay as UID
    // 1000, so its signal-0 check against this process is actually denied.
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("requires a Linux test harness that can launch a different UID");
        return;
    }
    let _test = PROCESS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let guest = Guest::new();
    let pid = std::process::id();
    let permission = guest.command(Path::new("/bin/kill")).args(["-0", &pid.to_string()]).output().unwrap();
    assert!(!permission.status.success() && String::from_utf8_lossy(&permission.stderr).contains("not permitted"), "{permission:?}");
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let ticks = stat.rsplit_once(')').unwrap().1.split_ascii_whitespace().nth(19).unwrap().parse::<u64>().unwrap();
    let dir = guest.dir.join("core");
    fs::create_dir(&dir).unwrap();
    guest.own(&dir, 0o700);
    let file = dir.join("core.json");
    let stale = json!({
        "pid":pid,"createdMs":0,"startTicks":ticks + 1,"bootId":boot.trim(),
        "proto":2,"endpoint":"core-0102030405060708.sock"
    });
    fs::write(&file, stale.to_string()).unwrap();
    guest.own(&file, 0o600);
    let mut relay = guest.connection(false);
    relay.hello();
    let found = relay.response(1);
    assert_ne!(found["pid"], pid);
    relay.send(2, "shutdown", json!({}));
    relay.wait();
    relay.stdout_eof();
}
