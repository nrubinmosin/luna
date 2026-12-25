//! The live registry at `<config>/sessions/<pid>.json` — name, status, cwd,
//! session id — and what a live session is found and described by through it.

use super::*;

/// A registry entry, read again only once the file has changed: the records'
/// reads and every look at the chat ask for it every few seconds.
fn parse_session_file(path: &Path) -> Option<serde_json::Value> {
    static SEEN: std::sync::LazyLock<crate::stamped::ByStamp<Option<serde_json::Value>>> =
        std::sync::LazyLock::new(|| crate::stamped::ByStamp::new(CACHE_CAP));
    // A read that failed keeps nothing; one that read, whatever it parsed to, is kept.
    SEEN.get(path, |path| std::fs::read_to_string(path).ok().map(|text| serde_json::from_str(&text).ok())).flatten()
}

/// Name, status, cwd, session id, context, title and opening prompt of a live
/// session, off the registry entry the CLI writes a moment after the pty
/// starts — so a missing entry is a normal early answer, not a failure.
pub fn meta(pid: Option<u32>, resume: Option<&str>, cwd: &str, spawned_at_ms: u128, account_path: &str) -> Option<SessionMeta> {
    let dir = Path::new(account_path).join("sessions");
    let v = registry_entry(&dir, pid, resume, cwd, spawned_at_ms)?;
    let mut m = SessionMeta {
        name: v["name"].as_str().and_then(sane_title),
        status: v["status"].as_str().map(str::to_owned),
        cwd: v["cwd"].as_str().map(str::to_owned),
        session_id: v["sessionId"].as_str().map(str::to_owned),
        name_source: v["nameSource"].as_str().map(str::to_owned),
        ..Default::default()
    };
    if let (Some(scwd), Some(sid)) = (m.cwd.clone(), m.session_id.clone()) {
        let path = located_transcript(account_path, &scwd, &sid);
        let end = ending(&path);
        if let Some(c) = end.context {
            m.context_tokens = Some(c.tokens);
            m.context_window = Some(c.window);
            m.context = Some((c.tokens / c.window).min(1.0));
            m.context_model = c.model;
            m.fresh_context_tokens = c.fresh_tokens;
        }
        let titles = titles_of(&sid, &path);
        // The registry name is the cwd folder when `derived` — a worktree's
        // random codename — and a kebab-case handle when `auto`, neither of
        // them a title; a rename there is as good as one in the transcript.
        let renamed = titles.custom.or_else(|| m.name.clone().filter(|_| m.name_source.as_deref() == Some("user")));
        m.title_renamed = renamed.is_some();
        m.title = renamed.or(titles.ai);
        m.first_prompt = cached_first_prompt(account_path, &scwd, &sid);
    }
    Some(m)
}

/// Just the registry's status word for a live session — one small file, no
/// transcript — for its lifecycle record, read every few seconds; with when
/// the CLI last set it (`statusUpdatedAt`, ms), where it says, and how many
/// background shells run: its status is `shell`, in place of `idle`, while any
/// does between turns (seen on 2.1.352), with no count, so that is one.
pub fn status(
    pid: Option<u32>,
    resume: Option<&str>,
    cwd: &str,
    spawned_at_ms: u128,
    account_path: &str,
) -> Option<(String, Option<u64>, u32)> {
    let dir = Path::new(account_path).join("sessions");
    status_of(&registry_entry(&dir, pid, resume, cwd, spawned_at_ms)?)
}

fn status_of(entry: &serde_json::Value) -> Option<(String, Option<u64>, u32)> {
    let status = entry["status"].as_str()?.to_owned();
    let shells = u32::from(status == "shell");
    Some((status, entry["statusUpdatedAt"].as_u64(), shells))
}

/// The cwd the CLI reports for a live pty session — under `--worktree` that
/// is the worktree, not the folder the session was spawned in.
pub fn session_cwd(pid: Option<u32>, resume: Option<&str>, cwd: &str, spawned_at_ms: u128, account_path: &str) -> Option<String> {
    let dir = Path::new(account_path).join("sessions");
    let v = registry_entry(&dir, pid, resume, cwd, spawned_at_ms)?;
    v["cwd"].as_str().map(str::to_owned)
}

/// The live conversation ID from the registry, without reading its transcript.
pub(crate) fn conversation_id(
    pid: Option<u32>,
    resume: Option<&str>,
    cwd: &str,
    spawned_at_ms: u128,
    account_path: &str,
) -> Option<String> {
    let dir = Path::new(account_path).join("sessions");
    let v = registry_entry(&dir, pid, resume, cwd, spawned_at_ms)?;
    v["sessionId"].as_str().map(str::to_owned)
}

/// Finds the CLI's registry entry for a pty session: by pid when that matches;
/// else, for a resumed one, by the session it was told to resume; else by cwd +
/// start time. Launcher shims give the pty a different pid than the CLI process
/// that writes the registry, and the entry comes a moment after the pty. Going
/// by those last two, anything of Claude Code's in the folder would look like
/// this chat: only a terminal session counts, as `entrypoint` says. `claude -p`,
/// a background helper, says `sdk-cli` (its `kind` is "interactive" all the
/// same); the SDKs `sdk-ts` and `sdk-py`, an editor's its own.
fn registry_entry(dir: &Path, pid: Option<u32>, resume: Option<&str>, cwd: &str, spawned_at_ms: u128) -> Option<serde_json::Value> {
    if let Some(v) = named_entry(dir, pid, resume) {
        return Some(v);
    }
    // The folder itself or one under it (a `--worktree` session reports its
    // worktree), not a sibling that shares the prefix: `luna` is not `luna-site`.
    // Only an entry whose process still runs, and only if it is the one such:
    // with two chats in a folder, another's entry would lend this one its
    // status, and an idle one read for a chat at work could end its turn in
    // its record. With none or several, nothing is known.
    let want = norm_path(cwd);
    let under = format!("{want}{}", crate::paths::KEY_SEP);
    let mut found = entries(dir).into_iter().filter(|v| {
        let scwd = norm_path(v["cwd"].as_str().unwrap_or(""));
        let started = v["startedAt"].as_u64().unwrap_or(0);
        live_chat(v) && (scwd == want || scwd.starts_with(&under)) && (started as u128) + 5000 >= spawned_at_ms
    });
    let one = found.next()?;
    found.next().is_none().then_some(one)
}

fn entries(dir: &Path) -> Vec<serde_json::Value> {
    std::fs::read_dir(dir).map(|d| d.flatten().filter_map(|entry| parse_session_file(&entry.path())).collect()).unwrap_or_default()
}

/// A terminal session's entry whose process is still there: a run that is over
/// leaves its own behind.
fn live_chat(v: &serde_json::Value) -> bool {
    v["entrypoint"] == "cli" && v["pid"].as_u64().is_some_and(|pid| crate::procs::alive(pid as u32))
}

/// `registry_entry` by the pid or the session resumed alone, which are surely
/// this chat's.
fn named_entry(dir: &Path, pid: Option<u32>, resume: Option<&str>) -> Option<serde_json::Value> {
    if let Some(v) = pid.and_then(|pid| parse_session_file(&dir.join(format!("{pid}.json")))) {
        return Some(v);
    }
    let sid = resume?;
    entries(dir).into_iter().find(|v| v["sessionId"] == sid && live_chat(v))
}

/// The API error the last turn of a live session ended on — a usage limit, a
/// lost login — when the conversation's last word is such an error. That is
/// how a session is seen to have stopped on one when no `StopFailure` hook
/// was heard: one that has sat on the limit dialog since before Luna started.
pub fn last_api_error(pid: Option<u32>, resume: Option<&str>, cwd: &str, spawned_at_ms: u128, account_path: &str) -> Option<&'static str> {
    let path = transcript_of(pid, resume, cwd, spawned_at_ms, account_path)?;
    let v = ending(&path).api_error?;
    Some(crate::activity::api_error_kind(v["error"].as_str().unwrap_or("")))
}

/// Evidence from this process, excluding a resumed transcript's old turns.
pub(crate) fn account_health(p: &crate::pty::ActivityProbe) -> Option<crate::account_blocks::Observation> {
    let bound = p.claude_thread.as_ref()?;
    let exact = p.pid.and_then(|pid| {
        let entry = parse_session_file(&Path::new(&p.account_path).join("sessions").join(format!("{pid}.json")))?;
        let started = entry["startedAt"].as_u64()?;
        let thread = entry["sessionId"].as_str()?;
        (u128::from(started) >= p.spawned_at_ms && valid_thread(thread)).then(|| thread.to_owned())
    });
    let thread = {
        let mut bound = bound.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(thread) = exact {
            *bound = thread;
        }
        bound.clone()
    };
    let health = bound_account_health(&p.account_path, &p.cwd, &thread, p.spawned_at_ms)?;
    (p.account_dir.is_some() && crate::accounts::folder_identity(&p.account_path) == p.account_dir).then_some(health)
}

fn valid_thread(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')
}

pub(crate) fn bound_account_health(
    account: &str,
    cwd: &str,
    thread: &str,
    spawned_at_ms: u128,
) -> Option<crate::account_blocks::Observation> {
    if !valid_thread(thread) {
        return None;
    }
    let path = located_transcript(account, cwd, thread);
    transcript_account_health(&path).filter(|o| u128::from(o.at) >= spawned_at_ms)
}

/// The transcript file of a live session, once the registry knows it.
pub fn transcript_of(pid: Option<u32>, resume: Option<&str>, cwd: &str, spawned_at_ms: u128, account_path: &str) -> Option<PathBuf> {
    let dir = Path::new(account_path).join("sessions");
    transcript_in(&registry_entry(&dir, pid, resume, cwd, spawned_at_ms)?, account_path)
}

/// `transcript_of`, but never by the folder: just started, another chat's there
/// may look like this one's until its own entry is written.
pub fn named_transcript(pid: Option<u32>, resume: Option<&str>, account_path: &str) -> Option<PathBuf> {
    transcript_in(&named_entry(&Path::new(account_path).join("sessions"), pid, resume)?, account_path)
}

fn transcript_in(entry: &serde_json::Value, account_path: &str) -> Option<PathBuf> {
    Some(located_transcript(account_path, entry["cwd"].as_str()?, entry["sessionId"].as_str()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As 2.1.352 writes it: `shell` is idle with a background shell running.
    #[test]
    fn a_shell_status_is_idle_with_a_shell_running() {
        use crate::activity::{turn_of, Turn};
        let read = |status: &str| {
            let (word, at, shells) = status_of(&serde_json::json!({ "status": status, "statusUpdatedAt": 7 })).unwrap();
            (turn_of(&word), at, shells)
        };
        assert_eq!(read("shell"), (Turn::Idle, Some(7), 1));
        assert_eq!(read("idle"), (Turn::Idle, Some(7), 0));
        assert_eq!(read("busy"), (Turn::Busy, Some(7), 0));
        assert_eq!(status_of(&serde_json::json!({ "pid": 1 })), None);
    }

    #[test]
    fn only_a_terminal_sessions_registry_entry_can_be_a_chats() {
        let dir = std::env::temp_dir().join(format!("luna-claude-registry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let entry = |pid: u32, sid: &str, entrypoint: Option<&str>, updated: u64| {
            let mut v = serde_json::json!({ "pid": pid, "sessionId": sid, "cwd": "E:\\p", "startedAt": 2000, "updatedAt": updated, "kind": "interactive" });
            if let Some(e) = entrypoint {
                v["entrypoint"] = e.into();
            }
            std::fs::write(dir.join(format!("{pid}.json")), v.to_string()).unwrap();
        };
        let found = |pid: u32, resume: Option<&str>| {
            registry_entry(&dir, Some(pid), resume, "E:\\p", 1000).map(|v| v["sessionId"].as_str().unwrap_or("").to_string())
        };
        // Each newer than any chat's, so each would win going by the time.
        for (pid, entrypoint) in
            [(101, Some("sdk-cli")), (102, Some("sdk-py")), (103, Some("sdk-ts")), (104, Some("claude-vscode")), (105, None)]
        {
            entry(pid, &format!("other-{pid}"), entrypoint, 9000);
        }
        assert_eq!(found(999, None), None, "none of them is this chat, whose entry is yet to come");
        // The shim's case: the one live terminal session in the folder.
        let me = std::process::id();
        entry(me, "a-chat", Some("cli"), 3000);
        assert_eq!(found(999, None).as_deref(), Some("a-chat"), "the shim's case still finds a terminal session's");
        assert_eq!(found(101, None).as_deref(), Some("other-101"), "its own pid is an exact answer");
        // An entry a killed session left behind is nobody's. (Pids no process
        // has: a low one may be a thread of this test binary, which `kill -0`
        // takes.)
        entry(3_999_999_555, "dead-chat", Some("cli"), 8000);
        assert_eq!(found(999, None).as_deref(), Some("a-chat"));

        // A helper opened as a chat, behind a shim: what it resumes is exact,
        // while its process is there and is a terminal session's. A run that
        // is over leaves its entry, and a session of the SDK's has the same id.
        entry(3_999_999_444, "promoted", Some("cli"), 3500);
        assert_eq!(found(999, Some("promoted")).as_deref(), Some("a-chat"), "its run is over: the entry is nobody's");
        assert_eq!(found(999, Some("gone")).as_deref(), Some("a-chat"), "a resume that took another id goes by the rest");
        let mut other = if cfg!(windows) {
            std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()
        } else {
            std::process::Command::new("sleep").arg("30").spawn().unwrap()
        };
        entry(other.id(), "promoted", Some("sdk-cli"), 3500);
        assert_eq!(found(999, Some("promoted")).as_deref(), Some("a-chat"), "a background helper's is not a chat's");
        entry(other.id(), "promoted", Some("cli"), 3500);
        assert_eq!(found(999, Some("promoted")).as_deref(), Some("promoted"), "live, and a terminal session's: exact");

        // Two live terminal sessions in the folder: neither is surely this
        // chat's, and one's status must not stand for the other's.
        entry(other.id(), "another-chat", Some("cli"), 9500);
        assert_eq!(found(999, None), None, "two candidates: not known");
        assert_eq!(found(me, None).as_deref(), Some("a-chat"), "by its own pid it is still found");
        let _ = other.kill();
        let _ = other.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
