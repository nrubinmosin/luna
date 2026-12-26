//! What is read of a session from outside it: the records' probes,
//! what its CLI leaves on disk (name, status, context), the tails of files,
//! and the sweep of hook and MCP files no session needs any more.

use super::screen::{CliTitle, SessionMeta};
use super::{manager, PtyManager, Session};
use crate::provider::Provider;
use std::io::Read;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Removes the hook and MCP files of sessions that are not running. Each is
/// written afresh when its session starts or resumes, so one belonging to a
/// chat that is gone — deleted some way other than through Luna, lost to a
/// crash — is only clutter, and one belonging to a chat that is not running
/// comes back when it does. Ten minutes' grace, so a file is never pulled
/// from under a session that is being spawned right now.
fn prune_session_files(live: &std::collections::HashSet<String>) -> usize {
    // A session's files go by its id spelled as a file name.
    let live: std::collections::HashSet<String> = live.iter().map(|id| crate::paths::id_file_name(id)).collect();
    let mut removed = 0;
    for sub in ["hooks", "mcp"] {
        let Ok(entries) = std::fs::read_dir(crate::paths::data_dir().join(sub)) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            // A real folder, never a link to one.
            if sub == "hooks" && entry.file_type().is_ok_and(|t| t.is_dir()) {
                removed += usize::from(prune_layers_folder(&path, &live));
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if path.extension().and_then(|e| e.to_str()) != Some("json") || live.contains(name) {
                continue;
            }
            let fresh = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_none_or(|age| age < std::time::Duration::from_secs(600));
            if !fresh && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    // The folder-skill plugins of sessions that are gone (library/session_plugin.rs):
    // each is made afresh when its session starts or has a turn, and taken away
    // with the session, so one left by a crash or a refused launch is clutter.
    // Taken out by name through the library's own removal, which follows no link.
    if let Ok(entries) = std::fs::read_dir(crate::paths::data_dir().join(crate::library::PLUGINS_DIR)) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
            let fresh = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_none_or(|age| age < std::time::Duration::from_secs(600));
            if !live.contains(&name) && !fresh {
                crate::library::drop_plugins_named(&name);
                removed += 1;
            }
        }
    }
    removed + prune_notes(&crate::agents::notes_dir())
}

/// Removes what Luna wrote for its sessions (agents/said.rs `note_file`): read at
/// once, kept a week for whoever wants to see what was sent; copies of what a
/// conversation has make room sooner (agents/keep.rs). A reader's folder goes
/// with the last file in it.
fn prune_notes(notes: &std::path::Path) -> usize {
    let old = |entry: &std::fs::DirEntry| {
        let written = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        written.is_some_and(|age| age > std::time::Duration::from_secs(7 * 24 * 3600))
    };
    let prune = |entry: std::fs::DirEntry| old(&entry) && std::fs::remove_file(entry.path()).is_ok();
    let mut removed = 0;
    for entry in std::fs::read_dir(notes).into_iter().flatten().flatten() {
        // A real folder, never a link to one.
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            let files = std::fs::read_dir(entry.path()).into_iter().flatten().flatten();
            removed += files.map(prune).filter(|gone| *gone).count();
            // Only an empty one goes.
            let _ = std::fs::remove_dir(entry.path());
        } else {
            removed += usize::from(prune(entry));
        }
    }
    removed
}

/// Removes a session's folder of role layers (start.rs `claude_instructions_dir`),
/// under the rule of the files beside it: a delete takes it, a crash or a chat
/// lost some other way leaves it. Only one that is nothing but that: a folder
/// with anything else in it is not Luna's to judge.
fn prune_layers_folder(dir: &std::path::Path, live: &std::collections::HashSet<String>) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else { return false };
    if live.contains(name) {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    let Ok(names) = entries.map(|e| e.map(|e| e.file_name())).collect::<Result<Vec<_>, _>>() else { return false };
    if names.iter().any(|n| n != "CLAUDE.md") {
        return false;
    }
    // Written again at each start: in place, which leaves the folder's own
    // time as it was, or by a rename, which leaves the file's.
    let old = [dir.to_path_buf(), dir.join("CLAUDE.md")].iter().all(|path| match std::fs::symlink_metadata(path) {
        Ok(m) => m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= std::time::Duration::from_secs(600)),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    });
    let Some(hooks) = dir.parent().filter(|_| old) else { return false };
    crate::held::Dir::open_itself(hooks).and_then(|hooks| hooks.remove_tree(name, None)).unwrap_or(false)
}

fn sweep() {
    // The chats running and the background helpers, between turns too:
    // a helper's plugin is read while its turn runs.
    let live: std::collections::HashSet<String> = {
        let state = manager();
        let sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.keys().cloned().chain(crate::background::ids()).collect()
    };
    let removed = prune_session_files(&live);
    crate::agents::hold_notes(&crate::agents::notes_dir());
    if removed > 0 {
        crate::log::info("pty", &format!("removed {removed} hook, mcp and note file(s) no longer needed"));
    }
    crate::library::exchange::expire_archives();
    crate::environments::coordinator::clean_images();
}

/// At startup and every few hours after, like the media sweep: the app can
/// run for weeks without a restart.
pub fn prune_session_files_periodically() {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(15 * 60));
        sweep();
        std::thread::sleep(std::time::Duration::from_secs(6 * 3600 - 15 * 60));
    });
}

#[cfg(test)]
mod prune_tests {
    use super::*;

    /// A sweep looks at the folders every test of the process shares.
    static SWEEPING: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn the_sweep_looks_at_the_librarys_archives_too() {
        let _alone = SWEEPING.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let _data = crate::library::TestData::at(tmp.path());
        let kept = tmp.path().join("library-conflicts");
        crate::secret::private_dir(&kept).unwrap();
        sweep();
        assert!(kept.join("expiry.json").is_file(), "what is kept there was counted");
    }

    /// A session's role layers left by a crash go like its hook file; a live
    /// session's, a fresh one's, a folder with something else in it and what a
    /// link leads to stay.
    #[test]
    fn the_sweep_takes_role_layers_of_sessions_that_are_gone() {
        let tmp = tempfile::tempdir().unwrap();
        let hooks = tmp.path().join("hooks");
        let make = |name: &str, old: bool| {
            let dir = hooks.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("CLAUDE.md");
            std::fs::write(&file, "layers").unwrap();
            if old {
                age(&file);
                age(&dir);
            }
            dir
        };
        let live: std::collections::HashSet<String> = ["live".to_string()].into();
        let (gone, live_one, fresh) = (make("gone", true), make("live", true), make("fresh", false));
        let rewritten = make("rewritten", true);
        std::fs::File::options().write(true).open(rewritten.join("CLAUDE.md")).unwrap().set_modified(std::time::SystemTime::now()).unwrap();
        let other = make("other", true);
        std::fs::write(other.join("notes.txt"), "mine").unwrap();
        age(&other);
        assert!(prune_layers_folder(&gone, &live) && !gone.exists());
        for (dir, why) in [
            (&live_one, "a live session's"),
            (&fresh, "a launch under way"),
            (&rewritten, "written again a moment ago"),
            (&other, "something of somebody else's in it"),
        ] {
            assert!(!prune_layers_folder(dir, &live) && dir.join("CLAUDE.md").exists(), "{why}");
        }
        // A link in the folder's place is no folder of Luna's.
        let link = hooks.join("link");
        crate::checkout::link_dir(&link, &live_one);
        assert!(!prune_layers_folder(&link, &std::collections::HashSet::new()));
        assert!(live_one.join("CLAUDE.md").exists(), "never through a link");
    }

    /// What Luna wrote for its sessions goes after a week, in each one's folder
    /// and straight beside them, a folder with its last file, and nothing a link
    /// leads to.
    #[test]
    fn the_sweep_takes_a_weeks_old_notes_and_the_folders_they_leave_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let (notes, outside) = (tmp.path().join("agents"), tmp.path().join("outside"));
        let make = |dir: &std::path::Path, name: &str, days: u64| {
            std::fs::create_dir_all(dir).unwrap();
            let file = dir.join(name);
            std::fs::write(&file, "said").unwrap();
            age_by(&file, days * 24 * 3600);
            file
        };
        let (gone, kept) = (notes.join("gone"), notes.join("kept"));
        let old = [make(&notes, "flat.md", 8), make(&gone, "a.md", 8), make(&gone, "b.md", 9), make(&kept, "a.md", 8)];
        let stay = [make(&notes, "new.md", 6), make(&kept, "b.md", 6), make(&outside, "a.md", 8)];
        crate::checkout::link_dir(&notes.join("link"), &outside);
        assert_eq!(prune_notes(&notes), old.len());
        assert!(old.iter().all(|file| !file.exists()) && stay.iter().all(|file| file.exists()));
        assert!(!gone.exists() && kept.exists());
        assert_eq!(prune_notes(&tmp.path().join("none")), 0);
    }

    fn age(path: &std::path::Path) {
        age_by(path, 3600);
    }

    fn age_by(path: &std::path::Path, secs: u64) {
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
        let mut open = std::fs::File::options();
        #[cfg(windows)]
        {
            // FILE_WRITE_ATTRIBUTES, and FILE_FLAG_BACKUP_SEMANTICS for a folder.
            use std::os::windows::fs::OpenOptionsExt;
            open.access_mode(0x0100).custom_flags(0x0200_0000);
        }
        #[cfg(not(windows))]
        open.read(true);
        open.open(path).unwrap().set_modified(old).unwrap();
    }

    /// A session's folder-skill plugin that nothing runs and nobody has made
    /// for ten minutes goes; a running session's and a fresh one stay.
    #[test]
    fn the_sweep_takes_plugins_of_sessions_that_are_gone() {
        let _alone = SWEEPING.lock().unwrap_or_else(|e| e.into_inner());
        let top = crate::paths::data_dir().join(crate::library::PLUGINS_DIR);
        let name = |s: &str| crate::paths::id_file_name(s);
        for s in ["sweep-gone", "sweep-live", "sweep-fresh"] {
            std::fs::create_dir_all(top.join(name(s)).join("repo")).unwrap();
        }
        age(&top.join(name("sweep-gone")));
        age(&top.join(name("sweep-live")));
        let live: std::collections::HashSet<String> = ["sweep-live".to_string()].into();
        prune_session_files(&live);
        assert!(!top.join(name("sweep-gone")).exists(), "gone, and not made for ten minutes");
        assert!(top.join(name("sweep-live")).exists(), "a running session's");
        assert!(top.join(name("sweep-fresh")).exists(), "made a moment ago: a launch under way");
        for s in ["sweep-live", "sweep-fresh"] {
            let _ = std::fs::remove_dir_all(top.join(name(s)));
        }
    }
}

/// What the reads behind a session's lifecycle record need of a live session
/// (activity/).
pub struct ActivityProbe {
    pub id: String,
    pub provider: Provider,
    pub pid: Option<u32>,
    pub cwd: String,
    pub spawned_at_ms: u128,
    pub resume: Option<String>,
    pub account_path: String,
    pub account_dir: Option<String>,
    pub claude_thread: Option<Arc<std::sync::Mutex<String>>>,
}

impl ActivityProbe {
    /// Where the CLI works now, when it has moved from where it started: both
    /// make their `--worktree` checkout after the spawn, and only what they
    /// leave on disk says where — Claude Code's registry, Codex's rollout.
    pub fn working_dir(&self) -> Option<String> {
        match self.provider {
            Provider::Claude => {
                crate::claude::session::session_cwd(self.pid, self.resume.as_deref(), &self.cwd, self.spawned_at_ms, &self.account_path)
            }
            Provider::Codex => crate::codex::session::rollout_cwd(&crate::codex::session::Live {
                chat_id: &self.id,
                cwd: &self.cwd,
                spawned_at_ms: self.spawned_at_ms,
                resume: self.resume.as_deref(),
                account_path: &self.account_path,
            }),
        }
    }
}

fn activity_probe(id: &str, s: &Session) -> ActivityProbe {
    ActivityProbe {
        id: id.to_string(),
        provider: s.provider,
        pid: s.pid,
        cwd: s.cwd.clone(),
        spawned_at_ms: s.spawned_at_ms,
        resume: s.resume.clone(),
        account_path: s.account_path.clone(),
        account_dir: s.account_dir.clone(),
        claude_thread: s.claude_thread.clone(),
    }
}

/// The last `max` bytes of a file as text, or None if it cannot be read.
pub fn tail(path: &std::path::Path, max: u64) -> Option<String> {
    tail_at(path, max).map(|(_, text)| text)
}

/// Read from one file-length snapshot, even if the writer appends during the read.
pub(crate) fn tail_at(path: &std::path::Path, max: u64) -> Option<(u64, String)> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let take = len.min(max);
    let start = len - take;
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::with_capacity(take as usize);
    f.take(take).read_to_end(&mut bytes).ok()?;
    Some((start, String::from_utf8_lossy(&bytes).into_owned()))
}

/// Calls `each` with every complete line of a file from byte `from` on and
/// returns the offset just past the last of them. A last line without its
/// newline is still being written: it is left, cursor and all, for the read
/// after.
pub fn complete_lines(path: &std::path::Path, from: u64, mut each: impl FnMut(&str)) -> u64 {
    let mut read = from;
    match lines_from(path, from, |end, line| {
        read = end;
        each(line);
    }) {
        Ok(end) => end,
        Err(_) => read,
    }
}

/// The longest record (a line of a transcript, a rollout) taken into memory.
/// No message of a conversation comes near it: it is more than either
/// provider's API takes in one request, images and all. What can be longer is
/// a tool's output, or damage.
pub const RECORD_MAX: usize = 64 * 1024 * 1024;

/// The buffer of a record longer than this is let go with it.
pub(crate) const BUFFER_KEPT: usize = 1024 * 1024;

/// What `next_record` read: how many bytes it came to with its newline (none at
/// the end of the file), whether the newline is there, and whether it is in
/// `line` whole.
struct Record {
    bytes: u64,
    ended: bool,
    fits: bool,
}

/// The next line of `reader`, newline and all, into `line`; one longer than
/// `max` is read past without being held.
fn next_record(reader: &mut impl std::io::BufRead, line: &mut Vec<u8>, max: usize) -> std::io::Result<Record> {
    use std::io::{BufRead, Read};
    if line.capacity() > BUFFER_KEPT {
        *line = Vec::new();
    }
    line.clear();
    let n = reader.by_ref().take(max as u64 + 1).read_until(b'\n', line)?;
    let mut got = Record { bytes: n as u64, ended: line.ends_with(b"\n"), fits: true };
    if got.ended || n <= max {
        return Ok(got);
    }
    *line = Vec::new();
    got.fits = false;
    loop {
        let chunk = match reader.fill_buf() {
            Ok(chunk) => chunk,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let end = chunk.iter().position(|b| *b == b'\n');
        let taken = end.map_or(chunk.len(), |at| at + 1);
        reader.consume(taken);
        got.bytes += taken as u64;
        got.ended = end.is_some();
        if got.ended || taken == 0 {
            return Ok(got);
        }
    }
}

/// `lines_from`, stopping where `each` says so, with None for a line longer
/// than RECORD_MAX: passed over, and the log says where it is.
pub fn records_from(path: &std::path::Path, from: u64, each: impl FnMut(u64, Option<&str>) -> bool) -> std::io::Result<u64> {
    records_within(path, from, RECORD_MAX, each)
}

fn records_within(path: &std::path::Path, from: u64, max: usize, mut each: impl FnMut(u64, Option<&str>) -> bool) -> std::io::Result<u64> {
    use std::io::{BufReader, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut read = from.min(len);
    f.seek(SeekFrom::Start(read))?;
    let mut reader = BufReader::new(f);
    let mut line = Vec::new();
    loop {
        let got = next_record(&mut reader, &mut line, max)?;
        if !got.ended {
            return Ok(read);
        }
        if !got.fits {
            warn_passed_over(path, read, got.bytes);
        }
        read += got.bytes;
        let text = got.fits.then(|| String::from_utf8_lossy(&line));
        if !each(read, text.as_deref().map(|line| line.trim_end_matches(['\r', '\n']))) {
            return Ok(read);
        }
    }
}

/// Said once for each such record: the readers come by it again and again.
fn warn_passed_over(path: &std::path::Path, at: u64, bytes: u64) {
    static SAID: std::sync::Mutex<Vec<(std::path::PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.iter().any(|(p, was)| p == path && *was == at) {
        return;
    }
    if said.len() >= 256 {
        said.clear();
    }
    said.push((path.to_path_buf(), at));
    drop(said);
    let mb = bytes >> 20;
    crate::log::warn("transcript", &format!("a record of {mb} MB at byte {at} of {} is too long to read: passed over", path.display()));
}

/// `complete_lines`, each line with the offset just past it, and an error for
/// a file that would not open, seek or read through: what was read before it
/// was handed over, but a reader that keeps a word of its own must not take
/// the file to have said nothing new. A line too long to hold is passed over
/// (`records_from`).
pub fn lines_from(path: &std::path::Path, from: u64, mut each: impl FnMut(u64, &str)) -> std::io::Result<u64> {
    records_from(path, from, |end, line| {
        if let Some(line) = line {
            each(end, line);
        }
        true
    })
}

/// `complete_lines` over bytes in memory, from the top: each complete line
/// handed over as that does, and the offset just past the last of them.
pub fn complete_lines_in(bytes: &[u8], mut each: impl FnMut(&str)) -> usize {
    let mut read = 0;
    while let Some(end) = bytes[read..].iter().position(|b| *b == b'\n') {
        let line = &bytes[read..=read + end];
        each(String::from_utf8_lossy(line).trim_end_matches(['\r', '\n']));
        read += line.len();
    }
    read
}

/// Every line a reader holds, a trailing CR dropped, decoded as the rest of
/// the transcript readers decode (`tail`, `complete_lines`): a byte that is
/// not UTF-8 reads as U+FFFD rather than ending the lines or losing one. One
/// longer than RECORD_MAX reads as empty.
pub fn read_lossy_lines(mut reader: impl std::io::BufRead) -> impl Iterator<Item = String> {
    let mut line = Vec::new();
    std::iter::from_fn(move || {
        let got = next_record(&mut reader, &mut line, RECORD_MAX).ok().filter(|got| got.bytes > 0)?;
        let text = if got.fits { line.as_slice() } else { &[] };
        let text = text.strip_suffix(b"\n").unwrap_or(text);
        Some(String::from_utf8_lossy(text.strip_suffix(b"\r").unwrap_or(text)).into_owned())
    })
}

/// `read_lossy_lines` of bytes in memory.
pub fn lossy_lines(bytes: &[u8]) -> impl Iterator<Item = std::borrow::Cow<'_, str>> {
    // As a reader splits: no line after a last newline, and none in nothing.
    let body = (!bytes.is_empty()).then(|| bytes.strip_suffix(b"\n").unwrap_or(bytes));
    body.into_iter().flat_map(|b| b.split(|c| *c == b'\n')).map(|line| String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)))
}

/// What a session-meta read needs, copied out from under the map.
pub(super) struct Probe {
    pub(super) id: String,
    pub(super) provider: Provider,
    pub(super) pid: Option<u32>,
    pub(super) cwd: String,
    pub(super) spawned_at_ms: u128,
    pub(super) resume: Option<String>,
    pub(super) account_path: String,
    pub(super) codex_compaction: Option<Arc<crate::codex::compact::Startup>>,
}

impl Probe {
    fn compaction_launch(&self, folder: Option<String>) -> crate::to_compact::Launch {
        crate::to_compact::Launch {
            provider: self.provider,
            account_path: self.account_path.clone(),
            folder: folder.unwrap_or_else(|| self.cwd.clone()),
            start: self.spawned_at_ms as u64,
            claude_window: None,
            codex: self.codex_compaction.clone(),
        }
    }
}

pub(super) fn probe_of(id: &str, s: &Session) -> Probe {
    Probe {
        id: id.to_string(),
        provider: s.provider,
        pid: s.pid,
        cwd: s.cwd.clone(),
        spawned_at_ms: s.spawned_at_ms,
        resume: s.resume.clone(),
        account_path: s.account_path.clone(),
        codex_compaction: s.codex_compaction.clone(),
    }
}

pub(super) fn meta_from_disk(p: &Probe) -> Option<SessionMeta> {
    match p.provider {
        Provider::Claude => crate::claude::session::meta(p.pid, p.resume.as_deref(), &p.cwd, p.spawned_at_ms, &p.account_path),
        Provider::Codex => crate::codex::session::meta(&crate::codex::session::Live {
            chat_id: &p.id,
            cwd: &p.cwd,
            spawned_at_ms: p.spawned_at_ms,
            resume: p.resume.as_deref(),
            account_path: &p.account_path,
        }),
    }
}

/// A chat the window asks about (`sessions_meta`): its id, and the account
/// folder its row names.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaAsk {
    pub id: String,
    pub account_path: String,
}

/// What `sessions_meta` says of one chat.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatLook {
    pub id: String,
    /// None: no live session (its CLI exited or never started), or an
    /// account folder that is none of Luna's.
    pub meta: Option<SessionMeta>,
    /// Without a live session: what its last report still asks (`SessionMeta`
    /// has it otherwise).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<luna_window::dto::Question>,
}

/// Name, status and context of every chat the window shows, read off what
/// each CLI leaves on disk — free, no tokens — in one call a tick: the window
/// used to ask for each chat in turn, every few seconds, one round trip and
/// thread each, and each check of the same account folder again. A chat
/// with no live session answers no meta rather than failing: resting chats
/// are asked about too, and an error each meant thousands of warnings a day
/// in the log. Each account path is held to an account folder of Luna's
/// (`boundary::AccountPath`) once a call, before anything under it is read;
/// a chat whose path is refused answers no meta, as one whose own call
/// failed did. The files read are kept by their stamp (`stamped`), so at
/// idle a tick reads next to nothing.
pub fn sessions_meta(chats: Vec<MetaAsk>) -> Vec<ChatLook> {
    looks(chats, |path| crate::boundary::AccountPath::try_from(path.to_string()).is_ok(), session_meta, crate::agents::question_of)
}

/// `sessions_meta`, the account check, the look at one chat and what one at
/// rest asks given.
fn looks(
    chats: Vec<MetaAsk>,
    mut account_ok: impl FnMut(&str) -> bool,
    mut look: impl FnMut(&str, String) -> Option<SessionMeta>,
    mut asks: impl FnMut(&str) -> Option<luna_window::dto::Question>,
) -> Vec<ChatLook> {
    let mut checked: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    chats
        .into_iter()
        .map(|c| {
            let ok = match checked.get(&c.account_path) {
                Some(ok) => *ok,
                None => *checked.entry(c.account_path.clone()).or_insert(account_ok(&c.account_path)),
            };
            let meta = if ok { look(&c.id, c.account_path) } else { None };
            let question = if ok && meta.is_none() { asks(&c.id) } else { None };
            ChatLook { id: c.id, meta, question }
        })
        .collect()
}

/// Name, status and context of a live session, None for one that is not
/// running. Account path checked by the caller (`sessions_meta`).
pub(super) fn session_meta(id: &str, account_path: String) -> Option<SessionMeta> {
    let probe = {
        let sessions = manager().sessions.lock().unwrap_or_else(|e| e.into_inner());
        let s = sessions.get(id).filter(|s| s.alive.load(Ordering::SeqCst))?;
        let mut p = probe_of(id, s);
        // The caller's idea of the account wins, as it always has: the chat
        // row is the source of truth for which folder a chat belongs to.
        p.account_path = account_path;
        p
    };

    window_meta(&probe)
}

fn window_meta(probe: &Probe) -> Option<SessionMeta> {
    let id = &probe.id;
    let life = crate::activity::life(id);
    let mut m = with_life(meta_from_disk(probe), life.as_ref())?;
    let draft = manager().has_draft_at(id, super::now_ms());
    m.draft = draft == Some(true);
    m.held = crate::agents::held_count(id);
    m.prompt_hidden = m.held > 0 && probe.provider == Provider::Codex && draft.is_none();
    m.limit = crate::activity::limit_of(id);
    m.question = crate::agents::question_of(id);
    if let Some((tokens, window)) = m.context_tokens.zip(m.context_window) {
        let launch = probe.compaction_launch(m.cwd.clone());
        if let Some((context, left)) =
            crate::background::Context::measure(id, Some(&launch), tokens, window, m.context_model.as_deref(), m.fresh_context_tokens)
        {
            m.context = Some(context.fraction());
            m.context_auto_compact = context.basis == "autoCompact";
            m.context_to_compact = left;
        }
    }
    pin_name(&mut m);
    Some(m)
}

/// Read a saved helper's conversation as a pane would after opening it as a chat.
#[cfg(test)]
pub(crate) fn resumed_claude_look_for_test(id: &str, account: &str, pid: u32) -> ChatLook {
    let probe = Probe {
        id: id.into(),
        provider: Provider::Claude,
        pid: Some(pid),
        cwd: account.into(),
        spawned_at_ms: 1,
        resume: None,
        account_path: account.into(),
        codex_compaction: None,
    };
    ChatLook { id: probe.id.clone(), meta: window_meta(&probe), question: None }
}

impl PtyManager {
    /// A chat's launch inputs for an on-demand context reading.
    pub(crate) fn compaction_launch(&self, id: &str, folder: Option<String>) -> Option<crate::to_compact::Launch> {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let s = sessions.get(id).filter(|s| s.alive.load(Ordering::SeqCst))?;
        Some(probe_of(id, s).compaction_launch(folder))
    }
}

/// A live session's meta: what its CLI left on disk, with its record's status
/// where there is a record. A session its CLI has left nothing on disk for
/// yet (no transcript, no hooks heard) is still the record's: its status
/// alone, which a record not known yet says as `busy`. None only where
/// neither has anything.
///
/// The status is `Life::status` as is (`busy`, `waiting`, `background` for a
/// turn over with work of its own beside it, `idle`), read as the power board
/// reads the same record, so a row says what the status bar and the power
/// popover count it as (ADR-0031). Until there is a record the disk's own
/// word stands.
fn with_life(disk: Option<SessionMeta>, life: Option<&crate::activity::Life>) -> Option<SessionMeta> {
    let status = life.map(crate::activity::Life::status);
    let mut m = match disk {
        Some(m) => m,
        None if status.is_some() => SessionMeta::default(),
        None => return None,
    };
    if let Some(status) = status {
        m.status = Some(status.to_string());
    }
    Some(m)
}

/// A conversation 0.19's handoff or a move opened begins on Luna's prompt
/// (`[Luna handoff N, not typed by the user]`, agents `retired_opening`),
/// which is no name for the chat, as a first prompt or as the title Codex
/// gave its thread from it: the chat keeps the one it had. Luna types no such
/// prompt since 0.20 (ADR-0030); a chat resumed on such a conversation still
/// has one.
fn pin_name(m: &mut SessionMeta) {
    if m.first_prompt.as_deref().is_some_and(crate::agents::retired_opening) {
        m.first_prompt = None;
    }
    if !m.title_renamed && m.title.as_deref().is_some_and(crate::agents::retired_opening) {
        m.title = None;
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;
    use crate::activity::{Background, Life, Phase};

    /// The row says what the record says, as the power board reads it, and
    /// the disk's word only where there is no record; a session with nothing
    /// on disk answers the record's word alone, and with neither, nothing.
    #[test]
    fn a_rows_status_is_its_records() {
        let life = |phase, subagents| Life { phase, background: Background { subagents, ..Default::default() }, ..Default::default() };
        let status = |l: Option<&Life>| with_life(None, l).map(|m| m.status);
        assert_eq!(status(None), None, "no record and nothing on disk");
        assert_eq!(status(Some(&life(Phase::Running, 0))), Some(Some("busy".into())));
        assert_eq!(status(Some(&life(Phase::Unknown, 0))), Some(Some("busy".into())), "not known is not over");
        assert_eq!(status(Some(&life(Phase::Asking, 1))), Some(Some("waiting".into())));
        assert_eq!(status(Some(&life(Phase::Ended, 1))), Some(Some("background".into())));
        assert_eq!(status(Some(&life(Phase::Ended, 0))), Some(Some("idle".into())));
        let disk = || Some(SessionMeta { status: Some("resting".into()), title: Some("t".into()), ..Default::default() });
        assert_eq!(with_life(disk(), None).and_then(|m| m.status).as_deref(), Some("resting"), "the disk's word stands");
        let m = with_life(disk(), Some(&Life::default())).expect("a meta");
        assert_eq!((m.status.as_deref(), m.title.as_deref()), (Some("busy"), Some("t")), "the record's word over the disk's");
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    #[test]
    fn a_conversation_a_0_19_handoff_opened_keeps_the_chats_name() {
        let named = |first: &str| {
            let mut m = SessionMeta { first_prompt: Some(first.into()), ..Default::default() };
            pin_name(&mut m);
            m.first_prompt
        };
        assert_eq!(named("[Luna handoff 2, not typed by the user] This is a new conversation…"), None);
        assert_eq!(named("[Luna move 3fa9c2, not typed by the user] This chat goes on from…"), None, "nor a move's line");
        assert_eq!(named("Fix the updater"), Some("Fix the updater".into()), "a person's first prompt names it");
        assert_eq!(named("[Luna movement notes] for the release").as_deref(), Some("[Luna movement notes] for the release"));
        assert_eq!(named("[Luna handoff notes] the plan").as_deref(), Some("[Luna handoff notes] the plan"));
        // The title Codex gave the thread from that opening, too, unless the person renamed it so.
        let titled = |title: &str, renamed: bool| {
            let mut m = SessionMeta { title: Some(title.into()), title_renamed: renamed, ..Default::default() };
            pin_name(&mut m);
            m.title
        };
        let opening = "[Luna handoff 2, not typed by the user] This is a new conversation";
        assert_eq!(titled(opening, false), None);
        assert_eq!(titled(opening, true).as_deref(), Some(opening), "a rename stands");
        assert_eq!(titled("Fix the updater", false).as_deref(), Some("Fix the updater"));
    }

    /// Each account folder is checked once a call, and nothing of a chat
    /// whose folder is refused is looked at.
    #[test]
    fn a_chat_on_a_refused_account_is_not_looked_at_and_each_account_is_checked_once() {
        let ask = |id: &str, account: &str| MetaAsk { id: id.into(), account_path: account.into() };
        let (mut checks, mut looked, mut asked) = (Vec::new(), Vec::new(), Vec::new());
        let got = looks(
            vec![ask("lk-1", "A"), ask("lk-2", "bad"), ask("lk-3", "A"), ask("lk-4", "bad")],
            |path| {
                checks.push(path.to_string());
                path == "A"
            },
            |id, account| {
                looked.push(format!("{id}@{account}"));
                (id == "lk-1").then(SessionMeta::default)
            },
            |id| {
                asked.push(id.to_owned());
                Some(Default::default())
            },
        );
        assert_eq!(asked, ["lk-3"], "what one at rest asks, its account passed");
        assert!(got[2].question.is_some() && got.iter().filter(|l| l.question.is_some()).count() == 1);
        assert_eq!(checks, ["A", "bad"]);
        assert_eq!(looked, ["lk-1@A", "lk-3@A"]);
        let ids: Vec<(&str, bool)> = got.iter().map(|l| (l.id.as_str(), l.meta.is_some())).collect();
        assert_eq!(ids, [("lk-1", true), ("lk-2", false), ("lk-3", false), ("lk-4", false)]);
    }

    /// `saved_title` reads nothing under a folder that is no account of
    /// Luna's: its account path is refused as the window's arguments are read,
    /// though a transcript with a title lies there to be found.
    #[test]
    fn a_saved_title_is_not_looked_for_outside_lunas_accounts() {
        let root = std::env::temp_dir().join(format!("luna-saved-title-elsewhere-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("projects").join("E--p");
        std::fs::create_dir_all(&dir).unwrap();
        let sid = "4d1f0e2a-9b7c-4c1e-8f3a-2b6d5e7f9a10";
        std::fs::write(dir.join(format!("{sid}.jsonl")), format!(r#"{{"type":"ai-title","aiTitle":"Planted","sessionId":"{sid}"}}"#))
            .unwrap();
        let acct = root.to_string_lossy().into_owned();
        assert!(crate::claude::session::saved_title(&acct, sid).is_some(), "there to be read, were the path let through");
        type Arg = crate::boundary::OrEmpty<crate::boundary::AccountPath>;
        let refused = serde_json::from_value::<Arg>(serde_json::json!(acct));
        assert!(refused.is_err_and(|e| e.to_string().contains("account folder")), "the command's account path takes only Luna's");
        let none = serde_json::from_value::<Arg>(serde_json::json!("")).unwrap();
        assert_eq!(saved_title(Provider::Claude, none, sid), None, "and no path is no title");
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// The CLI's title for a session that is not running, by its id — how a chat
/// restored from an earlier run picks up the title its CLI gave it. The
/// account path is held to an account folder of Luna's as it is read
/// (`boundary::AccountPath`), before anything under it is; a chat with none
/// has no title saved anywhere. A title that is only the tag 0.19 typed a
/// handoff's or a move's prompt under is none. Reads files: off the
/// window's thread.
pub fn saved_title(
    provider: Provider,
    account_path: crate::boundary::OrEmpty<crate::boundary::AccountPath>,
    session_id: &str,
) -> Option<CliTitle> {
    let account_path = account_path.into_string();
    if account_path.is_empty() {
        return None;
    }
    match provider {
        Provider::Claude => crate::claude::session::saved_title(&account_path, session_id),
        Provider::Codex => crate::codex::session::thread_title(&account_path, session_id),
    }
    .filter(|t| t.renamed || !crate::agents::retired_opening(&t.title))
}

impl PtyManager {
    /// An announced id can rule out a stale registry entry. Only the
    /// registry itself can confirm which conversation the chat is on.
    pub(crate) fn claude_switch(&self, id: &str, session: &str) -> Option<ActivityProbe> {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let s = sessions.get_mut(id).filter(|s| s.provider == Provider::Claude && s.alive.load(Ordering::SeqCst))?;
        s.pending_claude_id = Some(session.to_owned());
        Some(activity_probe(id, s))
    }

    pub(crate) fn claude_conversation_id(&self, p: &ActivityProbe) -> Option<String> {
        let id = crate::claude::session::conversation_id(p.pid, p.resume.as_deref(), &p.cwd, p.spawned_at_ms, &p.account_path)?;
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let s = sessions.get_mut(&p.id).filter(|s| s.spawned_at_ms == p.spawned_at_ms && s.alive.load(Ordering::SeqCst))?;
        if s.pending_claude_id.as_ref().is_some_and(|expected| !expected.eq_ignore_ascii_case(&id)) {
            return None;
        }
        s.pending_claude_id = None;
        Some(id)
    }

    /// Every live session, copied out from under the map.
    pub fn activity_probes(&self) -> Vec<ActivityProbe> {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.iter().filter(|(_, s)| s.alive.load(Ordering::SeqCst)).map(|(id, s)| activity_probe(id, s)).collect()
    }

    /// One live session, or None.
    pub fn probe(&self, id: &str) -> Option<ActivityProbe> {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.get(id).filter(|s| s.alive.load(Ordering::SeqCst)).map(|s| activity_probe(id, s))
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;

    /// A record past the bound costs no memory and hides nothing after it: the
    /// reader is told, the offsets go on, and one still being written is left.
    #[test]
    fn a_record_too_long_is_passed_over_and_said() {
        let path = std::env::temp_dir().join(format!("luna-long-record-{}.jsonl", std::process::id()));
        let long = "x".repeat(50_000);
        std::fs::write(&path, format!("one\r\n{long}\ntwo\n{long}")).unwrap();
        let mut seen = Vec::new();
        let end = records_within(&path, 0, 10_000, |end, line| {
            seen.push((end, line.map(str::to_owned)));
            true
        })
        .unwrap();
        assert_eq!(seen, [(5, Some("one".into())), (50_006, None), (50_010, Some("two".into()))]);
        assert_eq!(end, 50_010, "the last has no end yet");
        let stopped = records_within(&path, 0, 10_000, |_, line| line.is_some()).unwrap();
        assert_eq!(stopped, 50_006, "where the reader stopped it");
        let mut line = Vec::new();
        let mut reader = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
        while next_record(&mut reader, &mut line, 10_000).unwrap().bytes > 0 {
            assert!(line.capacity() <= 32 * 1024, "{}", line.capacity());
        }
        let _ = std::fs::remove_file(&path);
    }
}
