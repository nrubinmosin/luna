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
//!
//! What stands in an account's files is changed under the lock on the accounts'
//! settings, taken before the Library's own (`lock`), as a rename of an account
//! takes them.
//!
//! On This PC alone: an environment has no index, gets no hook and refuses the
//! commands.

use super::*;
use luna_window::shared_hooks::*;

mod commands;
mod folder;
mod programs;
mod settle;
mod start;
mod store;
#[cfg(test)]
mod tests;
mod version;

pub(crate) use commands::*;
use folder::*;
use programs::*;
use settle::*;
pub(crate) use start::*;
pub(crate) use store::HOOKS_DIR;
use store::*;
use version::*;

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
