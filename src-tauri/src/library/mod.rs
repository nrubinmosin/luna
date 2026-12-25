//! The user's own skills and instructions files, kept in Luna's library and
//! laid out where the CLIs read them: into the accounts each is meant for —
//! all of them, a provider's, or ones picked by name; a skill as
//! `skills/<name>`, instructions as `CLAUDE.md` (Claude Code) or `AGENTS.md`
//! (Codex) in its root, one per account — and for the sessions Luna starts
//! in folders the user names, their worktrees included. Nothing goes into such
//! a folder: a copy there would reach no worktree (each CLI makes one of what
//! git tracks) and be one `git add` away from the team's repository. A
//! folder's skills wait where only a session given them sees them — for
//! Claude Code a plugin made for the session alone (`session_plugin`), passed
//! with `--plugin-dir` (the copies 0.19 kept, and 0.20 with
//! `claudeFolderCopies`, under
//! `<data>/library-folders/<folder>/<account>/.claude/skills/<name>` a pass
//! takes out); for Codex a plugin in the account's own plugin cache, off
//! until the session's `-c` turns it on — and
//! `session_args` lays the library out and hands them out at every start. A
//! skill goes into the accounts it is meant for as a whole; a folder can say
//! which accounts' sessions there get it instead, the deepest folder that
//! says anything of it deciding. One it gives to an account without the
//! skill as a whole waits for that account's sessions there; one it keeps
//! from an account that has it as a whole, or an outer folder gives, is
//! hidden by the CLI at the session's start, the copy staying where it is.
//!
//! The library is the source of truth and a destination holds a copy. Luna
//! remembers what it wrote where (`<data>/library-state.json`), so it touches
//! only its own copies: anything else at a destination is left alone, while
//! a copy of Luna's is made the library's again — written over where it was
//! changed there, put back where it was deleted, taken out where it is no
//! longer wanted — what a change there had made going to `library-backups/`
//! first.
//!
//! This module holds what all of it shares: the library's folders, the
//! ledger of what Luna wrote, and the lock a pass runs under. The rest is
//! split by what it does:
//!
//! - `reach`: which accounts a skill or an instructions file is meant for,
//!   and which instructions an account gets.
//! - `audience`: whose sessions one is for — every session, or some of the
//!   roles (the person's chats, leads, helpers) — and how each CLI keeps it
//!   from the others.
//! - `runs_on`: where one runs, on This PC, in environments or both, which
//!   every other rule comes after.
//! - `role`: what a session is told of its role at memory level: Luna's
//!   default for it, the library's entries for it and its constraints,
//!   composed for each CLI.
//! - `skills`: the library's skills and instructions files, read and checked.
//! - `files`: a copy's files on disk, and the backups kept of them.
//! - `folders`: the folders the user names: where their skills wait, and what
//!   a session started in one is given.
//! - `session_plugin`: a Claude Code session's folder skills as a plugin of
//!   its own, made for it at its start and gone with it.
//! - `pass`: one pass over every copy the library wants, laying it out or
//!   only looking.
//! - `overview`: what the window is shown of the library and its copies.
//! - `hooks`: the hooks a person approved, in the accounts' own settings. They
//!   follow none of the rules above: nothing the library holds runs unasked.
//! - `commands`: the window's commands.
//! - `system`: the system skills, text Luna serves at its own trigger and
//!   never lays out, and the one override of each the library may hold.

use crate::accounts::AccountInfo;
use crate::provider::Provider;
use crate::settings::{Audience, LibraryFolder, LibrarySettings, Reach, RunPlace, RunsOn};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

mod audience;
mod commands;
pub(crate) mod exchange;
mod files;
mod folder_scope;
mod folders;
mod hooks;
mod overview;
mod pass;
mod reach;
mod role;
mod runs_on;
mod session_plugin;
mod skill_runs;
mod skills;
mod system;
#[cfg(test)]
mod testkit;

// Every file of the module reaches the others' items through `use super::*`,
// and the rest of the crate keeps its `crate::library::X` paths.
pub(crate) use audience::*;
pub(crate) use commands::*;
use files::*;
pub(crate) use folders::*;
pub(crate) use hooks::*;
pub(crate) use overview::*;
pub(crate) use pass::*;
pub(crate) use reach::*;
pub(crate) use role::*;
pub(crate) use runs_on::*;
pub(crate) use session_plugin::*;
pub(crate) use skills::*;

pub(crate) fn receipt(
    kind: luna_window::dto::LibraryReceiptKind,
    name: String,
    reason: Option<String>,
) -> luna_window::dto::LibraryReceipt {
    use luna_window::dto::{LibraryReceipt, LibraryReceiptEntry, LibraryReceiptKind::*};
    let entry = match kind {
        Account | Addition if check_name(&name).is_ok() => Some(LibraryReceiptEntry::Instructions(name.clone())),
        Role if text_of(&name).is_ok() => Some(LibraryReceiptEntry::System(name.clone())),
        Skill | HiddenSkill if check_skill_name(&name).is_ok() => Some(LibraryReceiptEntry::Skill(name.clone())),
        _ => None,
    };
    let name = if entry.is_some() || kind == Constraints { name } else { "[redacted]".into() };
    LibraryReceipt { kind, name, reason, entry }
}
pub(crate) use system::*;
#[cfg(test)]
pub(crate) use testkit::GoldenLibrary;
#[cfg(test)]
use testkit::*;

/// A unit's files by path relative to it, `/`-separated; the instructions
/// file is a unit of one, under "".
type Files = BTreeMap<String, Vec<u8>>;
/// The same as hashes.
type Hashes = BTreeMap<String, String>;
/// The library's skills by name, with their files when fit to be laid out.
type Skills = BTreeMap<String, (SkillInfo, Result<Files, String>)>;
/// The library's instructions by name: the file's bytes, None while blank
/// (nothing to lay out), or why it will not do.
type Instructions = BTreeMap<String, Result<Option<Vec<u8>>, String>>;

/// One pass at a time: the window can fire several changes in a row, and two
/// passes writing the same copy would each read the other's half. The window
/// and the core both run passes (a session's start is the core's), so the
/// mutex has a lock file beside the ledger for the other process (`lock`).
static LOCK: Mutex<()> = Mutex::new(());

/// Both locks, held for as long as it lives. The window's library commands
/// are `command(async)` for it: off the main thread, which would otherwise
/// freeze while one waits here for a pass of the core's.
struct Locked {
    _file: Option<std::fs::File>,
    _threads: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
thread_local! {
    /// Where this test's lock file is, in place of the one beside the ledger.
    static LOCK_AT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    /// The data folder of this test's library and settings, in place of the
    /// one every test of the process shares and writes.
    static DATA_AT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn test_data_dir() -> Option<PathBuf> {
    DATA_AT.with(|p| p.borrow().clone())
}

/// This test's thread has a data folder of its own until dropped.
#[cfg(test)]
pub(crate) struct TestData;

#[cfg(test)]
impl TestData {
    pub(crate) fn at(dir: &Path) -> TestData {
        DATA_AT.with(|p| *p.borrow_mut() = Some(dir.to_owned()));
        TestData
    }
}

#[cfg(test)]
impl Drop for TestData {
    fn drop(&mut self) {
        DATA_AT.with(|p| *p.borrow_mut() = None);
    }
}

fn lock_path() -> PathBuf {
    #[cfg(test)]
    if let Some(path) = LOCK_AT.with(|p| p.borrow().clone()) {
        return path;
    }
    Dirs::current().ledger().with_extension("json.lock")
}

/// The lock file, open and locked. Opening it is tried three times, 50 ms
/// apart: on Windows a scanner or an indexer holding the file for a moment
/// fails the open, not the lock.
fn lock_file(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tries = 1;
    let file = loop {
        match crate::secret::open_private(path) {
            Ok(file) => break file,
            Err(_) if tries < 3 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    };
    file.lock()?;
    Ok(file)
}

/// The lock everything that writes a copy, the ledger or the library goes
/// under. One that cannot be had is an error: the window and the core each
/// going ahead under their own mutex would each save the ledger as they read
/// it, losing or bringing back the other's records.
fn lock() -> Result<Locked, String> {
    lock_or("Nothing laid out")
}

/// `lock`, its refusal opening with what was not done.
/// Refused too while the settings were never read: where the library is, and who
/// gets what of it, is not known, and the default folder is not the person's.
fn lock_or(refused: &str) -> Result<Locked, String> {
    if let Some(why) = crate::settings::unread() {
        return Err(format!("{}. {refused}: {why}", crate::settings::UNREAD));
    }
    let threads = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = lock_path();
    match lock_file(&path) {
        Ok(file) => Ok(Locked { _file: Some(file), _threads: threads }),
        Err(e) => Err(format!(
            "{refused}: no lock on {}: {e}. Without it Luna's window and its core could undo each other's \
             changes; Luna's data folder needs a disk that can lock files",
            path.display()
        )),
    }
}

/// `lock` for what only reads — the overview the window takes at every focus,
/// a copy's differences: without the lock file it goes on under the mutex,
/// said once a run. The ledger is written whole (`Ledger::save`), so at
/// worst what it shows is a pass behind for a moment.
fn lock_to_read() -> Locked {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let threads = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = lock_path();
    let file = lock_file(&path);
    if let Err(e) = &file {
        if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            crate::log::warn("library", &format!("library lock {}: {e}; reading without it", path.display()));
        }
    }
    Locked { _file: file.ok(), _threads: threads }
}

/// The folder of instructions files, `<name>.md` each.
const INSTRUCTIONS_DIR: &str = "instructions";
/// Where the one instructions file lived while there could be only one;
/// `migrate_instructions` moves it into the folder.
const OLD_INSTRUCTIONS: &str = "instructions.md";
const SKILL_FILE: &str = "SKILL.md";
/// Backups older than this go at the next pass.
const BACKUP_DAYS: u64 = 30;
/// Under Luna's data: where 0.19, and 0.20 with `claudeFolderCopies`, kept
/// copies of the skills each folder's Claude Code sessions got; what is left
/// there is taken out (pass.rs `pass`, folders.rs `prune_folder_dirs`).
const FOLDERS_DIR: &str = "library-folders";
/// The marketplace a Codex account caches Luna's folder plugins under — no
/// name Codex keeps for its own, so none of its syncs prunes it.
pub(crate) const CODEX_MARKET: &str = "rm-luna";

/// Where the instructions go in an account of this provider.
fn instructions_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "CLAUDE.md",
        Provider::Codex => "AGENTS.md",
    }
}

/// The library's own folders and files, and Luna's notes beside it.
#[derive(Clone)]
struct Dirs {
    root: PathBuf,
    is_default: bool,
    /// `library-state.json`, `library-backups/` live here.
    data: PathBuf,
}

impl Dirs {
    fn open_root(&self) -> std::io::Result<crate::held::Dir> {
        if let Some(volume) = crate::core_volume::root() {
            let parent = crate::held::Dir::open_itself(volume)?;
            let library = parent.child_dir("library", false)?.ok_or(std::io::ErrorKind::NotFound)?;
            if !parent.same_device(&library)? {
                return Err(std::io::Error::other("The library is on another filesystem"));
            }
            return Ok(library);
        }
        crate::held::Dir::open_followed(&self.root)
    }

    fn current() -> Dirs {
        Self::for_source(crate::settings::get().library.source.as_deref())
    }
    fn for_source(source: Option<&str>) -> Dirs {
        let data = crate::paths::data_dir();
        #[cfg(test)]
        let data = test_data_dir().unwrap_or(data);
        let source = if crate::core_volume::root().is_some() { None } else { source };
        let root = source.map(PathBuf::from).unwrap_or_else(|| crate::core_volume::root().unwrap_or(&data).join("library"));
        Dirs { root, data, is_default: source.is_none() }
    }
    /// Makes the library's folder, which must not be there: Luna's own in its
    /// data folder private as it is made; one the person chose is theirs.
    fn make_root(&self) -> std::io::Result<()> {
        if self.is_default {
            crate::secret::make_own_dir(&self.root)
        } else {
            std::fs::create_dir(&self.root)
        }
    }
    fn instructions(&self) -> PathBuf {
        self.root.join(INSTRUCTIONS_DIR)
    }
    fn instructions_file(&self, name: &str) -> PathBuf {
        self.instructions().join(format!("{name}.md"))
    }
    fn skills(&self) -> PathBuf {
        self.root.join("skills")
    }
    fn folders(&self) -> PathBuf {
        self.data.join(FOLDERS_DIR)
    }
    fn ledger(&self) -> PathBuf {
        self.data.join(LEDGER_FILE)
    }
    /// The ledger again, as the last save wrote it: what a ledger that will
    /// not parse is taken from (`Ledger::kept_since`).
    fn kept_ledger(&self) -> PathBuf {
        self.data.join(KEPT_LEDGER_FILE)
    }
    fn unreadable_ledger(&self) -> PathBuf {
        self.data.join("library-state.json.unreadable")
    }
    /// Where 0.19 kept the bytes of every copy it wrote, for the window's
    /// differences: read by nothing now, and taken out at the first save of
    /// a ledger 0.19 wrote (`Ledger::older`).
    fn old_blobs(&self) -> PathBuf {
        self.data.join("library-blobs")
    }
    fn backups(&self) -> PathBuf {
        self.data.join("library-backups")
    }
    /// A rewrite after a library rename. If the destination folder vanished
    /// after the rename, the rewrite fails without making it again.
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        if self.root.starts_with(&self.data) {
            crate::secret::write_private_synced_as(path, bytes, TMP_SUFFIX).map_err(|e| format!("{}: {e}", path.display()))
        } else {
            write_in_place(path, bytes, true)
        }
    }
}

fn missing_folder(path: &Path) -> String {
    format!("The library folder {} is not there. Nothing is laid out until it is.", path.display())
}

#[derive(Serialize, Deserialize)]
struct SourceIdentity {
    path: String,
    id: String,
}

const LEDGER_FILE: &str = "library-state.json";
const KEPT_LEDGER_FILE: &str = "library-state.json.kept";

/// What Luna last wrote at each destination, file by file.
#[derive(Serialize, Deserialize, Default)]
struct Ledger {
    /// What the ledger's file is laid out as: `LEDGER_FORMAT` since 0.20,
    /// none (0) before.
    #[serde(default, serialize_with = "this_format")]
    format: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<SourceIdentity>,
    written: BTreeMap<String, Hashes>,
    /// Places Luna is never to adopt, by destination: edited account
    /// instructions left by a pass and copies 0.19 left as no longer wanted
    /// but changed there (its `kept`). They are the person's own even where
    /// they come to hold the library's very bytes. One goes once nothing is there.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    disowned: BTreeSet<String>,
    /// The manifests Luna wrote for a listed folder's plugin in a Codex
    /// account (folders.rs `codex_manifests`), by path: only these does it
    /// take out again.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    manifests: BTreeSet<String>,
    /// What Luna wrote. Older path-only notes do not authorize removal.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    manifest_hashes: BTreeMap<String, Hashes>,
    /// 0.19's `kept`, as it read: moved into `disowned` at the load, and
    /// named in the log once the ledger is saved without it. (0.19's
    /// `worded`, the line it wrote into each copy for a copy taken back into
    /// the library, is not read.)
    #[serde(default, rename = "kept", skip_serializing)]
    left_by_0_19: BTreeMap<String, serde::de::IgnoredAny>,
    /// Read from a file an earlier Luna wrote (`format` 0): its save is the
    /// 0.19 migration's, which takes `library-blobs/` out.
    #[serde(skip)]
    older: bool,
}

/// The ledger's layout since 0.20 (`Ledger::format`).
const LEDGER_FORMAT: u32 = 1;

impl Ledger {
    /// What Luna has now written at `key`: these files.
    fn wrote(&mut self, key: &str, hashes: Hashes) {
        self.written.insert(key.to_string(), hashes);
    }
    /// Every note of a place under the folder `from` now under `to`, which it
    /// was renamed to: kept under the spelling a pass will go by, a change of
    /// case alone included, since some lookups take a key as it is.
    fn moved(&mut self, from: &Path, to: &Path) {
        self.rekeyed(|k| moved_under(k, from, to));
    }
    /// Every note whose place `new` spells anew under that spelling.
    fn rekeyed(&mut self, new: impl Fn(&str) -> Option<String>) {
        fn rekey<V>(map: &mut BTreeMap<String, V>, new: &dyn Fn(&str) -> Option<String>) {
            let moving: Vec<(String, String)> = map.keys().filter_map(|k| Some((k.clone(), new(k)?))).collect();
            let values: Vec<(String, V)> = moving.into_iter().filter_map(|(old, new)| Some((new, map.remove(&old)?))).collect();
            map.extend(values);
        }
        rekey(&mut self.written, &new);
        rekey(&mut self.manifest_hashes, &new);
        for set in [&mut self.disowned, &mut self.manifests] {
            let moving: Vec<(String, String)> = set.iter().filter_map(|k| Some((k.clone(), new(k)?))).collect();
            for (old, new) in moving {
                set.remove(&old);
                set.insert(new);
            }
        }
    }
    /// Every note of a place under `dir` gone, as the folder is; whether there
    /// was any.
    fn dropped(&mut self, dir: &Path) -> bool {
        let count = |l: &Ledger| l.written.len() + l.disowned.len() + l.manifests.len();
        let before = count(self);
        self.written.retain(|k, _| !within(Path::new(k), dir));
        self.disowned.retain(|k| !within(Path::new(k), dir));
        self.manifests.retain(|k| !within(Path::new(k), dir));
        self.manifest_hashes.retain(|k, _| !within(Path::new(k), dir));
        before != count(self)
    }
}

#[cfg(test)]
thread_local! {
    /// The ledger refusing to be saved, as a full disk would.
    static SAVE_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `place` as it is spelled once the folder `from` it lies under is renamed
/// `to`; None where it lies elsewhere, or is that folder itself.
fn moved_under(place: &str, from: &Path, to: &Path) -> Option<String> {
    let at = Path::new(place);
    let depth = from.components().count();
    let head: PathBuf = at.components().take(depth).collect();
    if at.components().count() <= depth || ident(&head) != ident(from) {
        return None;
    }
    let rest: PathBuf = at.components().skip(depth).collect();
    Some(to.join(rest).to_string_lossy().into_owned())
}

impl Ledger {
    #[cfg(test)]
    fn load(dirs: &Dirs) -> Ledger {
        Self::read(dirs).unwrap().1
    }

    fn read(dirs: &Dirs) -> Result<(Option<Vec<u8>>, Ledger), String> {
        use std::io::ErrorKind::NotFound;
        let path = dirs.ledger();
        let failed = |e: &dyn std::fmt::Display| format!("The library ledger {} cannot be read ({e}). Layout is paused.", path.display());
        match Self::bytes_at(dirs, LEDGER_FILE) {
            Ok((bytes, saved)) => match Self::parse(&bytes) {
                Ok(ledger) => Ok((Some(bytes), ledger)),
                Err(e) => Self::kept_since(dirs, saved).ok_or_else(|| failed(&e)),
            },
            Err(e) if e.kind() == NotFound => {
                let aside = dirs.unreadable_ledger();
                match std::fs::symlink_metadata(&aside) {
                    Err(e) if e.kind() == NotFound => Ok((None, Self::default())),
                    Err(e) => Err(failed(&e)),
                    Ok(_) => Err(format!("The library ledger was set aside at {}. Restore it to resume layout.", aside.display())),
                }
            }
            Err(e) => Err(failed(&e)),
        }
    }

    /// A ledger file of the data dir and when it was written.
    fn bytes_at(dirs: &Dirs, name: &str) -> std::io::Result<(Vec<u8>, std::time::SystemTime)> {
        use std::io::Read;
        let dir = crate::held::Dir::open_followed(&dirs.data)?;
        let mut file = dir.open_file(name)?.ok_or(std::io::ErrorKind::NotFound)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok((bytes, file.metadata()?.modified()?))
    }

    /// The copy `store` keeps, for a ledger written at `saved` that will not
    /// parse. `store` writes the copy second, so an older one is not of that
    /// ledger: an earlier Luna, which keeps none, or a person wrote it since,
    /// and the copy could claim a file that is the person's by now.
    fn kept_since(dirs: &Dirs, saved: std::time::SystemTime) -> Option<(Option<Vec<u8>>, Ledger)> {
        let (bytes, _) = Self::bytes_at(dirs, KEPT_LEDGER_FILE).ok().filter(|(_, kept)| *kept >= saved)?;
        let ledger = Self::parse(&bytes).ok()?;
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            let (bad, copy) = (dirs.ledger(), dirs.kept_ledger());
            crate::log::warn(
                "library",
                &format!("the library ledger {} will not parse; its copy at {} is used", bad.display(), copy.display()),
            );
        });
        Some((Some(bytes), ledger))
    }

    fn for_layout(dirs: &Dirs, act: bool) -> Result<(Option<Vec<u8>>, Ledger), String> {
        Self::read(dirs).map_err(|problem| {
            let path = dirs.ledger();
            if act && std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && !crate::boundary::is_link(&m)) {
                let aside = dirs.unreadable_ledger();
                match rename_no_replace(&path, &aside) {
                    Ok(()) => {
                        let said = format!("{problem} The ledger was set aside at {}. Restore it to resume layout.", aside.display());
                        crate::log::warn("library", &said);
                        return said;
                    }
                    Err(e) => return format!("{problem} It could not be set aside at {} ({e}).", aside.display()),
                }
            }
            problem
        })
    }

    fn has_skills(&self) -> bool {
        self.written.values().any(|h| !is_file(h))
    }

    fn has_instructions(&self) -> bool {
        self.written.values().any(is_file)
    }
    /// The ledger in `bytes`, as every reader takes it: one an earlier Luna
    /// wrote brought up to this one's (0.19's `kept` into `disowned`, its
    /// blobs to go at the save, `older`), whichever way it is read.
    fn parse(bytes: &[u8]) -> Result<Ledger, serde_json::Error> {
        let mut ledger: Ledger = serde_json::from_slice(bytes)?;
        ledger.older = ledger.format == 0;
        ledger.disowned.extend(ledger.left_by_0_19.keys().cloned());
        Ok(ledger)
    }
    /// What the log says of 0.19's kept copies at the save that drops its
    /// record of them.
    fn left_by_0_19_line(&self) -> Option<String> {
        let left: Vec<&str> = self.left_by_0_19.keys().map(String::as_str).collect();
        (!left.is_empty()).then(|| {
            format!(
                "copies an earlier Luna left in place, no longer wanted but changed there, are the person's own now and stay: {}",
                left.join(", ")
            )
        })
    }
    fn save(&self, dirs: &Dirs) -> Result<(), String> {
        #[cfg(test)]
        if SAVE_FAILS.with(|f| f.get()) {
            return Err(format!("{}: will not write for the test", dirs.ledger().display()));
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        Self::store(dirs, text.as_bytes()).map_err(|e| format!("{}: {e}", dirs.ledger().display()))?;
        if let Some(line) = self.left_by_0_19_line() {
            crate::log::info("library", &line);
        }
        if self.older {
            drop_old_blobs(dirs);
        }
        Ok(())
    }
}

impl Ledger {
    /// `bytes` as the ledger, then as the copy kept beside it, each on disk
    /// before it is in place (a power cut would else leave a file of zeros).
    /// Nothing is written where both hold them already: a pass saves before
    /// each session's start. Luna's own, in the data dir: private like the
    /// rest of it, where `write_file` is for the copies in account folders.
    fn store(dirs: &Dirs, bytes: &[u8]) -> std::io::Result<()> {
        let at = |name| Self::bytes_at(dirs, name).ok().filter(|(there, _)| there == bytes).map(|(_, saved)| saved);
        if let (Some(saved), Some(kept)) = (at(LEDGER_FILE), at(KEPT_LEDGER_FILE)) {
            if kept >= saved {
                return Ok(());
            }
        }
        crate::secret::write_private_synced(&dirs.ledger(), bytes)?;
        let kept = dirs.kept_ledger();
        if let Err(e) = crate::secret::write_private_synced(&kept, bytes) {
            // The one there is of an earlier save: its time says so too,
            // unless the clock was set back since.
            let _ = std::fs::remove_file(&kept);
            crate::log::warn("library", &format!("no copy of the library ledger is kept at {}: {e}", kept.display()));
        }
        Ok(())
    }

    /// No ledger, as before the first save.
    fn forget(dirs: &Dirs) -> std::io::Result<()> {
        for path in [dirs.kept_ledger(), dirs.ledger()] {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

/// `Ledger::format` as every save writes it: this Luna's.
fn this_format<S: serde::Serializer>(_: &u32, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_u32(LEDGER_FORMAT)
}
