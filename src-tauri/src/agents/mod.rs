//! Sessions run by sessions. A chat started with Luna's MCP server attached
//! can spawn helpers — another model, another account — send them text, read
//! what they answered, wait for them, and stop or delete them. This module is the registry behind those tools: who is who,
//! who may touch whom.
//!
//! Every helper runs in the background, in the core (background/); the window
//! runs only the person's own chats (docs/adr/0001-session-state-lives-in-the-cli.md),
//! and a helper the person opens as a chat is handed over to them for good
//! (handover.rs). Lineage lives here: every session registered with a parent is
//! that parent's, and a caller may only reach its own descendants — except a
//! person's chat, which may list every session and, told `scope: "all"`, type a
//! message into one and read or wait on its answer, which is how sessions talk
//! to each other (the message says whose it is); a helper reaches its own
//! subtree and nothing past it (registry.rs `persons_chat_in`). Interrupting,
//! stopping and deleting stay with the lineage. Helpers outlive their parent: they pass to its parent, or with none
//! stand alone, the window's to manage (see `forget`).
//!
//! A helper does not report back on its own the way a subagent does: its
//! answer sits in its own transcript until someone waits for it or reads it.
//! A caller that asked something (spawn, send) and ended its turn without
//! collecting the answer would sit idle beside a helper that finished long
//! ago, so the notifier here types a one-line notice into the caller once it
//! is idle: the helper answered, stopped on a prompt, or exited.

pub(crate) mod admission;
mod answer;
mod ask;
pub(crate) mod authority;
mod delivery;
pub(crate) mod escalate;
mod handover;
mod held;
mod keep;
mod list;
mod lost;
mod notifier;
pub(crate) mod operator;
mod owed;
mod persist;
mod question;
mod read;
mod registry;

#[cfg(windows)]
pub(crate) fn known_account_paths() -> Vec<std::path::PathBuf> {
    let registry = registry::reg().lock().unwrap_or_else(|e| e.into_inner());
    registry.known.values().filter(|known| !known.account_path.is_empty()).map(|known| known.account_path.as_str().into()).collect()
}
mod said;
pub(crate) mod spawn;
mod stretch;
mod teardown;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
pub(crate) use test_support::sweep_includes;
mod wait;

pub(crate) use admission::{command_prefix, command_reach_now};
#[cfg(test)]
pub use answer::answer;
pub(crate) use answer::QUOTING;
pub use answer::{answer_asking, Given};
#[cfg(test)]
pub(crate) use ask::DETAIL_MAX;
pub use ask::{on_hook, resolve_option, state_of, Ask, AskQuestion, AskSource};
pub(crate) use delivery::Reader;
pub use delivery::{notes_dir, notes_of, old_notes_ms, send};
#[cfg(test)]
pub(crate) use delivery::{with_no_notes, with_notes_at};
pub use handover::{carried_into, opening_lapsed, started_in, take_over};
pub use held::held_count;
/// The worktree a spawn naming no folder would take from where the caller's
/// shell is, for the MCP edge's tests.
#[cfg(test)]
pub(crate) fn caller_worktree_for_test(caller: &str) -> Option<String> {
    spawn::folder::caller_worktree(caller)
}
pub(crate) use keep::hold as hold_notes;
pub use list::{account_get, account_list, session_get, session_list, SessionQuery};
pub(crate) use list::{resolve_session, session_properties, SessionTarget};
pub use lost::undelivered_left;
pub(crate) use notifier::places_pending;
pub use notifier::{notify, NOTICE_TAG};
pub use owed::{callers_owed, moved_onto_stdin, resumed, retry_deliveries};
#[cfg(target_os = "linux")]
pub(crate) use persist::Leaving;
pub use persist::{
    admit_shutdown, call_off_update, freeze_chats, freeze_for_update, newer_build, restore_chats, restore_update_stop, save_chats,
    stopped_for_update, take_up_spawns, thaw_chats, tie_back, ties_of_each, update_call_offs, window_came, Stop, Ties, Window,
};
#[cfg(test)]
pub(crate) use persist::{chats_frozen, stops_for_test};
pub(crate) use persist::{of_retired_handoff, retired_opening, without_handed_off};
pub use question::{clear_question, question_of};
pub(crate) use read::{observe_claude_switch, observe_transcript};
pub use read::{read, report_get, Message};
#[cfg(test)]
pub(crate) use registry::set_name;
#[cfg(test)]
pub use registry::set_task_for_test;
#[cfg(test)]
pub use registry::DEV_CALLER;
pub(crate) use registry::{
    authenticated_mcp, mint, provider_of, record_chat_launch, still_persons_chat, turn_exited, turn_starts, Standing,
};
pub use registry::{
    caller_of, chat_name, chat_names, for_log, has_tools, in_scope, is_known, is_persons_chat, label, name_given, own_or_self, parent_of,
    presented, presenting, register, register_dev_caller, resumes_on_restart, scope_all, session_exited, settings_of, shown, task_of,
};
pub(crate) use registry::{
    carry_codex_project_hooks, codex_chat_project_hooks, codex_chat_trust_key, hook_skips, CODEX_PROJECT_HOOKS, CODEX_TRUST,
};
pub use registry::{helpers_owing, key_generation, ownership_of};
pub(crate) use said::{copy_file, note_file};
pub use spawn::account::account_usage;
#[cfg(any(test, luna_test))]
pub use spawn::spawn;
pub use spawn::{spawn_asking, Constraint, SpawnParams};
pub(crate) use stretch::{Most, Stretch, Taken};
#[cfg(test)]
pub use teardown::news_for;
pub use teardown::{at_stake, delete, delete_by_user, forget, kill, may_end, queued_refused, turn_began, turn_folder_skills, AtStake};
pub use wait::{report_reply, wait, wait_many, ReportPart};

use held::held_sender;
use notifier::notifier;

#[cfg(test)]
pub(crate) fn chat_transcript(id: &str) -> Option<std::path::PathBuf> {
    read::transcript_path(crate::pty::manager(), id)
}

/// Starts the notifier and what types in the sends held for people, once.
pub fn init() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::Builder::new().name("luna-notifier".into()).spawn(notifier).expect("spawn notifier thread");
        std::thread::Builder::new().name("luna-held".into()).spawn(held_sender).expect("spawn held sender thread");
    });
}
