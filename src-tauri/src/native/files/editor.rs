use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) fn saved_command(file: &Path) -> Result<String, String> {
    let mut kept = match super::super::private_kept_at(file) {
        Ok(kept) => kept,
        #[cfg(windows)]
        Err(_) => {
            static LOG_FALLBACK: std::sync::Once = std::sync::Once::new();
            LOG_FALLBACK.call_once(|| {
                crate::log::warn(
                    "window",
                    "The editor setting in window.json could not be read privately. Open in editor is using Notepad.",
                );
            });
            return Ok(String::new());
        }
        #[cfg(not(windows))]
        Err(_) => return Err("The saved editor command could not be read privately.".into()),
    };
    Ok(kept.remove("editor").and_then(|value| value.as_str().map(str::to_owned)).unwrap_or_default())
}

pub(super) fn launch(setting: &str, path: &Path) -> Result<(), String> {
    crate::elevation::guard()?;
    let mut command = command(setting, path, resolve)?;
    crate::pty::clean_env(&mut command);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().get(..5).is_some_and(|prefix| prefix.eq_ignore_ascii_case("LUNA_")) {
            command.env_remove(key);
        }
    }
    #[cfg(windows)]
    let result = spawn_windows(command).map(drop);
    #[cfg(unix)]
    let result = spawn(command);
    result.map_err(|error| error.to_string())
}

#[cfg(windows)]
const EDITOR_CREATION_FLAGS: u32 = {
    use windows::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_SUSPENDED, DETACHED_PROCESS};
    CREATE_BREAKAWAY_FROM_JOB.0 | CREATE_NEW_PROCESS_GROUP.0 | CREATE_SUSPENDED.0 | DETACHED_PROCESS.0
};

#[cfg(windows)]
fn spawn_windows_command(mut command: Command, flags: u32) -> io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;

    // Rust std handles .cmd and .bat arguments, including refusing unsafe arguments.
    command.creation_flags(flags).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}

#[cfg(windows)]
fn spawn_windows(command: Command) -> io::Result<std::process::Child> {
    let mut child = spawn_windows_command(command, EDITOR_CREATION_FLAGS)?;
    start_detached_editor(&mut child)?;
    Ok(child)
}

#[cfg(windows)]
fn start_detached_editor(child: &mut std::process::Child) -> io::Result<()> {
    // Breakaway can leave the child in an outer job. Verify it before any
    // of the editor's code runs.
    let ready = in_windows_job(child).and_then(|in_job| {
        if in_job {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "The editor could not leave the Windows job."))
        } else {
            crate::procs::resume_primary(child)
        }
    });
    if ready.is_err() {
        let _ = child.kill();
    }
    ready
}

#[cfg(windows)]
fn in_windows_job(child: &std::process::Child) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows::core::BOOL;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::IsProcessInJob;

    let mut in_job = BOOL(0);
    // SAFETY: Child owns the process handle throughout; in_job is writable.
    unsafe { IsProcessInJob(HANDLE(child.as_raw_handle()), None, &mut in_job) }.map_err(io::Error::other)?;
    Ok(in_job.as_bool())
}

#[cfg(unix)]
fn spawn(command: Command) -> io::Result<()> {
    use nix::fcntl::OFlag;
    use nix::spawn::{posix_spawn, PosixSpawnAttr, PosixSpawnFileActions, PosixSpawnFlags};
    use nix::sys::signal::{SigSet, Signal};
    use nix::sys::stat::Mode;
    use nix::sys::wait::waitpid;
    use nix::unistd::Pid;
    use std::ffi::CString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let program = command.get_program();
    let argv = std::iter::once(program).chain(command.get_args()).map(|arg| CString::new(arg.as_bytes())).collect::<Result<Vec<_>, _>>()?;
    // The edits on Command are removals from the inherited environment.
    let env = std::env::vars_os()
        .filter(|(key, _)| command.get_envs().all(|(removed, _)| removed != key))
        .map(|(mut key, value)| {
            key.push("=");
            key.push(value);
            CString::new(key.into_vec())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut stdio = PosixSpawnFileActions::init()?;
    for fd in 0..=2 {
        stdio.add_open(fd, "/dev/null", OFlag::O_RDWR, Mode::empty())?;
    }
    let mut attrs = PosixSpawnAttr::init()?;
    attrs.set_pgroup(Pid::from_raw(0))?;
    let mut defaults = SigSet::empty();
    defaults.add(Signal::SIGPIPE);
    attrs.set_sigdefault(&defaults)?;
    attrs.set_sigmask(&SigSet::empty())?;
    attrs.set_flags(
        PosixSpawnFlags::POSIX_SPAWN_SETPGROUP | PosixSpawnFlags::POSIX_SPAWN_SETSIGDEF | PosixSpawnFlags::POSIX_SPAWN_SETSIGMASK,
    )?;
    // Set up the reaper before spawning, so a failed thread start cannot
    // leave an editor without a reaper.
    let (started, child) = std::sync::mpsc::channel::<Pid>();
    std::thread::Builder::new().name("luna-editor-reaper".into()).spawn(move || {
        if let Ok(pid) = child.recv() {
            while waitpid(pid, None) == Err(nix::errno::Errno::EINTR) {}
        }
    })?;
    // posix_spawn executes this pathname without execvp's shell fallback.
    let pid = posix_spawn(Path::new(program), &stdio, &attrs, &argv, &env)?;
    started.send(pid).expect("editor reaper is waiting for its child");
    Ok(())
}

fn command(setting: &str, file: &Path, resolve: impl FnOnce(&Path) -> Result<PathBuf, String>) -> Result<Command, String> {
    let setting = setting.trim();
    #[cfg(windows)]
    let setting = if setting.is_empty() { "notepad" } else { setting };
    #[cfg(not(windows))]
    if setting.is_empty() {
        return Err("Set an editor in Settings first.".into());
    }
    if setting.contains('\0') {
        return Err("The editor command contains an invalid character.".into());
    }
    let words = arguments(setting)?;
    let (program, args) = words.split_first().filter(|(p, _)| !p.is_empty()).ok_or("The editor command needs a program.")?;
    let mut command = Command::new(resolve(Path::new(program))?);
    // Keep the admitted pathname out of command parsing and out of the editor's working directory.
    command.args(args).arg(file);
    Ok(command)
}

#[cfg(unix)]
fn arguments(setting: &str) -> Result<Vec<String>, String> {
    shell_words::split(setting).map_err(|_| "Check the quotes in the editor command.".into())
}

#[cfg(windows)]
fn arguments(setting: &str) -> Result<Vec<String>, String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::UI::Shell::CommandLineToArgvW;

    let mut count = 0;
    let setting = HSTRING::from(setting);
    // SAFETY: setting is NUL terminated. A successful call yields count
    // pointers to NUL-terminated strings in one LocalFree allocation.
    unsafe {
        let argv = CommandLineToArgvW(&setting, &mut count);
        if argv.is_null() {
            return Err("Could not read the editor command.".into());
        }
        let words = std::slice::from_raw_parts(argv, count as usize).iter().map(|arg| arg.to_string()).collect::<Result<_, _>>();
        let _ = LocalFree(Some(HLOCAL(argv.cast())));
        words.map_err(|_| "The editor command contains an invalid character.".into())
    }
}

fn resolve(program: &Path) -> Result<PathBuf, String> {
    #[cfg(windows)]
    if ["notepad", "notepad.exe"].iter().any(|name| program.as_os_str().eq_ignore_ascii_case(name)) {
        return windows_program(&system_notepad()?);
    }
    let resolved = if program.is_absolute() {
        program.to_owned()
    } else {
        if program.file_name() != Some(program.as_os_str()) {
            return Err("Use an editor name on PATH or the full path to its program.".into());
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        on_path(program, &path).ok_or("The editor program was not found on PATH.")?
    };
    #[cfg(windows)]
    let resolved = windows_program(&resolved)?;
    Ok(resolved)
}

#[cfg(windows)]
fn system_notepad() -> Result<PathBuf, String> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = vec![0; 260];
    // SAFETY: the API writes at most the length of the supplied buffer.
    let mut len = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    if len >= buffer.len() {
        buffer.resize(len, 0);
        // SAFETY: same buffer contract as above.
        len = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    }
    if len == 0 || len >= buffer.len() {
        return Err("The Windows system directory could not be found.".into());
    }
    Ok(PathBuf::from(OsString::from_wide(&buffer[..len])).join("notepad.exe"))
}

#[cfg(windows)]
fn windows_program(program: &Path) -> Result<PathBuf, String> {
    let program = std::path::absolute(program).map_err(|err| err.to_string())?;
    let spelling = program.as_os_str().to_string_lossy();
    // Rust tests the suffix, including a file named just ".cmd" or ".bat".
    let batch = spelling.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    // The pinned standard library escapes argv, but not these characters
    // in the batch launcher's own pathname.
    if batch && spelling.contains(['%', '^']) {
        return Err("The batch editor's path cannot contain % or ^.".into());
    }
    Ok(program)
}

#[cfg(unix)]
fn on_path(program: &Path, path: &std::ffi::OsStr) -> Option<PathBuf> {
    use nix::unistd::{access, AccessFlags};

    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file() && access(candidate.as_path(), AccessFlags::X_OK).is_ok())
}

#[cfg(windows)]
fn on_path(program: &Path, path: &std::ffi::OsStr) -> Option<PathBuf> {
    let extensions = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    on_windows_path(program, path, &extensions)
}

#[cfg(windows)]
fn on_windows_path(program: &Path, path: &std::ffi::OsStr, extensions: &str) -> Option<PathBuf> {
    let names = if program.extension().is_some() {
        vec![program.to_owned()]
    } else {
        extensions
            .split(';')
            .map(str::trim)
            .filter(|ext| [".exe", ".cmd", ".bat", ".com"].iter().any(|known| ext.eq_ignore_ascii_case(known)))
            .map(|ext| program.with_extension(&ext[1..]))
            .collect()
    };
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn editor_blank_uses_the_system_notepad_only_on_windows() {
        let file = Path::new("notes.txt");
        #[cfg(windows)]
        {
            let notepad = system_notepad().unwrap();
            assert!(notepad.is_absolute());
            assert!(notepad.to_string_lossy().to_ascii_lowercase().ends_with(r"\system32\notepad.exe"), "{notepad:?}");
            for setting in ["", "  ", "notepad", "NOTEPAD.EXE"] {
                let cmd = command(setting, file, resolve).unwrap();
                assert_eq!(cmd.get_program(), notepad.as_os_str());
                assert_eq!(cmd.get_args().collect::<Vec<_>>(), [file.as_os_str()]);
            }
        }
        #[cfg(not(windows))]
        assert_eq!(command(" ", file, resolve).unwrap_err(), "Set an editor in Settings first.");
    }

    #[test]
    fn editor_argv_puts_file_last_as_one_argument() {
        let file = if cfg!(windows) { Path::new(r"C:\project\draft and notes.md") } else { Path::new("/project/draft and notes.md") };
        let command = command(r#"code --reuse-window --profile "My profile""#, file, |p| Ok(p.to_owned())).unwrap();
        assert_eq!(command.get_program(), OsStr::new("code"));
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [OsStr::new("--reuse-window"), OsStr::new("--profile"), OsStr::new("My profile"), file.as_os_str()],
        );
    }

    #[test]
    fn editor_setting_never_loads_from_or_preserves_a_shared_file() {
        use super::super::super::{read_kept_at, update_settings_at};

        let dir = std::env::temp_dir().join(format!("luna-editor-settings-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let settings = dir.join("window.json");
        let json = br#"{"version":2,"editor":"code","sound":false}"#;
        // The Windows CI account is elevated and may create files owned by Administrators.
        #[cfg(windows)]
        let owns_its_files = crate::secret::acl::maker_sid().unwrap() == crate::secret::acl::user_sid().unwrap();
        #[cfg(unix)]
        let owns_its_files = true;
        crate::secret::write_private(&settings, json).unwrap();
        if owns_its_files {
            assert_eq!(saved_command(&settings).unwrap(), "code");
        } else {
            assert_eq!(saved_command(&settings).unwrap(), "");
        }
        std::fs::remove_file(&settings).unwrap();
        std::fs::write(&settings, json).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        #[cfg(windows)]
        assert!(Command::new("icacls").arg(&settings).args(["/grant", "*S-1-1-0:(R)"]).output().unwrap().status.success());
        #[cfg(windows)]
        {
            let setting = saved_command(&settings).unwrap();
            assert!(setting.is_empty());
            let command = command(&setting, Path::new("notes.txt"), resolve).unwrap();
            assert_eq!(command.get_program(), system_notepad().unwrap().as_os_str());
        }
        #[cfg(unix)]
        assert!(saved_command(&settings).is_err());
        assert_eq!(read_kept_at(&settings).unwrap()["sound"], false);
        assert!(!read_kept_at(&settings).unwrap().contains_key("editor"));
        update_settings_at(&settings, |kept| {
            kept.insert("sound".into(), true.into());
        })
        .unwrap();
        assert!(!read_kept_at(&settings).unwrap().contains_key("editor"));
        if owns_its_files {
            assert!(saved_command(&settings).unwrap().is_empty());
        }
        std::fs::remove_file(&settings).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn editor_unix_returns_exec_format_error_without_a_shell() {
        use std::os::unix::fs::PermissionsExt;

        let program = std::env::temp_dir().join(format!("luna-editor-format-{}", std::process::id()));
        std::fs::write(&program, b"exit 0\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let error = spawn(Command::new(&program)).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ENOEXEC));
        std::fs::remove_file(program).unwrap();
    }

    #[cfg(windows)]
    fn batch_fixture() -> tempfile::TempDir {
        let temp = tempfile::Builder::new().prefix("editor-pathext-").tempdir().unwrap();
        // Quoted assignment preserves the first argument with expansion off.
        // Delayed expansion writes that value as data without reparsing it.
        std::fs::write(
            temp.path().join("code.cmd"),
            b"@echo off\r\nsetlocal DisableDelayedExpansion\r\nset \"received=%~1\"\r\ncd /d \"%~dp0\"\r\nsetlocal EnableDelayedExpansion\r\n>received.txt echo(!received!\r\n",
        )
        .unwrap();
        temp
    }

    #[cfg(windows)]
    fn wait_for_fixture(mut child: std::process::Child) -> std::process::ExitStatus {
        use std::time::{Duration, Instant};

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("batch fixture did not finish: {result:?}");
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn editor_windows_resolves_batch_and_preserves_its_file_argument() {
        use windows::Win32::System::Threading::DETACHED_PROCESS;

        let temp = batch_fixture();
        let dir = temp.path();
        let received = dir.join("received.txt");
        std::fs::write(dir.join("code.exe"), b"").unwrap();
        let paths = std::env::join_paths([dir]).unwrap();
        let parsed = arguments(r#""C:\Program Files\Editor\code.cmd" --profile "My profile""#).unwrap();
        assert_eq!(parsed, [r"C:\Program Files\Editor\code.cmd", "--profile", "My profile"]);
        let resolved = on_windows_path(Path::new("code"), &paths, ".CMD;.EXE").unwrap();
        assert_eq!(resolved.parent(), Some(dir));
        assert!(resolved.file_name().unwrap().eq_ignore_ascii_case("code.cmd"));
        let preferred_exe = on_windows_path(Path::new("code"), &paths, ".EXE;.CMD").unwrap();
        assert!(preferred_exe.file_name().unwrap().eq_ignore_ascii_case("code.exe"));
        for name in ["file name.bin", "notes&draft.bin", "%PATH%.bin", "notes^.bin", "notes!.bin", "(draft).bin"] {
            // This script records argv without opening the file. An ASCII
            // path keeps the exact byte check independent of the temp path's
            // spelling and cmd's output code page.
            let path = Path::new(r"C:\project").join(name);
            let cmd = command("code", &path, |_| windows_program(&resolved)).unwrap();
            let child = spawn_windows_command(cmd, DETACHED_PROCESS.0).unwrap();
            assert!(wait_for_fixture(child).success(), "{name}");
            let actual = std::fs::read(&received).unwrap();
            assert_eq!(actual.strip_suffix(b"\r\n").unwrap(), path.to_str().unwrap().as_bytes(), "{name}");
            std::fs::remove_file(&received).unwrap();
        }
        // Rust 1.100 rejects carriage returns and line feeds in batch argv.
        for name in ["line\rbreak.bin", "line\nbreak.bin"] {
            let path = Path::new(r"C:\project").join(name);
            let cmd = command("code", &path, |_| windows_program(&resolved)).unwrap();
            assert_eq!(spawn_windows_command(cmd, DETACHED_PROCESS.0).unwrap_err().kind(), io::ErrorKind::InvalidInput);
            assert!(!received.exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn editor_windows_refused_job_never_runs_the_child() {
        use windows::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_SUSPENDED, DETACHED_PROCESS};

        let required = CREATE_BREAKAWAY_FROM_JOB.0 | CREATE_SUSPENDED.0;
        assert_eq!(EDITOR_CREATION_FLAGS & required, required);
        let temp = batch_fixture();
        let cmd = Command::new(windows_program(&temp.path().join("code.cmd")).unwrap());
        let mut child = spawn_windows_command(cmd, CREATE_SUSPENDED.0 | DETACHED_PROCESS.0).unwrap();
        // CI can inherit a job. On an unrestricted host, put only this
        // suspended fixture in a temporary job to exercise the same check.
        let _job = if matches!(in_windows_job(&child), Ok(false)) { crate::procs::adopt(child.id()) } else { None };
        let result = start_detached_editor(&mut child);
        assert!(!wait_for_fixture(child).success());
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(!temp.path().join("received.txt").exists());
    }

    #[cfg(windows)]
    #[test]
    fn editor_windows_primary_thread_requires_one_suspension() {
        use std::os::windows::io::AsRawHandle;
        use std::os::windows::process::ChildExt;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Threading::{SuspendThread, CREATE_SUSPENDED, DETACHED_PROCESS};

        let temp = batch_fixture();
        let cmd = Command::new(windows_program(&temp.path().join("code.cmd")).unwrap());
        let mut child = spawn_windows_command(cmd, CREATE_SUSPENDED.0 | DETACHED_PROCESS.0).unwrap();
        // SAFETY: the child owns the borrowed primary thread handle, which
        // already has one suspension from CreateProcess.
        let previous = unsafe { SuspendThread(HANDLE(child.main_thread_handle().as_raw_handle())) };
        let first = crate::procs::resume_primary(&child);
        let second = crate::procs::resume_primary(&child);
        if second.is_err() {
            let _ = child.kill();
        }
        let status = wait_for_fixture(child);
        assert_eq!(previous, 1);
        let error = first.unwrap_err();
        assert!(error.to_string().contains("suspend count (2)"));
        second.unwrap();
        assert!(status.success());
        assert!(temp.path().join("received.txt").is_file());
    }

    #[cfg(windows)]
    #[test]
    fn editor_windows_refuses_percent_and_caret_in_batch_programs() {
        for path in [r"C:\editors\%name%\code.CMD", r"C:\editors\code^.bat", r"C:\editors^\.cmd"] {
            assert!(windows_program(Path::new(path)).unwrap_err().contains("% or ^"));
        }
        assert!(windows_program(Path::new(r"C:\editors\code^.exe")).is_ok());
    }
}
