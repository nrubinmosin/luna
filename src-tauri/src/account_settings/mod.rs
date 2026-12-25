//! An account's own settings file — Claude Code's `settings.json`, Codex's
//! `config.toml` — as Luna copies it: a "parent" account per provider whose
//! file the others get an exact copy of. Credentials, logins and Codex's
//! trusted projects never travel.
//!
//! Luna writes no setting into an account for its own sake: what a CLI needs
//! inside Luna is passed at every launch (claude/launch.rs, codex/launch.rs).
//! Two things no launch can pass are written: Claude Code's copy-on-select
//! (claude/config.rs), and on Windows a theme file of Luna's own
//! (claude/theme.rs). The editor saves the person's settings as written.
//!
//! This module holds the lock every change of those files goes under. The
//! rest is split by what it does:
//!
//! - `editor`: the native window's settings editor, and its list of an
//!   account's own hooks.
//! - `files`: the shared paths and syntax checks, and writes for sync.
//! - `sync`: a parent account's file copied onto the others.

use crate::provider::Provider;
use serde::Serialize;
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

mod editor;
mod files;
mod sync;
#[cfg(test)]
mod testkit;

// Every file of the module reaches the others' items through `use super::*`,
// and the rest of the crate keeps its `crate::account_settings::X` paths.
pub(crate) use editor::hook_files;
pub(crate) use editor::paste;
pub(crate) use editor::{
    account_hook_effects, account_hooks, change_account_hook, check_account_config, edit_account_identity, format_account_config,
    read_account_config, write_account_config_checked,
};
use files::*;
pub(crate) use sync::*;
#[cfg(test)]
use testkit::*;

/// Where the per-account locks of `rewriting_claude_config` are, in the data
/// dir (paths.rs `OWN_NAMES`).
pub(crate) const CLAUDE_CONFIG_LOCKS: &str = "claude-config-locks";

/// One rewrite of an account's `.claude.json` at a time, between Luna's own
/// writes (a trust mark, copy-on-select: claude/config.rs `edit`) and a
/// Claude Code that Luna starts on the account only to ask it something
/// (claude/models.rs): the CLI rewrites the file from what it read as it
/// starts, so a write made meanwhile would be lost. Per account, so another account's write never
/// waits, and a file lock, since the window and the core both take it.
/// Waits up to `wait` for it, then says why not.
pub(crate) fn rewriting_claude_config(account_path: &str, wait: std::time::Duration) -> Result<std::fs::File, String> {
    use sha2::Digest;
    let dir = crate::paths::data_dir().join(CLAUDE_CONFIG_LOCKS);
    let hash = sha2::Sha256::digest(crate::paths::path_key(account_path).as_bytes());
    let name: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("{name}.lock"));
    let file = crate::secret::private_dir(&dir)
        .and_then(|()| crate::secret::open_private(&path))
        .map_err(|e| format!("no lock on {}: {e}", path.display()))?;
    let deadline = std::time::Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(format!("{account_path}: Claude Code is reading this account's settings; try again in a moment"))
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(format!("no lock on {}: {e}", path.display())),
        }
    }
}

/// `editing`'s hold, for as long as it lives.
pub(crate) struct Editing {
    _here: std::sync::MutexGuard<'static, ()>,
    // Unlocked as it closes.
    _everywhere: std::fs::File,
}

#[cfg(test)]
thread_local! {
    /// Where this test's lock is, in place of the data dir's.
    static LOCK_AT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn lock_path() -> PathBuf {
    #[cfg(test)]
    if let Some(path) = LOCK_AT.with(|p| p.borrow().clone()) {
        return path;
    }
    crate::paths::data_dir().join("account-settings.lock")
}

/// One change of the accounts' config files at a time. Each reads its file,
/// changes it and writes it back, and two at once — a sync, a chat starting
/// that writes its folder's trust — would each write back
/// what it read without the other's change. A read that decides a write
/// belongs inside this. A file lock as well as a mutex: the window writes them
/// and so does the core, and a lock that cannot be had is an error, as each
/// going ahead under its own mutex would lose the other's change. The CLIs
/// write them too, which nothing here can hold back; account_use.rs says what
/// can be done about that.
pub(crate) fn editing() -> Result<Editing, String> {
    let here = EDITING.lock().unwrap_or_else(|e| e.into_inner());
    let path = lock_path();
    let file = crate::secret::open_private(&path).and_then(|f| f.lock().map(|()| f));
    match file {
        Ok(file) => Ok(Editing { _here: here, _everywhere: file }),
        Err(e) => Err(format!("Nothing written: no lock on {}: {e}", path.display())),
    }
}

/// `editing()`'s mutex, shared by both ways of taking it.
static EDITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `editing()` for what must not wait on it for long, a chat's start among
/// them: waits up to `wait` for both holds, then says why not.
pub(crate) fn editing_within(wait: std::time::Duration) -> Result<Editing, String> {
    use std::sync::TryLockError;
    let deadline = std::time::Instant::now() + wait;
    let busy = || "Nothing written: another change of the accounts' files is under way; try again in a moment".to_string();
    // A step's sleep, cut to the time left: none past the deadline, the
    // last try coming as it falls.
    let pause = || {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return false;
        }
        std::thread::sleep(left.min(std::time::Duration::from_millis(20)));
        true
    };
    let here = loop {
        match EDITING.try_lock() {
            Ok(here) => break here,
            Err(TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(TryLockError::WouldBlock) if pause() => {}
            Err(TryLockError::WouldBlock) => return Err(busy()),
        }
    };
    let path = lock_path();
    let file = crate::secret::open_private(&path).map_err(|e| format!("Nothing written: no lock on {}: {e}", path.display()))?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Editing { _here: here, _everywhere: file }),
            Err(std::fs::TryLockError::WouldBlock) if pause() => {}
            Err(std::fs::TryLockError::WouldBlock) => return Err(busy()),
            Err(std::fs::TryLockError::Error(e)) => return Err(format!("Nothing written: no lock on {}: {e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claude_config_rewrite_waits_only_for_the_same_account() {
        let short = std::time::Duration::from_millis(200);
        let one = format!("/luna-test/{}/one", std::process::id());
        let two = format!("/luna-test/{}/two", std::process::id());
        let held = rewriting_claude_config(&one, short).unwrap();
        let started = std::time::Instant::now();
        let why = rewriting_claude_config(&one, short).unwrap_err();
        assert!(why.contains("try again"), "{why}");
        assert!(started.elapsed() >= short, "it waited before giving up");
        // Another account's write does not wait on it.
        let other = rewriting_claude_config(&two, std::time::Duration::ZERO).unwrap();
        drop((held, other));
        assert!(rewriting_claude_config(&one, std::time::Duration::ZERO).is_ok(), "free once let go");
    }

    #[test]
    fn no_shared_lock_means_nothing_is_written() {
        let d = dir("no-lock");
        let p = d.to_string_lossy().into_owned();
        std::fs::write(d.join("settings.json"), r#"{"disableAllHooks":true}"#).unwrap();
        std::fs::write(d.join("config.toml"), "model = \"x\"\n").unwrap();
        let parent = dir("no-lock-parent");
        std::fs::write(parent.join("settings.json"), "{}").unwrap();
        // A folder where the lock file should be: as good as one unwritable
        // while the account files are not.
        LOCK_AT.with(|l| *l.borrow_mut() = Some(d.clone()));
        assert!(sync_one(Provider::Claude, &parent.to_string_lossy(), &p).is_err());
        assert!(crate::claude::trust::trust_folder(&p, "/somewhere").is_err());
        std::fs::write(d.join(".claude.json"), r#"{"copyOnSelect":true}"#).unwrap();
        let copy = crate::claude::config::apply_copy_on_select(&p, crate::settings::CopyOnSelect::Off, std::time::Duration::ZERO);
        assert!(copy.is_some_and(|a| a.value.starts_with("off: not written: ")), "the chat starts, nothing written");
        LOCK_AT.with(|l| *l.borrow_mut() = None);
        assert_eq!(std::fs::read_to_string(d.join(".claude.json")).unwrap(), r#"{"copyOnSelect":true}"#);
        assert_eq!(std::fs::read_to_string(d.join("settings.json")).unwrap(), r#"{"disableAllHooks":true}"#);
        assert_eq!(std::fs::read_to_string(d.join("config.toml")).unwrap(), "model = \"x\"\n");
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&parent);
    }

    /// The timed hold gives up once its wait is out, whoever holds the
    /// lock: this process or another.
    #[test]
    fn a_timed_hold_gives_up_on_a_held_lock() {
        let d = dir("timed");
        let path = d.join("account-settings.lock");
        LOCK_AT.with(|l| *l.borrow_mut() = Some(path.clone()));
        let short = std::time::Duration::from_millis(150);
        let theirs = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).unwrap();
        theirs.lock().unwrap();
        let started = std::time::Instant::now();
        assert!(editing_within(short).err().is_some_and(|e| e.contains("under way")));
        assert!(started.elapsed() >= short, "it waited");
        drop(theirs);
        let held = editing_within(std::time::Duration::from_secs(5)).unwrap();
        let (got, came) = std::sync::mpsc::channel();
        let other = std::thread::spawn(move || {
            LOCK_AT.with(|l| *l.borrow_mut() = Some(path));
            got.send(editing_within(std::time::Duration::from_millis(100)).is_err()).unwrap();
        });
        assert!(came.recv().unwrap(), "held in this process: the other thread gave up");
        other.join().unwrap();
        drop(held);
        LOCK_AT.with(|l| *l.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_lock_keeps_out_whoever_holds_the_file_another_way() {
        // What another process does: its own handle on the same file.
        let d = dir("lock-held");
        let path = d.join("account-settings.lock");
        let theirs = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).unwrap();
        theirs.lock().unwrap();
        let (got, came) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            LOCK_AT.with(|l| *l.borrow_mut() = Some(path));
            let held = editing().map(|_| ());
            got.send(()).unwrap();
            held
        });
        assert!(came.recv_timeout(std::time::Duration::from_millis(150)).is_err(), "it went ahead under the other's lock");
        drop(theirs);
        came.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        waiter.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}
