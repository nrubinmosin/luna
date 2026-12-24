use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub(super) const SHORT: Duration = Duration::from_secs(15);
const PIPE_MAX: usize = 1 << 20;
const STDERR_MAX: usize = 16384;
pub(super) const WELCOME_MAX: usize = 16384;
#[cfg(any(test, all(windows, target_arch = "x86_64"), target_os = "linux"))]
pub(super) const TERMINAL_MARK: &str = "LUNA_TERMINAL=1";
#[cfg(all(windows, target_arch = "x86_64"))]
// Docker Desktop uses this local endpoint for both VMM and WSL 2. Selecting
// it directly keeps user contexts and DOCKER_HOST out of the trust decision.
const PIPE: &str = "npipe:////./pipe/dockerDesktopLinuxEngine";

/// An absent endpoint explains related relay failures. A busy pipe, an
/// access refusal or any other probe error cannot establish this.
pub(crate) fn desktop_engine_absent() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use windows::core::{w, HRESULT};
        use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
        use windows::Win32::System::Pipes::WaitNamedPipeW;
        // SAFETY: this is the same local pipe as PIPE, in Win32 form.
        unsafe { WaitNamedPipeW(w!(r"\\.\pipe\dockerDesktopLinuxEngine"), 1) }
            .ok()
            .is_err_and(|e| e.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0))
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

pub(crate) fn wait_for_desktop_engine_stop() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        // Desktop can close its exec streams just before the engine pipe.
        let deadline = Instant::now() + Duration::from_secs(2);
        while !desktop_engine_absent() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    false
}

pub(super) struct Docker {
    exe: PathBuf,
    config: PathBuf,
    #[cfg(test)]
    script: Option<Box<Script>>,
}

#[cfg(test)]
type Script = dyn Fn(&[&str]) -> Result<Vec<u8>, String> + Send + Sync;

pub(super) enum Input<'a> {
    None,
    Pull(Option<&'a AtomicBool>),
    Library(Vec<u8>),
    Copy(Vec<u8>),
    Hello(Vec<u8>),
}

impl Docker {
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    pub fn new(_config: PathBuf) -> Result<Self, String> {
        Err("Docker environments need a Windows x64 host with Docker Desktop".into())
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub fn new(config: PathBuf) -> Result<Self, String> {
        if let Some(why) = crate::elevation::refusal() {
            return Err(why.into());
        }
        let exe = docker_exe()?;
        Ok(Self {
            exe,
            config,
            #[cfg(test)]
            script: None,
        })
    }

    pub fn command(&self, args: &[&str]) -> Result<Command, String> {
        // Never load a CLI context, credentials, proxy settings or plugins
        // from the user's Docker profile or the working project.
        if !crate::held::Dir::open_itself(&self.config).and_then(|d| d.entries()).map_err(|e| e.to_string())?.is_empty() {
            return Err("Luna's Docker configuration directory must be empty".into());
        }
        Ok(self.command_with_config(args))
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub fn terminal(&self, id: &str) -> Result<(), String> {
        let docker = self.command(&terminal_args(id)?)?;
        let wt = dirs::data_local_dir().map(|dir| dir.join("Microsoft/WindowsApps/wt.exe"));
        // Windows Terminal also parses semicolons as action separators.
        // A path containing one can still be passed directly to Docker.
        if wt.filter(|path| path.is_file()).and_then(|wt| windows_terminal(&wt, &docker)).is_some_and(|mut cmd| {
            cmd.spawn().is_ok_and(|mut child| {
                terminal_started(|| child.try_wait().map(|state| state.map(|s| s.success())), Duration::from_secs(2))
            })
        }) {
            return Ok(());
        }
        use std::os::windows::process::CommandExt;
        let mut docker = docker;
        docker.creation_flags(0x0000_0010); // CREATE_NEW_CONSOLE
        docker.spawn().map(drop).map_err(|why| format!("Could not open a Docker console: {why}"))
    }

    fn command_with_config(&self, args: &[&str]) -> Command {
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        let pipe = "unsupported";
        #[cfg(all(windows, target_arch = "x86_64"))]
        let pipe = PIPE;
        let mut cmd = Command::new(&self.exe);
        cmd.env_clear()
            .current_dir(self.exe.parent().expect("installed Docker has a parent directory"))
            .arg("--config")
            .arg(&self.config)
            .args(["--host", pipe])
            .args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        cmd
    }

    #[cfg(all(windows, luna_test))]
    pub fn fixture_command(&self, args: &[&str]) -> Command {
        // Buildx needs the standard installation folders. The fixture
        // runner supplies only these and its private scratch/profile paths.
        let mut cmd = self.command_with_config(args);
        for key in ["SystemRoot", "ProgramData", "ProgramFiles", "USERPROFILE", "TEMP", "TMP"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd
    }

    #[cfg(test)]
    pub fn scripted(script: impl Fn(&[&str]) -> Result<Vec<u8>, String> + Send + Sync + 'static) -> Self {
        Self { exe: PathBuf::new(), config: PathBuf::new(), script: Some(Box::new(script)) }
    }

    #[cfg(test)]
    pub fn is_scripted(&self) -> bool {
        self.script.is_some()
    }

    pub fn run(&self, args: &[&str], input: Input<'_>, within: Duration) -> Result<Vec<u8>, String> {
        self.run_admitted(args, input, within, || Ok(()))
    }

    pub fn run_admitted<G>(
        &self,
        args: &[&str],
        input: Input<'_>,
        within: Duration,
        admit: impl FnOnce() -> Result<G, String>,
    ) -> Result<Vec<u8>, String> {
        #[cfg(test)]
        if let Some(script) = &self.script {
            drop(admit()?);
            return script(args);
        }
        let mut cmd = self.command(args)?;
        let (status, out, err) = capture_admitted(&mut cmd, &operation(args), input, within, admit)?;
        if status.success() {
            return Ok(out);
        }
        let message = String::from_utf8_lossy(&err);
        let message: String = message.trim().chars().take(500).map(|c| if c.is_control() { ' ' } else { c }).collect();
        Err(format!("docker {} failed ({status}): {message}", args[0]))
    }
}

/// What a Docker command does, for the error of one that ran out of time.
/// Known words alone: the other arguments hold names, IDs and paths.
fn operation(args: &[&str]) -> String {
    const GROUPS: [&str; 4] = ["container", "image", "network", "volume"];
    const ACTIONS: [&str; 10] = ["create", "inspect", "ls", "pull", "rename", "rm", "start", "stop", "top", "wait"];
    const COMMANDS: [&str; 4] = ["exec", "info", "run", "top"];
    // What Luna runs in a container.
    const EXECS: [&str; 9] = [
        "inspect",
        "relay-maintenance",
        "relay-readback",
        "relay-seeded",
        "--docker-proxy-control",
        "/bin/sh",
        "/usr/bin/curl",
        "/usr/bin/sha256sum",
        "/usr/local/bin/install-core.sh",
    ];
    let known = |list: &[&'static str], arg: &str| list.iter().find(|word| **word == arg).copied();
    let (first, rest) = args.split_first().unwrap_or((&"", &[]));
    let (first, second) = if let Some(group) = known(&GROUPS, first) {
        (group, rest.first().and_then(|arg| known(&ACTIONS, arg)))
    } else if let Some(command) = known(&COMMANDS, first) {
        (command, rest.iter().filter(|_| command == "exec").find_map(|arg| known(&EXECS, arg)))
    } else {
        ("other", None)
    };
    match second.and_then(|word| word.rsplit('/').next()) {
        Some(second) => format!("{first} {}", second.trim_start_matches('-')),
        None => first.to_owned(),
    }
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn terminal_args(id: &str) -> Result<[&str; 12], String> {
    if !super::hex(id, 64) {
        return Err("Invalid Docker container ID.".into());
    }
    // The driver verifies the container's guest markers before exec. Copy
    // just the ID into the login shell's environment, with no startup markers.
    let shell = "LUNA_DOCKER_ENVIRONMENT_ID=$LUNA_DOCKER_ENVIRONMENT exec /usr/bin/env -u LUNA_DOCKER_ENVIRONMENT -u LUNA_ENVIRONMENT_VOLUME -u LUNA_DOCKER_PROXY /bin/bash --login -i";
    Ok(["exec", "-it", "-u", "agent", "-e", TERMINAL_MARK, "-w", super::PROJECTS, id, "/bin/sh", "-c", shell])
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn terminal_started(mut poll: impl FnMut() -> io::Result<Option<bool>>, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    loop {
        match poll() {
            Ok(Some(success)) => return success,
            Err(_) => return true,
            Ok(None) if Instant::now() >= deadline => return true,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

#[test]
fn failed_terminal_activation_uses_the_console_fallback() {
    assert!(!terminal_started(|| Ok(Some(false)), Duration::ZERO));
    assert!(terminal_started(|| Err(io::Error::other("launcher state unavailable")), Duration::ZERO));
    assert!(terminal_started(|| Ok(Some(true)), Duration::ZERO));
    assert!(terminal_started(|| Ok(None), Duration::ZERO));
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn windows_terminal(path: &std::path::Path, docker: &Command) -> Option<Command> {
    let tokens = || std::iter::once(docker.get_program()).chain(docker.get_args());
    if tokens().any(|arg| arg.to_string_lossy().contains(';')) {
        return None;
    }
    let mut cmd = Command::new(path);
    let working_dir = docker.get_current_dir()?;
    cmd.env_clear()
        .current_dir(working_dir)
        .args(["-w", "new", "new-tab", "--startingDirectory"])
        .arg(working_dir)
        .args(["--inheritEnvironment", "--"])
        .args(tokens());
    // The WindowsApps alias needs standard profile and system locations.
    // Keep the Terminal process and its Docker child free of session variables.
    for key in ["LOCALAPPDATA", "APPDATA", "USERPROFILE", "SystemRoot", "SystemDrive", "WINDIR", "TEMP", "TMP", "ProgramData"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    Some(cmd)
}

#[test]
fn terminal_argv_uses_the_pinned_full_id_and_fixed_guest_user_and_directory() {
    let id = "a".repeat(64);
    let args = terminal_args(&id).unwrap();
    assert_eq!(&args[..11], ["exec", "-it", "-u", "agent", "-e", "LUNA_TERMINAL=1", "-w", "/home/agent/projects", &id, "/bin/sh", "-c"]);
    assert_eq!(
        args[11],
        "LUNA_DOCKER_ENVIRONMENT_ID=$LUNA_DOCKER_ENVIRONMENT exec /usr/bin/env -u LUNA_DOCKER_ENVIRONMENT -u LUNA_ENVIRONMENT_VOLUME -u LUNA_DOCKER_PROXY /bin/bash --login -i"
    );
    for bad in ["work-luna", "--help", &id[..12], &format!("{id}; new-tab")] {
        assert!(terminal_args(bad).is_err());
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn terminal_launcher_keeps_argv_boundaries_and_refuses_action_separators() {
    let mut docker = Command::new(r"C:\Program Files\Docker\docker.exe");
    docker.current_dir(r"C:\Program Files\Docker").args(["--config", r"D:\Luna Data\docker-config"]);
    let path = std::path::Path::new(r"C:\WindowsApps\wt.exe");
    let wt = windows_terminal(path, &docker).unwrap();
    assert_eq!(
        wt.get_args().collect::<Vec<_>>(),
        [
            "-w",
            "new",
            "new-tab",
            "--startingDirectory",
            r"C:\Program Files\Docker",
            "--inheritEnvironment",
            "--",
            r"C:\Program Files\Docker\docker.exe",
            "--config",
            r"D:\Luna Data\docker-config"
        ]
    );
    docker.arg("path; new-tab");
    assert!(windows_terminal(path, &docker).is_none());
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn docker_exe() -> Result<PathBuf, String> {
    use std::{os::windows::ffi::OsStringExt, sync::OnceLock};
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath, KF_FLAG_DEFAULT_PATH},
    };

    static EXE: OnceLock<PathBuf> = OnceLock::new();
    if let Some(exe) = EXE.get() {
        return Ok(exe.clone());
    }
    // SAFETY: the OS allocates a terminated string on success. Free the
    // allocation after copying it; do not honor a caller's ProgramFiles.
    let path = unsafe {
        let ptr = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT_PATH, None)
            .map_err(|e| format!("cannot locate Program Files: {e}"))?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(ptr.as_wide()));
        CoTaskMemFree(Some(ptr.0.cast()));
        path
    };
    let path = installed_cli(path)?;
    Ok(EXE.get_or_init(|| path).clone())
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn installed_cli(mut path: PathBuf) -> Result<PathBuf, String> {
    use std::os::windows::fs::MetadataExt;
    for part in ["Docker", "Docker", "resources", "bin", "docker.exe"] {
        path.push(part);
        let meta = path
            .symlink_metadata()
            .map_err(|_| "Luna requires the all-users Docker Desktop installation in Program Files (not the per-user installation)")?;
        if meta.file_attributes() & 0x400 != 0 || (part == "docker.exe" && !meta.is_file()) {
            return Err("Docker Desktop's CLI path contains a reparse point or is not a file".into());
        }
    }
    Ok(path)
}

fn bounded(pipe: impl Read, max: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![];
    pipe.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(io::Error::other("Docker output exceeded its limit"));
    }
    Ok(bytes)
}

fn first_response(mut pipe: impl Read, consumed: mpsc::Sender<()>) -> io::Result<Vec<u8>> {
    let (kind, body) = match crate::ipc::read_frame_within(&mut pipe, WELCOME_MAX) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(Vec::new()),
        other => other?,
    };
    // EOF on the relay's stdin can close it while the core is still deciding
    // whether to answer. Close only after the whole response has arrived.
    let _ = consumed.send(());
    let mut bytes = (body.len() as u32).to_le_bytes().to_vec();
    bytes.push(kind);
    bytes.extend(body);
    bounded(pipe, 0)?;
    Ok(bytes)
}

/// Drain both pipes concurrently. A short write, oversized output or
/// deadline aborts and reaps this CLI child, never a guest/core PID.
#[cfg(any(test, all(luna_test, windows)))]
pub(super) fn capture(cmd: &mut Command, input: Input<'_>, within: Duration) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), String> {
    capture_admitted(cmd, "fixture", input, within, || Ok(()))
}

fn capture_admitted<G>(
    cmd: &mut Command,
    operation: &str,
    input: Input<'_>,
    within: Duration,
    admit: impl FnOnce() -> Result<G, String>,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), String> {
    let start = Instant::now();
    let cancellation = match input {
        Input::Pull(token) => token,
        _ => None,
    };
    let check_canceled = || {
        if cancellation.is_some_and(|token| token.load(Ordering::Acquire)) {
            Err("Docker command canceled")
        } else {
            Ok(())
        }
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0004); // CREATE_NO_WINDOW | CREATE_SUSPENDED
    }
    cmd.stdin(if matches!(input, Input::None | Input::Pull(_)) { Stdio::null() } else { Stdio::piped() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Hold admission through spawn, never while waiting on Docker.
    let admission = admit()?;
    check_canceled()?;
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let job = {
        let assigned = crate::procs::KillJob::new().and_then(|job| {
            job.assign(child.id())?;
            Ok(job)
        });
        match assigned {
            Ok(job) if crate::procs::resume(child.id()) => job,
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("cannot run Docker in a bounded Windows job".into());
            }
        }
    };
    drop(admission);
    let (tx, rx) = mpsc::channel();
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let stderr_tx = tx.clone();
    std::thread::spawn(move || {
        let _ = stderr_tx.send((1, bounded(err, STDERR_MAX)));
    });
    let stdout_tx = tx.clone();
    let (consumed, first_output) = mpsc::channel();
    let max = if matches!(input, Input::Library(_)) { crate::library::exchange::MAX_WIRE * 2 } else { PIPE_MAX };
    let handshake = matches!(input, Input::Hello(_));
    std::thread::spawn(move || {
        let result = if handshake { first_response(out, consumed) } else { bounded(out, max) };
        let _ = stdout_tx.send((0, result));
    });
    let mut left = 2;
    if let Input::Copy(bytes) | Input::Library(bytes) | Input::Hello(bytes) = input {
        let mut stdin = child.stdin.take().unwrap();
        left += 1;
        std::thread::spawn(move || {
            let result = stdin.write_all(&bytes).map(|()| Vec::new());
            if handshake && result.is_ok() {
                let _ = first_output.recv_timeout(within.saturating_sub(start.elapsed()));
            }
            drop(stdin);
            let _ = tx.send((2, result));
        });
    }
    let result = (|| {
        let mut pipes = [Vec::new(), Vec::new()];
        let mut write_error = None;
        for _ in 0..left {
            let (idx, data) = loop {
                check_canceled()?;
                let remaining = within.saturating_sub(start.elapsed());
                let wait = if cancellation.is_some() { remaining.min(Duration::from_millis(100)) } else { remaining };
                match rx.recv_timeout(wait) {
                    Ok(data) => break data,
                    Err(mpsc::RecvTimeoutError::Timeout) if wait < remaining => {}
                    Err(_) => return Err(format!("Docker command did not finish in time ({operation}, limit {within:?})")),
                }
            };
            if idx == 2 {
                write_error = data.err();
            } else {
                pipes[idx] = data.map_err(|e| e.to_string())?;
            }
        }
        let status = loop {
            check_canceled()?;
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if start.elapsed() >= within {
                return Err(format!("Docker command did not exit in time ({operation}, limit {within:?})"));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        if let Some(e) = write_error.filter(|_| status.success()) {
            return Err(format!("Docker did not consume its complete input: {e}"));
        }
        let [out, err] = pipes;
        Ok((status, out, err))
    })();
    #[cfg(windows)]
    drop(job);
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(test)]
mod tests {
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn missing_program_files_cli_names_the_all_users_requirement() {
        let program_files = tempfile::tempdir().unwrap();
        let why = installed_cli(program_files.path().to_owned()).unwrap_err();
        assert!(why.contains("all-users Docker Desktop installation in Program Files"));
        assert!(why.contains("not the per-user installation"));
    }

    use super::*;

    #[test]
    fn welcome_is_bounded_and_only_one_frame_is_allowed() {
        let frame = crate::ipc::encode(crate::ipc::RES, &serde_json::json!({ "id": 1 })).unwrap();
        let (tx, rx) = mpsc::channel();
        assert_eq!(first_response(frame.as_slice(), tx).unwrap(), frame);
        assert!(rx.try_recv().is_ok());

        let (tx, _) = mpsc::channel();
        assert!(first_response([frame.as_slice(), frame.as_slice()].concat().as_slice(), tx).is_err());
        let (tx, _) = mpsc::channel();
        let mut too_long = ((WELCOME_MAX + 1) as u32).to_le_bytes().to_vec();
        too_long.push(crate::ipc::RES);
        assert!(first_response(too_long.as_slice(), tx).is_err());
        assert!(bounded(&b"abc"[..], 2).is_err());
    }

    #[cfg(windows)]
    fn fixture_child(mode: &str, pid_file: &std::path::Path) -> Command {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "--ignored", "--nocapture", "environments::process::tests::capture_child"])
            .env("LUNA_CAPTURE_FIXTURE", mode)
            .env("LUNA_CAPTURE_PID", pid_file);
        cmd
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the Windows bounded capture test"]
    #[allow(clippy::zombie_processes)] // The supervisor must reap the descendant, not this exiting fixture.
    fn capture_child() {
        let Some(mode) = std::env::var_os("LUNA_CAPTURE_FIXTURE") else { return };
        let file = PathBuf::from(std::env::var_os("LUNA_CAPTURE_PID").unwrap());
        match mode.to_str().unwrap() {
            "stdout" => {
                let _ = io::stdout().write_all(&vec![b'A'; PIPE_MAX + 1]);
            }
            "stderr" => {
                let _ = io::stderr().write_all(&vec![b'A'; STDERR_MAX + 1]);
            }
            "hold" => {
                let _ = fixture_child("sleep", &file).spawn().unwrap();
            }
            "sleep" => {
                std::fs::write(file, std::process::id().to_string()).unwrap();
                std::thread::sleep(Duration::from_secs(30));
            }
            _ => panic!("unknown subprocess case"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn cancel_create_reaps_the_pull_process() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pull-pid");
        let token = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let until = Instant::now() + Duration::from_secs(5);
                while std::fs::read_to_string(&pid_file).ok().and_then(|pid| pid.parse::<u32>().ok()).is_none() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(10));
                }
                token.store(true, Ordering::Release);
            });
            let error = capture(&mut fixture_child("sleep", &pid_file), Input::Pull(Some(&token)), Duration::from_secs(10)).unwrap_err();
            assert!(error.contains("canceled"), "{error}");
        });
        let pid = std::fs::read_to_string(pid_file).unwrap().parse().unwrap();
        assert!(!crate::procs::alive(pid));
    }

    #[cfg(windows)]
    #[test]
    fn fixture_caps_both_pipes_and_reaps_descendants_after_leader_exit() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pipe-owner");
        let deadline = Duration::from_secs(5);
        for mode in ["stdout", "stderr"] {
            let err = capture(&mut fixture_child(mode, &pid_file), Input::None, deadline).unwrap_err();
            assert!(err.contains("exceeded its limit"), "{mode}: {err}");
        }
        let began = Instant::now();
        let err = capture(&mut fixture_child("hold", &pid_file), Input::None, deadline).unwrap_err();
        assert!(err.contains("did not finish in time (fixture, limit 5s)"), "{err}");
        assert!(began.elapsed() < deadline + Duration::from_secs(3));
        let pid: u32 = std::fs::read_to_string(pid_file).unwrap().parse().unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while crate::procs::alive(pid) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!crate::procs::alive(pid), "the descendant retaining the pipe outlived its job");
    }

    #[cfg(unix)]
    #[test]
    fn hung_docker_command_is_reaped_on_deadline() {
        let mut command = Command::new("/bin/sleep");
        command.arg("10");
        let start = Instant::now();
        let err = capture_admitted(&mut command, "container start", Input::None, Duration::from_millis(100), || Ok(())).unwrap_err();
        assert_eq!(err, "Docker command did not finish in time (container start, limit 100ms)");
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_operation_is_named_without_what_it_is_run_on() {
        let id = "a".repeat(64);
        let exe = "/home/agent/.luna/luna";
        for (args, name) in [
            (&["container", "start", &id][..], "container start"),
            (&["volume", "rm", "my-work"], "volume rm"),
            (&["container", "my-work"], "container"),
            (&["image", "pull", "--quiet", "example.invalid/image"], "image pull"),
            (&["info", "--format", "{{json .}}"], "info"),
            (&["top", &id, "-eo", "pid,args"], "top"),
            (&["run", "--rm", "--label", "inspect"], "run"),
            (&["exec", "-u", "agent", &id, exe, "relay-maintenance"], "exec relay-maintenance"),
            (&["exec", "-i", "--env", "LUNA_ENVIRONMENT_NAME=my-work", &id, exe, "relay-seeded", "b"], "exec relay-seeded"),
            (&["exec", "-i", &id, "/usr/local/bin/install-core.sh", "b"], "exec install-core.sh"),
            (&["exec", &id, exe, "--docker-proxy-control"], "exec docker-proxy-control"),
            (&["exec", &id, "/home/agent/my-tool"], "exec"),
            (&["my-work"], "other"),
            (&[], "other"),
        ] {
            assert_eq!(operation(args), name, "{args:?}");
        }
    }
}
