//! A preflight for Codex's Linux sandbox in a Luna Docker environment.

use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(crate) use luna_window::dto::CodexOwnSandbox as Sandbox;

pub(crate) fn check(sandbox: &str, account: &str, folder: &str, trust_key: Option<&str>, resume: Option<&str>) -> Result<(), String> {
    require(sandbox, needs_preflight(), || own_sandbox(account, folder, trust_key, resume, false))
}

pub(crate) fn needs_preflight() -> bool {
    #[cfg(test)]
    if DENIED_FOR_TEST.get() {
        return true;
    }
    availability() == Some(false)
}

pub(crate) fn availability() -> Option<bool> {
    crate::core_volume::root().and_then(|_| namespaces_available())
}

#[cfg(test)]
thread_local! {
    pub(crate) static DENIED_FOR_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn own_sandbox(account: &str, folder: &str, trust_key: Option<&str>, resume: Option<&str>, history_pending: bool) -> Sandbox {
    let configured = super::defaults::configured_sandbox(account, folder, trust_key);
    let Some(thread) = resume.filter(|_| configured != Sandbox::Unknown) else {
        return if history_pending { Sandbox::Unknown } else { configured };
    };
    match (configured, super::session::saved_sandbox(account, thread, folder, history_pending)) {
        (_, None) => configured,
        (_, Some(Sandbox::Sandboxed)) => Sandbox::Sandboxed,
        (Sandbox::FullAccess, Some(Sandbox::FullAccess)) => Sandbox::FullAccess,
        _ => Sandbox::Unknown,
    }
}

fn namespaces_available() -> Option<bool> {
    static AVAILABLE: Mutex<Option<bool>> = Mutex::new(None);
    let mut available = AVAILABLE.lock().unwrap_or_else(|e| e.into_inner());
    if available.is_none() {
        let mut command = Command::new("/usr/bin/unshare");
        command.args(["--user", "--map-root-user", "--", "/usr/bin/true"]).env("LC_ALL", "C");
        *available = probe(command, Duration::from_millis(300));
    }
    *available
}

fn probe(mut command: Command, timeout: Duration) -> Option<bool> {
    use std::io::Read;

    let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().ok()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Some(true),
            Ok(Some(_)) => {
                let mut stderr = String::new();
                child.stderr.take()?.take(1024).read_to_string(&mut stderr).ok()?;
                return (stderr.trim() == "unshare: unshare failed: Operation not permitted").then_some(false);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

pub(crate) fn require(sandbox: &str, unavailable: bool, own_sandbox: impl FnOnce() -> Sandbox) -> Result<(), String> {
    if unavailable
        && match sandbox {
            "danger-full-access" => false,
            super::defaults::OWN => own_sandbox() == Sandbox::Sandboxed,
            _ => true,
        }
    {
        return Err(luna_window::dto::CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE.into());
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn namespace_probe_distinguishes_denial_from_timeout_and_missing_command() {
    let shell = |script: &str| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    };
    let quick = Duration::from_secs(2);
    assert_eq!(probe(shell("exit 0"), quick), Some(true));
    assert_eq!(probe(shell("echo 'unshare: unshare failed: Operation not permitted' >&2; exit 1"), quick), Some(false));
    assert_eq!(probe(shell("exit 2"), quick), None);
    assert_eq!(probe(Command::new("/no-such-luna-unshare-fixture"), quick), None);
    let mut slow = Command::new("/bin/sleep");
    slow.arg("10");
    assert_eq!(probe(slow, Duration::from_millis(20)), None);
}
