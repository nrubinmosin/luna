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

const START: &str = "cccccccccccccccccccccccccccccccc";

fn seed() -> Value {
    use sha2::{Digest, Sha256};
    let payload = json!({
        "maxHelpers":7,"agentBlockedAccounts":[],"delegateAutoCompactTokens":0,"copyOnSelect":"off",
        "library":{"instructions":{"notes":["all"]},"audience":{"instructions":{"notes":"chats"}}}
    })
    .to_string();
    let hash = format!("{:x}", Sha256::digest(payload.as_bytes()));
    let library = json!({"source":"b".repeat(64),"items":{},"hashes":{}});
    let revision = format!("{:x}", Sha256::digest(serde_json::to_vec(&json!(["b".repeat(64), {}, []])).unwrap()));
    json!({"startId":START,"environment":"0123456789abcdef0123456789abcdef","library":library,"snapshot":{
        "version":4,"coordinator":"a".repeat(32),"payload":payload,"drainEpoch":null,
        "desired":{"settings":{"hash":hash,"sequence":1},"library":revision}
    }})
}

struct Guest {
    dir: PathBuf,
    scratch: PathBuf,
    volume: Option<PathBuf>,
    uid: u32,
    gid: u32,
}

impl Guest {
    fn new() -> Self {
        Self::at(&std::env::temp_dir(), false)
    }

    fn at(base: &Path, docker: bool) -> Self {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let suffix = if docker { "-luna-test" } else { "" };
        let scratch = base.join(format!("lr-{:x}{suffix}", u64::from_ne_bytes(nonce)));
        fs::create_dir(&scratch).unwrap();
        fs::set_permissions(&scratch, fs::Permissions::from_mode(0o711)).unwrap();
        let volume = docker.then(|| scratch.join("_data"));
        let dir = volume.as_ref().map_or_else(|| scratch.join("test-build"), |volume| volume.join(".luna"));
        if let Some(volume) = &volume {
            fs::create_dir(volume).unwrap();
            fs::set_permissions(volume, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::create_dir(&dir).unwrap();
        // The build container runs its checks as root. The guest process,
        // like the deployed one, runs as an ordinary user.
        // SAFETY: these getters have no preconditions.
        let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
        let (uid, gid) = if uid == 0 { (1000, 1000) } else { (uid, gid) };
        let guest = Self { dir, scratch, volume, uid, gid };
        guest.own(&guest.dir, 0o700);
        if let Some(volume) = &guest.volume {
            guest.own(volume, 0o700);
            let work = volume.join("projects");
            fs::create_dir(&work).unwrap();
            guest.own(&work, 0o700);
        }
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
        cmd.current_dir(&self.dir).env_clear().env("HOME", self.volume.as_ref().unwrap_or(&self.dir)).env("PATH", "/usr/bin:/bin");
        if self.volume.is_some() {
            cmd.env("LUNA_DOCKER_PROXY", "2");
        }
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            cmd.uid(self.uid).gid(self.gid);
        }
        cmd
    }

    fn connection(&self, gated: bool) -> Relay {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let id = format!("{:032x}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let mut cmd = self.command(&self.dir.join("luna"));
        if let Some(volume) = &self.volume {
            cmd.args(["relay-seeded", &id]);
            cmd.env("LUNA_ENVIRONMENT_VOLUME", volume).env("LUNA_DOCKER_ENVIRONMENT", "0123456789abcdef0123456789abcdef");
        }
        if self.volume.is_none() {
            cmd.arg("relay");
        }
        if gated {
            cmd.env("LUNA_TEST_RELAY_START_GATE", "1");
        }
        let mut relay = Relay::new(cmd);
        if self.volume.is_some() {
            let mut envelope = seed();
            envelope["startId"] = json!(id);
            relay.frame(9, envelope);
        }
        relay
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
        let _ = fs::remove_dir_all(&self.scratch);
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
        self.frame(1, json!({"id":id,"cmd":cmd,"args":args}));
    }

    fn frame(&mut self, kind: u8, value: Value) {
        let bytes = serde_json::to_vec(&value).unwrap();
        let input = self.input.as_mut().unwrap();
        input.write_all(&(bytes.len() as u32).to_le_bytes()).unwrap();
        input.write_all(&[kind]).unwrap();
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

    fn error(&self, id: u64) -> String {
        self.find(|kind, body| {
            (kind == 2 && body["id"] == id).then(|| body.get("err").and_then(Value::as_str).unwrap_or_else(|| panic!("{body}")).to_owned())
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

fn concurrent_starts(guest: &Guest) -> (Relay, Relay, Value, Value) {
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
    (a, b, first, discovery)
}

#[test]
fn relay_seeded_contenders_attach_to_the_singleton_winner() {
    if !Path::new("/.dockerenv").is_file() || unsafe { libc::geteuid() } != 0 {
        return;
    }
    let _test = PROCESS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let base = Path::new("/var/lib/docker/volumes");
    fs::create_dir_all(base).unwrap();
    let guest = Guest::at(base, true);
    // A torn helpers file holds automatic work on every account. It
    // must not prevent either relay from reaching the singleton.
    let helpers = guest.dir.join("helpers.json");
    fs::write(&helpers, b"[{").unwrap();
    guest.own(&helpers, 0o600);
    let (mut a, mut b, first, _) = concurrent_starts(&guest);
    let recovery: Value = serde_json::from_slice(&fs::read(guest.dir.join("guest-retirement.json")).unwrap()).unwrap();
    assert!(recovery["pending"].as_array().is_some_and(|jobs| jobs.len() == 1));
    assert!(recovery["pending"][0]["account"].is_null());
    assert!(first["pid"].is_u64());
    a.send(2, "shutdown", json!({}));
    a.wait();
    b.wait();
    assert!(guest.discovery().is_none());
    let log = fs::read_to_string(guest.dir.join("luna.log")).unwrap();
    assert_eq!(log.matches("verified guest settings before restore, max helpers 7").count(), 1);
}

#[test]
fn an_outside_process_leaves_guest_idle_power_and_quit_available() {
    if !Path::new("/.dockerenv").is_file() || unsafe { libc::geteuid() } != 0 {
        return;
    }
    let _test = PROCESS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let base = Path::new("/var/lib/docker/volumes");
    fs::create_dir_all(base).unwrap();
    let guest = Guest::at(base, true);
    let mut guest_relay = guest.connection(false);
    guest_relay.hello();
    assert!(guest_relay.response(1)["refused"].is_null());

    let mut outside_cmd = guest.command(Path::new("/usr/bin/sleep"));
    outside_cmd.arg("60");
    let mut outside = Relay::new(outside_cmd);
    let mut control_cmd = guest.command(&guest.dir.join("luna"));
    control_cmd.arg("relay-control").env("LUNA_ENVIRONMENT_VOLUME", guest.volume.as_ref().unwrap());
    let mut control = Relay::new(control_cmd);
    control.frame(
        6,
        json!({
            "role":"guest-control","min":3,"max":4,"coordinator":"a".repeat(32),
            "guest":{"revision":1,"environmentId":"0123456789abcdef0123456789abcdef","flavor":"test","platform":"linux/amd64"}
        }),
    );
    let welcome = control.find(|kind, body| (kind == 2).then_some(body));
    assert_eq!(welcome["Accepted"]["version"], 4, "{welcome}");
    let mut ask = |seq: u64, action: Value| {
        control.frame(7, json!({"seq":seq,"action":action}));
        control.find(|kind, body| (kind == 8 && body["seq"] == seq).then(|| body["result"].clone()))
    };
    let status = ask(1, json!("Status"));
    assert_eq!(status["State"]["idle"], true, "{status}");
    let idle_seal = ask(2, json!("Seal"));
    assert_eq!(idle_seal["State"]["sealed"], true, "{idle_seal}");
    let unsealed = ask(3, json!("Unseal"));
    assert_eq!(unsealed["State"]["sealed"], false, "{unsealed}");
    let pulse = ask(4, json!({"Activity":{"epoch":1,"closing":true}}));
    for field in ["active", "admitted", "pending"] {
        assert_eq!(pulse["Activity"][field], 0, "{pulse}");
    }
    assert_eq!(ask(5, json!({"Quit":{"epoch":1,"persist":false}})), "Stopping");
    guest_relay.wait();
    assert!(guest.discovery().is_none());
    assert!(outside.process.try_wait().unwrap().is_none());
}

#[test]
fn relay_concurrent_starts_share_one_core_and_reattach_to_its_live_session() {
    let _test = PROCESS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let guest = Guest::new();
    let (account, project) = guest.stand_in();
    let child = account.with_file_name("child");
    fs::create_dir(&child).unwrap();
    guest.own(&child, 0o700);
    let parent_settings = account.join("settings.json");
    fs::write(&parent_settings, "{}\n").unwrap();
    guest.own(&parent_settings, 0o600);
    let settings = guest.dir.join("settings.json");
    fs::write(&settings, json!({"settingsParents":{"claude":"relay"},"settingsSyncOnStart":true}).to_string()).unwrap();
    guest.own(&settings, 0o600);
    let (mut a, mut b, first, discovery) = concurrent_starts(&guest);
    let child_settings = child.join("settings.json");
    let deadline = Instant::now() + WAIT;
    while fs::read_to_string(&child_settings).as_deref().ok() != Some("{}\n") {
        assert!(Instant::now() < deadline, "the lock-owning core did not sync settings");
        std::thread::sleep(Duration::from_millis(10));
    }
    let log_file = guest.dir.join("luna.log");
    let deadline = Instant::now() + WAIT;
    while !fs::read_to_string(&log_file).is_ok_and(|log| log.contains("another core already runs for this data dir")) {
        assert!(Instant::now() < deadline, "the second contender did not reach core.lock");
        std::thread::sleep(Duration::from_millis(10));
    }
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

    fs::write(&child_settings, "{\"keep\":true}\n").unwrap();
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
    assert_eq!(fs::read_to_string(&child_settings).unwrap(), "{\"keep\":true}\n");
    let log = fs::read_to_string(log_file).unwrap();
    assert_eq!(log.matches("starting CLI refresh and account settings sync services").count(), 1);
    assert_eq!(log.matches("settings from \"relay\" copied to 1 account").count(), 1);
}

#[test]
fn native_launcher_ignores_inherited_guest_markers() {
    let _test = PROCESS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let native = Guest::new();
    let status = native
        .command(&native.dir.join("luna"))
        .arg("--test-start-native-core")
        .env("LUNA_ENVIRONMENT_VOLUME", "/not-a-guest-volume")
        .env("LUNA_DOCKER_ENVIRONMENT", "not-a-guest-id")
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    let deadline = Instant::now() + WAIT;
    while native.discovery().is_none() {
        assert!(Instant::now() < deadline, "the native core did not publish discovery");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut relay = native.connection(false);
    relay.hello();
    assert!(relay.response(1)["refused"].is_null());
    relay.send(2, "folder_children", json!({"path":""}));
    assert!(relay.error(2).contains("only available in a Docker environment"));
    relay.send(3, "shutdown", json!({}));
    relay.wait();
}

#[test]
fn guest_library_ignores_a_persisted_outside_source_at_every_entry_point() {
    // The pinned Docker test image is disposable. Do not populate an engine
    // directory when a developer runs cargo test directly on their host.
    if !Path::new("/.dockerenv").is_file() || unsafe { libc::geteuid() } != 0 {
        eprintln!("requires the disposable Linux test container");
        return;
    }
    let _test = PROCESS_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let base = Path::new("/var/lib/docker/volumes");
    fs::create_dir_all(base).unwrap();
    let guest = Guest::at(base, true);
    let (account, project) = guest.stand_in();
    let codex = guest.dir.join("accounts/openai/work");
    fs::create_dir_all(&codex).unwrap();
    guest.own(codex.parent().unwrap(), 0o700);
    guest.own(&codex, 0o700);
    let library = guest.dir.join("library");
    let instructions = library.join("instructions");
    let outside = guest.scratch.join("outside");
    let foreign = outside.join("instructions");
    for (root, entries, text) in [(&library, &instructions, "Guest marker"), (&outside, &foreign, "Outside marker")] {
        fs::create_dir_all(entries).unwrap();
        guest.own(root, 0o700);
        guest.own(entries, 0o700);
        let path = entries.join("notes.md");
        fs::write(&path, text).unwrap();
        guest.own(&path, 0o600);
    }
    let settings = guest.dir.join("settings.json");
    let persisted = json!({
        "library":{"source":outside,"instructions":{"notes":["all"]},"audience":{"instructions":{"notes":"chats"}}}
    });
    fs::write(&settings, persisted.to_string()).unwrap();
    guest.own(&settings, 0o600);

    // Refuse the launch through this very exec, before a helper, account
    // synchronization or even a discoverable endpoint could run.
    for (field, reason) in [("version", "needs Refresh"), ("payload", "incomplete or invalid")] {
        let mut invalid = seed();
        invalid["snapshot"][field] = if field == "version" { json!(99) } else { json!("sensitive") };
        let mut cmd = guest.command(&guest.dir.join("luna"));
        cmd.args(["relay-seeded", START])
            .env("LUNA_ENVIRONMENT_VOLUME", guest.volume.as_ref().unwrap())
            .env("LUNA_DOCKER_ENVIRONMENT", "0123456789abcdef0123456789abcdef")
            .stderr(Stdio::piped());
        let mut relay = Relay::new(cmd);
        relay.frame(9, invalid);
        drop(relay.input.take());
        let mut error = String::new();
        relay.process.stderr.take().unwrap().read_to_string(&mut error).unwrap();
        assert!(!relay.process.wait().unwrap().success());
        assert!(error.contains(reason) && !error.contains("sensitive"), "{error}");
        assert!(guest.discovery().is_none());
        let log = fs::read_to_string(guest.dir.join("luna.log")).unwrap_or_default();
        assert!(!log.contains("starting luna core") && !log.contains("verified guest settings"));
        assert_eq!(fs::read_to_string(&settings).unwrap(), persisted.to_string());
    }
    let mut relay = guest.connection(false);
    relay.hello();
    assert!(relay.response(1)["refused"].is_null());
    let log = fs::read_to_string(guest.dir.join("luna.log")).unwrap();
    assert!(log.find("verified guest settings before restore, max helpers 7").unwrap() < log.find("starting luna core").unwrap());
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&settings).unwrap()).unwrap()["maxHelpers"], 7);
    let inaccessible = codex.with_file_name("inaccessible");
    fs::create_dir(&inaccessible).unwrap();
    guest.own(&inaccessible, 0o000);
    relay.send(30, "list_accounts", json!({}));
    let why = relay.error(30);
    assert!(why.contains("inaccessible") && why.contains("Permission denied"), "{why}");
    fs::remove_dir(&inaccessible).unwrap();
    for (id, command, path) in [
        (2, "claude_defaults", &account),
        (3, "claude_folder_trusted", &account),
        (4, "claude_trust_folder", &account),
        (5, "codex_defaults", &codex),
        (6, "codex_folder_trusted", &codex),
    ] {
        relay.send(id, command, json!({"accountPath":path,"folder":project}));
        relay.response(id);
        relay.send(id + 10, command, json!({"accountPath":path,"folder":"relative"}));
        let why = relay.error(id + 10);
        assert!(why.starts_with("bad arguments") && why.contains("not absolute"), "{command}: {why}");
    }
    let library = guest.volume.as_ref().unwrap().join("library");
    let instructions = library.join("instructions");
    let check = |overview: Value| {
        assert_eq!(overview["root"].as_str(), library.to_str(), "{overview}");
        assert_eq!(overview["isDefault"], true, "{overview}");
        assert_eq!(overview["found"], true, "{overview}");
    };
    relay.send(22, "library_overview", json!({}));
    check(relay.response(22));
    let entry = json!({"instructions":"notes"});
    relay.send(23, "library_read", json!({"entry":entry}));
    let file = relay.response(23);
    assert_eq!(file["text"], "Guest marker");
    relay.send(
        24,
        "library_write_checked",
        json!({
            "entry":entry,"text":"Edited guest marker","root":file["root"],"rootId":file["rootId"],"revision":file["revision"],"force":false
        }),
    );
    let saved = relay.response(24);
    assert!(saved["conflict"].is_null() && saved["layoutError"].is_null(), "{saved}");
    relay.send(25, "library_sync", json!({}));
    check(relay.response(25));
    let ledger = fs::read_to_string(guest.dir.join("library-state.json")).unwrap();
    assert!(ledger.contains(library.to_str().unwrap()) && !ledger.contains(outside.to_str().unwrap()), "{ledger}");
    relay.send(
        26,
        "ensure_claude_session",
        json!({
            "id":"guest-library","folder":project,"accountPath":account,"model":"claude-sonnet-5",
            "effort":"medium","permissionMode":"default","worktree":false
        }),
    );
    relay.response(26);
    let role = fs::read_to_string(guest.dir.join("hooks/guest-library/CLAUDE.md")).unwrap();
    assert!(role.contains("Edited guest marker") && !role.contains("Outside marker"), "{role}");
    assert_eq!(fs::read_to_string(foreign.join("notes.md")).unwrap(), "Outside marker");
    assert_eq!(fs::read_to_string(instructions.join("notes.md")).unwrap(), "Edited guest marker");
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&settings).unwrap()).unwrap()["library"]["source"],
        persisted["library"]["source"]
    );
    relay.send(27, "shutdown", json!({}));
    relay.wait();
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
