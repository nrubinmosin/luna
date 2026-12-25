//! The Library's hooks: a command that a CLI runs on an event without asking,
//! so what runs is a version the person approved in the window and never what
//! the Library folder happens to hold (docs/adr/0049).
//!
//! - `version`: all that decides what runs, and its digest.
//! - `store`: the approved versions and the index in Luna's data.
//! - `programs`: the interpreter by its full path, and each CLI's command.
//! - `folder`: the hook's folder in the Library, for reading and backing up.
//! - `settle`: one hook on one account: written, changed, taken out, or left
//!   for the person to say.
//! - `start`: what a session's start does, Codex's trust for it included.
//! - `commands`: the window's.
//! - `places`: the environments a hook is ticked for, on This PC.
//! - `guest`: the same hooks inside an environment.
//! - `wire`: what the two say to each other.
//!
//! What stands in an account's files is changed under the lock on the accounts'
//! settings, taken before the Library's own (`lock`), as a rename of an account
//! takes them.
//!
//! An environment has an index and versions of its own, made to say what This PC
//! sends it, and refuses the commands: nothing is approved or ticked there.

use super::*;
use crate::account_settings::hook_files::HookFiles;
use luna_window::account_hooks::FileHooks;
use luna_window::shared_hooks::*;

mod commands;
mod folder;
#[cfg(any(test, target_os = "linux"))]
mod guest;
mod places;
mod programs;
mod settle;
mod start;
mod store;
#[cfg(test)]
mod tests;
mod version;
mod wire;

pub(crate) use commands::*;
use folder::*;
#[cfg(target_os = "linux")]
pub(crate) use guest::{hooks_respond, hooks_seeded};
pub(crate) use places::*;
use programs::*;
use settle::*;
pub(crate) use start::*;
pub(crate) use store::HOOKS_DIR;
use store::*;
use version::*;
use wire::*;
pub(crate) use wire::{HookList, HOOKS_ANSWER, HOOKS_SHARE, HOOKS_WIRE};

/// An account as the index has it.
fn account_key(provider: Provider, name: &str) -> String {
    format!("{}/{name}", provider.as_str())
}

pub(super) fn index_reads(dirs: &Dirs) -> Result<(), String> {
    Store::of(dirs).index().map(drop)
}

/// A new account has no ticks, whatever one of its name had before.
pub(crate) fn forget_account(provider: Provider, name: &str) -> Result<(), String> {
    follow_account(&Dirs::current(), provider, name, None).map(drop)
}

/// `--hooks-left`'s exit code where entries of the Library's hooks are still in
/// the accounts, or may be (windows/hooks.nsh).
pub(crate) const HOOKS_LEFT: i32 = 3;

/// `luna --hooks-left`, for the uninstaller before it removes anything: the
/// accounts run the hooks without Luna, and nothing of Luna's is then left to
/// take them out.
pub(crate) fn hooks_left_from_args() -> bool {
    if std::env::args().nth(1).as_deref() != Some("--hooks-left") {
        return false;
    }
    // The folder may be gone in a moment: a question about it leaves nothing.
    crate::paths::set_data_dir(crate::paths::data_dir_untouched());
    if entries_left(&Store { root: crate::paths::data_dir().join(HOOKS_DIR) }) {
        std::process::exit(HOOKS_LEFT);
    }
    true
}

/// Those that an account kept as its own run from the folder too. Without a
/// word from the index of what the folder is for, or from an account, some may
/// be.
fn entries_left(store: &Store) -> bool {
    let Ok(index) = store.index() else { return true };
    let kept = || {
        let roots = index.roots.iter().filter(|root| !gone(root)).cloned().collect();
        digests_in(&roots).map_or(true, |named| !named.is_empty())
    };
    !index.laid.is_empty() || (store.root.is_dir() && !store.has_index()) || kept()
}

/// Marks the entries of the Library's hooks in an account's own list: the
/// window shows each on its hook's page, and only what is left as the
/// account's own. Without a word from the index none is marked.
pub(crate) fn mark_entries(provider: Provider, name: &str, files: &mut [FileHooks]) {
    if let Ok(root) = crate::accounts::accounts_root() {
        mark(&Store::of(&Dirs::current()), &root, provider, name, files);
    }
}

fn mark(store: &Store, root: &Path, provider: Provider, name: &str, files: &mut [FileHooks]) {
    let Ok(index) = store.index() else { return };
    let Some(laid) = index.laid.get(&account_key(provider, name)) else { return };
    let Ok(read) = HookFiles::read(root, provider, name) else { return };
    for (hook, laid) in laid {
        for entry in [&laid.now, &laid.next].into_iter().flatten() {
            // Twice there it is not told which is Luna's, and both stay listed.
            let stands = read.find(&entry.own);
            let [(file, at)] = stands.as_slice() else { continue };
            let listed = files.iter_mut().filter(|f| f.file == *file).flat_map(|f| &mut f.hooks);
            listed.filter(|h| h.at == *at).for_each(|h| h.library = Some(index.called(hook).to_owned()));
        }
    }
}

/// The index follows an account renamed (`to`) or deleted (None). What it was
/// before, for the caller to put back, where it changed.
pub(super) fn follow_account(dirs: &Dirs, provider: Provider, from: &str, to: Option<&str>) -> Result<Option<Before>, String> {
    let store = Store::of(dirs);
    let mut index = store.index()?;
    let before = index.clone();
    if !index.follow(&account_key(provider, from), to.map(|to| account_key(provider, to)).as_deref()) {
        return Ok(None);
    }
    store.save(&index)?;
    Ok(Some(Before(store, before)))
}

pub(super) struct Before(Store, Index);

impl Before {
    pub fn put_back(self) -> Result<(), String> {
        self.0.save(&self.1)
    }
}
