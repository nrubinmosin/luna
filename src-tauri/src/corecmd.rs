//! The commands the core answers for the window: everything that touches the
//! running sessions. The window passes them on (corelink.rs `request` /
//! `core_send`) and they land here, by name and with camelCase arguments.
//!
//! Only the commands in `COMMANDS` come through, each on its own lane (the
//! window sends each on it, and the core's endpoint takes it on no other,
//! coreproc.rs `off_lane`), and their path arguments are typed (boundary.rs):
//! a path of the wrong shape, or an account folder Luna does not list, is
//! refused as the arguments are read, before the function runs.

use crate::boundary::{AbsPath, AccountPath, OrEmpty, SETTINGS_MAX};
use crate::provider::Provider;
use crate::{
    library as lib,
    settings::{Audience, RunsOn},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::json;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

mod folders;
mod guest_file;

pub(crate) const ATTACHMENT_NEEDS_GUEST_UI: &str = "Attachments require a guest UI connection.";

/// How a command of the window's reaches the core.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lane {
    /// `request`: answered, and waited on.
    Call,
    /// `core_send`: keystrokes, resizes and the window's light or dark,
    /// written in order, never answered.
    Send,
}

/// Every command the window passes on to the core, and its lane. The window
/// refuses any other, or one on another lane (native.rs, corelink.rs
/// `passes`), and so does the core: `dispatch` any other, the endpoint one
/// on another lane (coreproc.rs `off_lane`). The protocol's own `hello`,
/// `info` and `shutdown` are not here, and only the link itself sends them.
/// native.rs's tests hold the window's names to these.
pub const COMMANDS: &[(&str, Lane)] = &[
    #[cfg(all(luna_test, target_os = "linux"))]
    ("environment_acceptance", Lane::Call),
    ("ensure_claude_session", Lane::Call),
    ("ensure_codex_session", Lane::Call),
    ("write_session", Lane::Send),
    ("resize_session", Lane::Send),
    ("follow_theme", Lane::Send),
    ("kill_session", Lane::Call),
    ("delete_session", Lane::Call),
    (luna_window::guest_attachment::COMMAND, Lane::Call),
    ("stop_all_sessions", Lane::Call),
    ("update_called_off", Lane::Call),
    ("orphan_sessions", Lane::Call),
    ("kill_orphan", Lane::Call),
    ("orphan_live", Lane::Call),
    ("sessions_meta", Lane::Call),
    ("clear_question", Lane::Call),
    ("session_modes", Lane::Call),
    ("session_properties", Lane::Call),
    ("background_helpers", Lane::Call),
    ("worktree_removals", Lane::Call),
    ("background_promote", Lane::Call),
    ("background_promoted", Lane::Call),
    ("background_kill", Lane::Call),
    ("background_delete", Lane::Call),
    ("background_at_stake", Lane::Call),
    ("helper_approval_answer", Lane::Call),
    ("background_transcript", Lane::Call),
    ("chat_names", Lane::Call),
    ("account_usage", Lane::Call),
    ("power_state", Lane::Call),
    ("set_keep_awake", Lane::Call),
    ("arm_power_off", Lane::Call),
    ("disarm_power_off", Lane::Call),
    ("library_overview", Lane::Call),
    ("library_folder_overview", Lane::Call),
    ("library_move_folder_rules", Lane::Call),
    ("library_sync", Lane::Call),
    ("library_set_source", Lane::Call),
    ("library_choose_instructions", Lane::Call),
    ("library_set_instructions", Lane::Call),
    ("library_set_accounts", Lane::Call),
    ("library_set_audience", Lane::Call),
    ("library_set_runs_on", Lane::Call),
    ("library_set_folder", Lane::Call),
    ("library_widen_folder", Lane::Call),
    ("library_set_folder_skill", Lane::Call),
    ("library_read", Lane::Call),
    ("library_write_checked", Lane::Call),
    ("library_check_system", Lane::Call),
    ("library_system_compare", Lane::Call),
    ("library_system_reset", Lane::Call),
    ("library_new_skill", Lane::Call),
    ("library_rename_skill", Lane::Call),
    ("library_delete_skill", Lane::Call),
    ("library_new_instructions", Lane::Call),
    ("library_rename_instructions", Lane::Call),
    ("library_delete_instructions", Lane::Call),
    ("library_hooks", Lane::Call),
    ("library_hook_view", Lane::Call),
    ("library_hook_approve", Lane::Call),
    ("library_hook_accounts", Lane::Call),
    ("library_hook_settle", Lane::Call),
    ("library_hook_look", Lane::Call),
    ("library_hook_put_back", Lane::Call),
    ("library_hook_rename", Lane::Call),
    ("library_hook_reach", Lane::Call),
    ("library_hook_delete", Lane::Call),
    ("library_hook_script", Lane::Call),
    ("library_hook_share", Lane::Call),
    ("settings_unread", Lane::Call),
    ("settings_defaults", Lane::Call),
    ("get_accounts_root", Lane::Call),
    ("set_accounts_root", Lane::Call),
    ("helper_settings", Lane::Call),
    ("set_max_helpers", Lane::Call),
    ("set_delegate_auto_compact_tokens", Lane::Call),
    ("set_agent_settings", Lane::Call),
    ("agent_blocked_accounts", Lane::Call),
    ("set_agent_account", Lane::Call),
    ("codex_trusted_roots", Lane::Call),
    ("edit_codex_trusted_root", Lane::Call),
    ("trust_codex_hooks", Lane::Call),
    ("set_trust_codex_hooks", Lane::Call),
    ("copy_on_select", Lane::Call),
    ("set_copy_on_select", Lane::Call),
    ("waiting_texts", Lane::Call),
    ("set_waiting_texts", Lane::Call),
    ("cli_status", Lane::Call),
    ("cli_versions", Lane::Call),
    ("cli_update_now", Lane::Call),
    ("cli_roll_back", Lane::Call),
    ("create_account", Lane::Call),
    ("account_identity", Lane::Call),
    ("edit_account_identity", Lane::Call),
    ("account_selectors", Lane::Call),
    ("move_account_selectors", Lane::Call),
    ("rename_account", Lane::Call),
    ("read_account_config", Lane::Call),
    ("account_settings_paste", Lane::Call),
    ("check_account_config", Lane::Call),
    ("format_account_config", Lane::Call),
    ("account_hooks", Lane::Call),
    ("account_hook_effects", Lane::Call),
    ("change_account_hook", Lane::Call),
    ("delete_account_checked", Lane::Call),
    ("account_limits", Lane::Call),
    ("codex_limits", Lane::Call),
    ("settings_sync_state", Lane::Call),
    ("set_settings_parent", Lane::Call),
    ("set_settings_sync_on_start", Lane::Call),
    ("claude_defaults", Lane::Call),
    ("claude_default_model", Lane::Call),
    ("claude_models", Lane::Call),
    ("codex_defaults", Lane::Call),
    ("codex_models", Lane::Call),
    ("chat_folder_check", Lane::Call),
    ("claude_folder_trusted", Lane::Call),
    ("claude_trusted_folders", Lane::Call),
    ("list_accounts", Lane::Call),
    ("folder_children", Lane::Call),
    ("project_folder_create", Lane::Call),
    ("read_guest_text_file", Lane::Call),
    ("guest_text_file_modified", Lane::Call),
    ("saved_title", Lane::Call),
    ("sync_settings_now", Lane::Call),
    ("save_account_config", Lane::Call),
    ("codex_folder_trusted", Lane::Call),
    ("claude_trust_folder", Lane::Call),
    ("claude_untrust_folder", Lane::Call),
];

/// The lane `cmd` comes on, or None for a command the window may not pass on.
pub fn lane(cmd: &str) -> Option<Lane> {
    COMMANDS.iter().find(|(c, _)| *c == cmd).map(|&(_, l)| l)
}

pub(crate) fn diagnostic_name(cmd: &str) -> &'static str {
    COMMANDS.iter().find(|(name, _)| *name == cmd).map_or("other-command", |&(name, _)| name)
}

/// Shared account policy has a single writer.
pub(crate) fn shared_account_command(cmd: &str) -> bool {
    matches!(
        cmd,
        "account_selectors"
            | "move_account_selectors"
            | "set_agent_account"
            | "library_set_audience"
            | "library_set_runs_on"
            | "library_choose_instructions"
            | "library_set_instructions"
            | "library_set_accounts"
            | "library_hooks"
            | "library_hook_view"
            | "library_hook_approve"
            | "library_hook_accounts"
            | "library_hook_settle"
            | "library_hook_look"
            | "library_hook_put_back"
            | "library_hook_rename"
            | "library_hook_reach"
            | "library_hook_delete"
            | "library_hook_script"
            | "library_hook_share"
    )
}

/// A checked argument into the plain one the function takes: a typed path
/// into its `String`, anything else as it is.
trait Arg<T> {
    fn arg(self) -> T;
}
impl<T> Arg<T> for T {
    fn arg(self) -> T {
        self
    }
}
impl Arg<String> for AbsPath {
    fn arg(self) -> String {
        self.into()
    }
}
impl Arg<Option<String>> for Option<AbsPath> {
    fn arg(self) -> Option<String> {
        self.map(Into::into)
    }
}
impl Arg<String> for AccountPath {
    fn arg(self) -> String {
        self.into()
    }
}

/// Account editor text can be 4 MiB before JSON escaping, so it travels in
/// base64. It must still be bounded and UTF-8 before reaching the editor.
#[derive(Deserialize)]
#[serde(try_from = "String")]
struct SettingsText(String);

impl TryFrom<String> for SettingsText {
    type Error = String;

    fn try_from(encoded: String) -> Result<Self, String> {
        let large = "The settings file is larger than 4 MiB";
        if encoded.len() > (SETTINGS_MAX as usize).div_ceil(3) * 4 {
            return Err(large.into());
        }
        let bytes = STANDARD.decode(encoded).map_err(|_| "Invalid settings payload")?;
        if bytes.len() as u64 > SETTINGS_MAX {
            return Err(large.into());
        }
        String::from_utf8(bytes).map(Self).map_err(|_| "Settings payload is not UTF-8".into())
    }
}

impl Arg<String> for SettingsText {
    fn arg(self) -> String {
        self.0
    }
}

/// Deserializes the window's arguments into the function's parameters, calls
/// it, and turns what it returns into the answer. `ok` for functions that
/// cannot fail; `res` for those returning `Result<_, String>`; `wait` in front
/// of either for an async one.
macro_rules! call {
    (@args $args:expr, $($name:ident : $ty:ty),*) => {{
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args { $($name: $ty),* }
        let a: Args = serde_json::from_value($args).map_err(bad_arguments)?;
        a
    }};
    (ok $args:expr, $f:path $(, $name:ident : $ty:ty)*) => {{
        let _a = call!(@args $args, $($name : $ty),*);
        Ok(serde_json::to_value($f($(_a.$name.arg()),*)).map_err(|e| e.to_string())?)
    }};
    (res $args:expr, $f:path $(, $name:ident : $ty:ty)*) => {{
        let _a = call!(@args $args, $($name : $ty),*);
        Ok(serde_json::to_value($f($(_a.$name.arg()),*)?).map_err(|e| e.to_string())?)
    }};
    (library $args:expr, $f:path $(, $name:ident : $ty:ty)*) => {{
        let _a = call!(@args $args, $($name : $ty),*);
        let mut reply = $f($(_a.$name.arg()),*)?;
        reply.discover_folders();
        answer(reply)
    }};
    (wait ok $args:expr, $f:path $(, $name:ident : $ty:ty)*) => {{
        let _a = call!(@args $args, $($name : $ty),*);
        Ok(serde_json::to_value(crate::runtime::block_on($f($(_a.$name.arg()),*))).map_err(|e| e.to_string())?)
    }};
    (wait res $args:expr, $f:path $(; $context:expr)? $(, $name:ident : $ty:ty)*) => {{
        let _a = call!(@args $args, $($name : $ty),*);
        Ok(serde_json::to_value(crate::runtime::block_on($f($($context,)? $(_a.$name.arg()),*))?).map_err(|e| e.to_string())?)
    }};
}

/// Answers one command. Blocks for as long as the command takes; the core
/// runs each on a thread of its own, keystrokes and the few that must keep
/// their order excepted (`in_order`, `in_turn`).
pub fn dispatch(cmd: &str, args: Value) -> Result<Value, String> {
    dispatch_as(cmd, args, None, crate::agents::update_call_offs(), None, &AtomicBool::new(true))
}

/// `dispatch`, asked on a connection from the window process `asker`
/// (coreproc.rs `requests`): an update's stop it starts makes it the
/// update's asker (`agents::freeze_for_update`). `call_offs`: the update's
/// call offs counted as the request was read, which an update's stop is
/// held to (`agents::freeze_for_update`). `open`: whether that connection
/// still stands, for what must not be done for a window that is gone.
pub fn dispatch_as(
    cmd: &str,
    args: Value,
    asker: Option<crate::agents::Window>,
    call_offs: u64,
    guest_ui: Option<crate::pty::GuestUi>,
    open: &AtomicBool,
) -> Result<Value, String> {
    use crate::{account_settings, accounts, agents, power, pty};
    use luna_window::account_hooks::{Change, Effects, HookFile, Place};
    use luna_window::shared_hooks::{Choice, Covered, Form, Replaced};
    let _maintenance = crate::environments::update::guest_command()?;
    if lane(cmd).is_none() {
        return Err(format!("the core has no command {cmd}"));
    }
    if shared_account_command(cmd) && crate::core_volume::root().is_some() {
        return Err("Shared account settings belong to This PC.".into());
    }
    // A command with no arguments may come with none at all.
    let args = if args.is_null() { Value::Object(Default::default()) } else { args };
    match cmd {
        // coreproc owns the lifetime of the staging batch on the guest UI
        // connection. Generic dispatch cannot act for that connection.
        luna_window::guest_attachment::COMMAND => Err(ATTACHMENT_NEEDS_GUEST_UI.into()),
        #[cfg(all(luna_test, target_os = "linux"))]
        "environment_acceptance" => crate::environments::provision_test::observe(args),
        "ensure_claude_session" => call!(wait res args, pty::ensure_claude_session; guest_ui,
            id: String, folder: AbsPath, account_path: AccountPath, model: String, effort: String,
            permission_mode: String, worktree: bool, worktree_name: Option<String>, resume: Option<String>,
            tools: Option<bool>, read_only: Option<bool>, agent: Option<String>, account_id: Option<String>,
            attach: Option<pty::Start>, editor: Option<String>),
        "ensure_codex_session" => call!(wait res args, pty::ensure_codex_session; guest_ui,
            id: String, folder: AbsPath, account_path: AccountPath, model: Option<String>, effort: String,
            approval: String, sandbox: String, worktree: Option<bool>, resume: Option<String>, login: bool,
            tools: Option<bool>, account_id: Option<String>, attach: Option<pty::Start>, approvals_reviewer: Option<String>,
            network_enabled: Option<bool>, trust_folder: Option<luna_window::dto::ProjectTrust>, editor: Option<String>),
        "write_session" => {
            call!(res args, pty::write_for, id: String, data: String, reply: Option<bool>, generation: Option<u64>, undo: Option<bool>)
        }
        "resize_session" => {
            call!(res args, pty::resize_session, id: String, cols: u16, rows: u16, pixel_width: Option<u16>, pixel_height: Option<u16>,
                reattach: Option<[u64; 2]>)
        }
        "follow_theme" => call!(ok args, crate::claude::theme::follow_theme, dark: bool),
        "kill_session" => call!(wait res args, pty::kill_session; guest_ui, id: String),
        "kill_orphan" => call!(wait res args, pty::kill_orphan, id: String, start: pty::Start),
        "orphan_live" => call!(ok args, pty::orphan_live, id: String, start: pty::Start),
        "delete_session" => call!(wait res args, pty::delete_session, id: String),
        "stop_all_sessions" => {
            let a = call!(@args args, confirmed: Vec<String>);
            serde_json::to_value(crate::runtime::block_on(pty::stop_all_sessions(asker, a.confirmed, call_offs))?)
                .map_err(|e| e.to_string())
        }
        "update_called_off" => call!(ok args, pty::update_called_off),
        "orphan_sessions" => call!(wait res args, pty::orphan_sessions, known: Vec<String>),
        // Each chat's account path is checked there, once a path a call.
        "sessions_meta" => call!(ok args, pty::sessions_meta, chats: Vec<pty::MetaAsk>),
        "clear_question" => call!(ok args, agents::clear_question, id: String, key: String),
        "session_modes" => call!(ok args, pty::session_modes, id: String),
        "session_properties" => call!(res args, agents::session_properties, id: String),
        "background_helpers" => call!(ok args, crate::background::background_helpers),
        "worktree_removals" => call!(ok args, pty::worktree_removals),
        "background_promote" => call!(res args, crate::background::background_promote_as, id: String, opening: Option<String>),
        "background_promoted" => call!(res args, crate::background::background_promoted_as,
            id: String, error: Option<String>, opening: Option<String>),
        "background_kill" => call!(ok args, crate::background::background_kill, id: String),
        "background_delete" => call!(res args, crate::background::background_delete,
            id: String, stop_working: Option<bool>, of_chat: Option<String>),
        "background_at_stake" => call!(ok args, crate::background::background_at_stake, ids: Vec<String>),
        "helper_approval_answer" => {
            let a = call!(@args args, id: String, allow: bool);
            if asker.is_none() {
                return Err("The answer to a helper's request must come from a window connection.".into());
            }
            agents::operator::answered(&a.id, a.allow)?;
            Ok(Value::Null)
        }
        "background_transcript" => call!(res args, crate::background::background_transcript,
            id: String, since: Option<u64>, file: Option<String>),
        "chat_names" => call!(ok args, agents::chat_names,
            names: HashMap<String, String>, groups: Option<HashMap<String, u32>>, given: Option<std::collections::HashSet<String>>),
        "account_usage" => {
            let account_usage = |usage, sender, seq| agents::account_usage(usage, sender, seq, || open.load(Ordering::SeqCst));
            call!(ok args, account_usage, usage: HashMap<String, Value>, sender: Option<String>, seq: Option<u64>)
        }
        "power_state" => call!(ok args, power::power_state),
        "set_keep_awake" => call!(res args, power::set_keep_awake, on: bool),
        "arm_power_off" => call!(res args, power::arm_power_off, action: String, quiet_s: u64, drain: Option<bool>),
        "disarm_power_off" => call!(ok args, power::disarm_power_off),
        "library_overview" => call!(library args, lib::library_overview),
        "library_folder_overview" => call!(library args, lib::library_folder_overview),
        "library_move_folder_rules" => {
            call!(res args, lib::library_move_folder_rules, provider: Option<Provider>, from: String, to: String)
        }
        "library_sync" => call!(library args, lib::library_sync, confirmation: Option<String>),
        "library_set_source" => {
            #[derive(Deserialize)]
            struct A {
                path: OrEmpty<AbsPath>,
            }
            let A { path } = parse(args)?;
            let mut reply = lib::library_set_source(path.into_string())?;
            reply.discover_folders();
            answer(reply)
        }
        "library_choose_instructions" => {
            let mut reply = lib::library_choose_instructions(parse(args)?)?;
            reply.discover_folders();
            answer(reply)
        }
        "library_set_instructions" => call!(library args, lib::library_set_instructions, name: String, accounts: Vec<String>),
        "library_set_accounts" => call!(library args, lib::library_set_accounts, skill: String, accounts: Vec<String>),
        "library_set_audience" => call!(library args, lib::library_set_audience, entry: lib::Entry, audience: Audience),
        "library_set_runs_on" => call!(library args, lib::library_set_runs_on, entry: lib::Entry, runs_on: RunsOn),
        "library_set_folder" => call!(library args, lib::library_set_folder, path: AbsPath, listed: bool),
        "library_widen_folder" => call!(library args, lib::library_widen_folder, path: AbsPath),
        "library_set_folder_skill" => {
            call!(library args, lib::library_set_folder_skill, path: AbsPath, skill: String, accounts: Option<Vec<String>>)
        }
        "library_read" => call!(res args, lib::library_read, entry: lib::Entry),
        "library_write_checked" => call!(library args, lib::library_write_checked,
            entry: lib::Entry,
            text: String,
            root: AbsPath,
            root_id: String,
            revision: Option<String>,
            force: bool),
        "library_check_system" => call!(ok args, lib::library_check_system, name: String, text: String),
        "library_system_compare" => call!(res args, lib::library_system_compare, name: String),
        "library_system_reset" => call!(library args, lib::library_system_reset, name: String),
        "library_new_skill" => call!(library args, lib::library_new_skill, name: String),
        "library_rename_skill" => call!(library args, lib::library_rename_skill, from: String, to: String),
        "library_delete_skill" => call!(library args, lib::library_delete_skill, name: String),
        "library_new_instructions" => call!(library args, lib::library_new_instructions, name: String),
        "library_rename_instructions" => call!(library args, lib::library_rename_instructions, from: String, to: String),
        "library_delete_instructions" => call!(library args, lib::library_delete_instructions, name: String),
        "library_hooks" => call!(res args, lib::library_hooks),
        "library_hook_view" => call!(res args, lib::library_hook_view, name: String, form: Form, accounts: Vec<String>,
            replaces: Option<Replaced>),
        "library_hook_approve" => call!(res args, lib::library_hook_approve, name: String, form: Form, digest: String,
            program: String, accounts: Vec<String>, replaces: Option<Replaced>, new: bool, covers: Vec<Covered>),
        "library_hook_accounts" => {
            call!(res args, lib::library_hook_accounts, name: String, tick: Vec<String>, untick: Vec<String>, environment: Option<String>)
        }
        "library_hook_settle" => call!(res args, lib::library_hook_settle, name: String, account: String, choice: Choice),
        "library_hook_look" => call!(res args, lib::library_hook_look, name: String),
        "library_hook_put_back" => call!(res args, lib::library_hook_put_back, name: String),
        "library_hook_rename" => call!(res args, lib::library_hook_rename, name: String, to: String),
        "library_hook_reach" => call!(res args, lib::library_hook_reach, name: String),
        "library_hook_delete" => call!(res args, lib::library_hook_delete, name: String, covers: Vec<Covered>),
        "library_hook_script" => call!(res args, lib::library_hook_script, path: AbsPath),
        "library_hook_share" => call!(res args, lib::library_hook_share, provider: Provider, name: String, account_id: String,
            file: HookFile, at: Place),
        "settings_unread" => call!(ok args, crate::settings::settings_unread),
        "settings_defaults" => call!(res args, crate::settings::start_with_defaults),
        "get_accounts_root" => call!(res args, crate::settings::get_accounts_root),
        "set_accounts_root" => {
            #[derive(Deserialize)]
            struct A {
                path: OrEmpty<AbsPath>,
            }
            let A { path } = parse(args)?;
            let _editing = account_settings::editing()?;
            let before = accounts::accounts_root().ok();
            let root = crate::settings::set_accounts_root(path.into_string())?;
            let changed = before.is_none_or(|before| before.as_os_str() != std::ffi::OsStr::new(&root.path));
            Ok(json!({ "path": root.path, "isDefault": root.is_default, "changed": changed }))
        }
        "helper_settings" => call!(ok args, agents::spawn::helper_settings),
        "set_max_helpers" => call!(res args, agents::spawn::set_max_helpers, n: u32),
        "set_delegate_auto_compact_tokens" => call!(res args, agents::spawn::set_delegate_auto_compact_tokens, tokens: u32),
        "set_agent_settings" => call!(res args, agents::spawn::set_agent_settings, on: bool),
        "agent_blocked_accounts" => call!(ok args, agents::spawn::account::agent_blocked_accounts),
        "set_agent_account" => {
            call!(res args, agents::spawn::account::set_agent_account, provider: Provider, name: String, allowed: bool)
        }
        "codex_trusted_roots" => call!(res args, crate::codex::trust::codex_trusted_roots),
        "edit_codex_trusted_root" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct A {
                root: AbsPath,
                add: bool,
            }
            let A { root, add } = parse(args)?;
            answer(crate::codex::trust::edit_codex_trusted_root(root.into(), add)?)
        }
        "trust_codex_hooks" => call!(res args, crate::settings::trust_codex_hooks),
        "set_trust_codex_hooks" => call!(res args, crate::settings::set_trust_codex_hooks, on: bool),
        "copy_on_select" => call!(ok args, crate::settings::copy_on_select),
        "set_copy_on_select" => call!(res args, crate::settings::set_copy_on_select, value: crate::settings::CopyOnSelect),
        "waiting_texts" => call!(res args, crate::settings::waiting_texts),
        "set_waiting_texts" => call!(res args, crate::settings::set_waiting_texts, value: luna_window::dto::WaitingTexts),
        "cli_status" => call!(ok args, crate::cli::cli_status, provider: Provider),
        "cli_versions" => call!(ok args, crate::cli::cli_versions, provider: Provider),
        "cli_update_now" => call!(ok args, crate::cli::cli_update_now, provider: Provider),
        "cli_roll_back" => call!(res args, crate::cli::cli_roll_back, provider: Provider, from: String),
        "create_account" => call!(res args, accounts::create_account, provider: Provider, name: String),
        "account_identity" => call!(res args, accounts::account_identity, provider: Provider, name: String),
        "edit_account_identity" => call!(res args, account_settings::edit_account_identity, provider: Provider, name: String),
        "account_selectors" => call!(res args, crate::library::account_selectors, provider: Provider, name: String, to: String),
        "move_account_selectors" => {
            call!(res args, crate::library::move_account_selectors, provider: Provider, name: String, to: String, revision: String)
        }
        "rename_account" => {
            let a = call!(@args args, provider: Provider, name: String, to: String, path: AbsPath, id: String,
                selectors: Option<crate::library::SelectorChoice>);
            let path: String = a.path.arg();
            match accounts::rename_account(a.provider, a.name, a.to, path.clone(), a.id.clone(), a.selectors) {
                Ok(account) => answer(account),
                // Only an explicit refusal with the original identity still
                // in place is distinguishable from a lost guest reply.
                Err(why) if guest_ui.is_some() && accounts::still_the_account(&path, &a.id).is_ok() => {
                    Ok(serde_json::json!({"refused":why}))
                }
                Err(why) => Err(why),
            }
        }
        "account_settings_paste" => {
            let _time = crate::diagnostics::time("background-command", "account_settings_paste");
            let request = serde_json::from_value(args).map_err(|_| "bad arguments: invalid settings paste request")?;
            account_settings::paste::command(request)
        }
        "read_account_config" => {
            let a = call!(@args args, provider: Provider, name: String, account_id: String);
            let mut file = answer(account_settings::read_account_config(a.provider, a.name, a.account_id)?)?;
            file["text"] = STANDARD.encode(file["text"].as_str().ok_or("missing settings text")?).into();
            Ok(file)
        }
        "check_account_config" => {
            call!(res args, account_settings::check_account_config, provider: Provider, name: String, account_id: String, text: SettingsText)
        }
        "format_account_config" => {
            let a = call!(@args args, provider: Provider, name: String, account_id: String, text: SettingsText);
            Ok(STANDARD.encode(account_settings::format_account_config(a.provider, a.name, a.account_id, a.text.0)?).into())
        }
        "account_hooks" => call!(res args, account_settings::account_hooks, provider: Provider, name: String, account_id: String),
        "account_hook_effects" => call!(
            res args, account_settings::account_hook_effects,
            provider: Provider, name: String, account_id: String, file: HookFile, revision: Option<String>, change: Change
        ),
        "change_account_hook" => call!(
            res args, account_settings::change_account_hook, provider: Provider, name: String, account_id: String,
            file: HookFile, revision: Option<String>, change: Change, effects: Effects
        ),
        "delete_account_checked" => {
            call!(res args, accounts::delete_account_checked, provider: Provider, name: String, path: AbsPath, id: String)
        }
        "account_limits" => limits(args, crate::claude::limits::fetch_limits),
        "codex_limits" => limits(args, crate::codex::limits::fetch_limits),
        "settings_sync_state" => call!(ok args, account_settings::settings_sync_state),
        "set_settings_parent" => call!(res args, account_settings::set_settings_parent, provider: Provider, parent: Option<String>),
        "set_settings_sync_on_start" => call!(res args, account_settings::set_settings_sync_on_start, on: bool),
        "claude_defaults" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                account_path: AccountPath,
                folder: OrEmpty<AbsPath>,
            }
            let A { account_path, folder } = parse(args)?;
            answer(crate::claude::defaults::claude_defaults(account_path.into(), folder.into_string()))
        }
        "claude_default_model" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                account_path: OrEmpty<AccountPath>,
                folder: OrEmpty<AbsPath>,
            }
            let A { account_path, folder } = parse(args)?;
            answer(crate::runtime::block_on(crate::claude::models::claude_default_model(account_path, folder.into_string())))
        }
        "claude_models" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                account_path: OrEmpty<AccountPath>,
            }
            let A { account_path } = parse(args)?;
            answer(crate::runtime::block_on(crate::claude::models::claude_models(account_path)))
        }
        "codex_defaults" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                account_path: OrEmpty<AccountPath>,
                folder: OrEmpty<AbsPath>,
                trust_folder: Option<luna_window::dto::ProjectTrust>,
            }
            let A { account_path, folder, trust_folder } = parse(args)?;
            answer(crate::runtime::block_on(crate::codex::defaults::codex_defaults(account_path, folder, trust_folder)))
        }
        "codex_models" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                account_path: OrEmpty<AccountPath>,
            }
            let A { account_path } = parse(args)?;
            answer(crate::runtime::block_on(crate::codex::models::codex_models(account_path)))
        }
        "chat_folder_check" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                folder: AbsPath,
                worktree: bool,
            }
            let A { folder, worktree } = parse(args)?;
            answer(crate::runtime::block_on(pty::folder::chat_folder_check(folder, worktree)))
        }
        "claude_folder_trusted" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct A {
                account_path: AccountPath,
                folder: AbsPath,
            }
            let A { account_path, folder } = parse(args)?;
            answer(crate::claude::trust::claude_folder_trusted(account_path, folder)?)
        }
        "list_accounts" => {
            let _ = call!(@args args,);
            let listed: Vec<_> = accounts::list_accounts()?
                .into_iter()
                .map(|a| {
                    let blocked = crate::account_blocks::for_account(a.provider, &a.path);
                    json!({ "provider": a.provider, "name": a.name, "path": a.path, "blocked": blocked })
                })
                .collect();
            Ok(Value::Array(listed))
        }
        "folder_children" => folders::children(args),
        "project_folder_create" if guest_ui.is_some() => folders::create(args),
        "project_folder_create" => Err("Creating project folders requires an environment window connection".into()),
        "read_guest_text_file" if guest_ui.is_some() => guest_file::read(args),
        "guest_text_file_modified" if guest_ui.is_some() => guest_file::modified(args),
        "read_guest_text_file" | "guest_text_file_modified" => Err(guest_file::NEEDS_GUEST_UI.into()),
        "saved_title" => saved_title(args),
        "sync_settings_now" => call!(res args, account_settings::sync_settings_now, provider: Provider),
        "save_account_config" => call!(
            res args, account_settings::write_account_config_checked,
            provider: Provider, name: String, account_id: String, encoded: String, revision: Option<String>, force: bool
        ),
        "codex_folder_trusted" => call!(res args, crate::codex::trust::codex_folder_trusted, account_path: AccountPath, folder: AbsPath),
        "claude_trust_folder" => call!(res args, crate::claude::trust::claude_trust_folder, account_path: AccountPath, folder: AbsPath),
        "claude_trusted_folders" => call!(res args, crate::claude::trust::claude_trusted_folders, account_path: AccountPath),
        "claude_untrust_folder" => {
            call!(res args, crate::claude::trust::claude_untrust_folder, account_path: AccountPath, folder: String)
        }
        other => Err(format!("the core has no command {other}")),
    }
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, String> {
    serde_json::from_value(args).map_err(bad_arguments)
}

/// An account's folder is checked against the accounts root as the arguments
/// are read, which settings never read leave unknown: said as that, since
/// nothing is wrong with the arguments.
fn bad_arguments(e: serde_json::Error) -> String {
    let said = e.to_string();
    if said.starts_with(crate::settings::UNREAD) {
        said
    } else {
        format!("bad arguments: {said}")
    }
}

fn answer<T: Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

/// `{ provider, accountPath, sessionId }`: the CLI's title for a session
/// that is not running (pty/probe.rs `saved_title`). The account path is held
/// to an account folder of Luna's as the arguments are read, before anything
/// under it is.
fn saved_title(args: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Args {
        provider: Provider,
        account_path: OrEmpty<AccountPath>,
        session_id: String,
    }
    let Args { provider, account_path, session_id } = serde_json::from_value(args).map_err(bad_arguments)?;
    serde_json::to_value(crate::pty::saved_title(provider, account_path, &session_id)).map_err(|e| e.to_string())
}

/// `{ accountPath, force }`: the account's limits, past the CLI's cache and a
/// 429 cool-off when `force` (the refresh button).
fn limits<T: Serialize>(a: Value, fetch: fn(&str, bool) -> Result<T, String>) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct A {
        account_path: AccountPath,
        #[serde(default)]
        force: bool,
    }
    let A { account_path, force } = parse(a)?;
    answer(fetch(&String::from(account_path), force)?)
}

/// Calls answered on the connection's own thread, one after another, in the
/// order they came. Only those whose order counts and nothing else tells: a
/// reattach reads the modes after the session it ensured, and the names sent
/// last are the ones that stand. Keystrokes, resizes and the theme, sent
/// unanswered, run there too, so none of these may wait for a file, a folder
/// or the settings (`in_turn`).
pub fn in_order(cmd: &str) -> bool {
    matches!(cmd, "session_modes" | "chat_names")
}

/// Calls of which one runs at a time and only the newest waits, on a thread
/// beside the keys (coreproc.rs `InTurn`): each says all there is to say, and
/// may wait for the disk. `account_usage` lists the account folders and may
/// write the settings. `power_state` waits for the disk too, but has a thread
/// for each call, as most have: the window orders the states by their revision,
/// and a listing that hangs must not keep the rule from it.
pub fn in_turn(cmd: &str) -> bool {
    cmd == "account_usage"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command about an account says that the settings do not read, not that
    /// something is wrong with the arguments.
    #[test]
    fn a_command_refused_over_unread_settings_says_so() {
        use crate::settings::{OwnSettings, UNREAD};
        let own = OwnSettings::new("commands", Some(OwnSettings::CUT));
        let account = own.dir.join("accounts/anthropic/open");
        for (cmd, args) in
            [("list_accounts", json!({})), ("saved_title", json!({ "provider": "claude", "accountPath": account, "sessionId": "s" }))]
        {
            let why = dispatch(cmd, args).unwrap_err();
            assert!(why.starts_with(UNREAD) && why.contains("settings.json"), "{cmd}: {why}");
        }
        let said = dispatch("settings_unread", json!({})).unwrap();
        assert_eq!((&said["path"], &said["gone"]), (&json!(own.path()), &json!(false)));
        assert!(dispatch("settings_defaults", json!({})).unwrap_err().contains("there again"));
        own.remove();
        assert_eq!(dispatch("settings_unread", json!({})).unwrap()["gone"], json!(true));
        dispatch("settings_defaults", json!({})).unwrap();
        assert_eq!(dispatch("settings_unread", json!({})).unwrap(), Value::Null);
    }

    #[test]
    fn guest_defaults_validate_on_guest() {
        #[cfg(target_os = "linux")]
        {
            for path in [r"C:\work\repo", "/work/../etc", "repo", "/work/./repo"] {
                let reply = dispatch("codex_defaults", json!({"accountPath": "", "folder": path}));
                assert!(reply.unwrap_err().starts_with("bad arguments"), "{path}");
            }
            assert!(dispatch("codex_defaults", json!({"accountPath": "", "folder": r"/work/Foo\Bar"})).is_ok());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_accounts_use_guest_root() {
        use std::{fs, path::Path};
        let tmp = std::env::temp_dir().join(format!("luna-guest-accounts-{}", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        let tmp = fs::canonicalize(tmp).unwrap();
        let ours = tmp.join(".luna/accounts/anthropic/work");
        let other = tmp.join("other/anthropic/work");
        fs::create_dir_all(&ours).unwrap();
        fs::create_dir_all(&other).unwrap();
        let root = crate::accounts::accounts_root_for(Some(other.to_str().unwrap()), Some(&tmp), || panic!("host default")).unwrap();
        assert_eq!(root, tmp.join(".luna/accounts"));
        assert!(crate::boundary::account_in(ours.to_str().unwrap(), &root).is_ok());
        assert!(crate::boundary::account_in(other.to_str().unwrap(), &root).is_err());
        for name in ["accounts", "library"] {
            assert!(crate::core_volume::reject_override(Some(&tmp), "/outside", &tmp.join(".luna"), name).is_err());
            assert!(crate::core_volume::reject_override(Some(&tmp), "", &tmp.join(".luna"), name).is_ok());
            assert!(crate::core_volume::reject_override(None, "/outside", Path::new("/data"), name).is_ok());
        }
        fs::rename(&root, tmp.join("moved")).unwrap();
        std::os::unix::fs::symlink(tmp.join("other"), &root).unwrap();
        assert!(crate::accounts::accounts_root_for(None, Some(&tmp), || unreachable!()).is_err());
        fs::remove_dir_all(&tmp).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn folder_children_is_bounded() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("luna-guest-folders-{}", std::process::id()));
        let work = root.join("projects");
        fs::create_dir_all(&work).unwrap();
        for i in 0..(folders::MAX_ENTRIES * 2) {
            fs::create_dir(work.join(format!("{i:04}{}", "\"".repeat(240)))).unwrap();
        }
        fs::write(work.join("file"), b"not a directory").unwrap();
        std::os::unix::fs::symlink("/tmp", work.join("link")).unwrap();
        let mut count = 0;
        let mut cursor = None::<String>;
        loop {
            let page = folders::page(&root, "", cursor.as_deref()).unwrap();
            let entries = page["entries"].as_array().unwrap();
            assert!(!entries.is_empty() && entries.len() <= folders::MAX_ENTRIES);
            assert!(entries.iter().all(|n| n.as_str().unwrap().ends_with('"')));
            assert!(serde_json::to_vec(&page).unwrap().len() <= folders::MAX_BYTES);
            count += entries.len();
            assert!(count <= folders::MAX_ENTRIES * 2);
            cursor = page["next"].as_str().map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(count, folders::MAX_ENTRIES * 2);
        assert_eq!(folders::page(&root, root.to_str().unwrap(), None).unwrap()["parent"], Value::Null);
        assert!(folders::page(&root, "/tmp", None).is_err());
        assert!(folders::page(&root, work.join("link").to_str().unwrap(), None).is_err());
        assert!(folders::page(&root, work.join("..").to_str().unwrap(), None).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_folder_browser_refuses_bad_requests_and_native_cores() {
        assert!(dispatch("folder_children", json!({"path":"relative"})).unwrap_err().starts_with("bad arguments"));
        assert!(dispatch("folder_children", json!({"path":"", "cursor":".."})).unwrap_err().contains("Invalid folder browser"));
        assert!(dispatch("folder_children", json!({"path":"", "cursor":null})).unwrap_err().contains("only available"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_listed_linux_folder_with_a_backslash_can_be_entered() {
        let root = std::env::temp_dir().join(format!("luna-folder-backslash-{}", crate::secret::random_hex(8)));
        let folder = root.join(r"projects/a\b");
        std::fs::create_dir_all(folder.join("nested")).unwrap();
        assert_eq!(folders::page(&root, "", None).unwrap()["entries"], json!([r"a\b"]));
        assert_eq!(folders::page(&root, folder.to_str().unwrap(), None).unwrap()["entries"], json!(["nested"]));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_endpoint_refuses_unbound_library_writes_and_account_deletes() {
        for (cmd, args) in [
            ("library_write", json!({"entry":{"instructions":"notes"},"text":"replacement"})),
            ("delete_account", json!({"provider":"claude","name":"work"})),
        ] {
            assert_eq!(lane(cmd), None);
            assert_eq!(dispatch(cmd, args).unwrap_err(), format!("the core has no command {cmd}"));
        }
    }

    /// The window's commands that may run a CLI at an account folder (a
    /// catalog miss runs Codex with `CODEX_HOME`, Claude Code with
    /// `CLAUDE_CONFIG_DIR`, at the path given), or read under one, take only
    /// an account of Luna's or none, through core dispatch: any
    /// other path is refused as the arguments are read, before anything runs.
    #[test]
    fn commands_that_may_run_a_cli_take_only_an_account_or_none() {
        let elsewhere = if cfg!(windows) { r"C:\Windows" } else { "/etc" };
        let up = if cfg!(windows) { r"C:\p\..\Windows" } else { "/p/../etc" };
        for account in [elsewhere, "relative", up] {
            for (cmd, body) in [
                ("codex_models", json!({ "accountPath": account })),
                ("claude_models", json!({ "accountPath": account })),
                ("codex_defaults", json!({ "accountPath": account, "folder": "" })),
                ("claude_defaults", json!({ "accountPath": account, "folder": "" })),
                ("claude_default_model", json!({ "accountPath": account, "folder": "" })),
                ("claude_folder_trusted", json!({ "accountPath": account, "folder": elsewhere })),
                ("claude_trusted_folders", json!({ "accountPath": account })),
                ("account_limits", json!({ "accountPath": account, "force": true })),
                ("codex_limits", json!({ "accountPath": account, "force": true })),
                ("saved_title", json!({ "provider": "claude", "accountPath": account, "sessionId": "x" })),
            ] {
                let r = dispatch(cmd, body.clone());
                assert!(r.as_ref().is_err_and(|e| e.starts_with("bad arguments")), "{cmd} {body}: {r:?}");
            }
            // The core's, which the window passes on as they are: their
            // arguments are read where they land (corecmd.rs).
            for cmd in ["codex_folder_trusted", "claude_trust_folder", "claude_untrust_folder"] {
                assert_eq!(lane(cmd), Some(Lane::Call));
                let r = dispatch(cmd, json!({ "accountPath": account, "folder": elsewhere }));
                assert!(r.as_ref().is_err_and(|e| e.starts_with("bad arguments")), "{cmd} {account}: {r:?}");
            }
        }
        // A folder of the wrong shape beside no account is refused too.
        let r = dispatch("codex_defaults", json!({ "accountPath": "", "folder": up }));
        assert!(r.is_err_and(|e| e.starts_with("bad arguments")));
        // None given: nothing to read or run, and an answer all the same.
        assert_eq!(dispatch("codex_models", json!({ "accountPath": "" })), Ok(json!([])));
        assert_eq!(dispatch("claude_models", json!({ "accountPath": "" })), Ok(json!([])));
        assert_eq!(dispatch("claude_default_model", json!({ "accountPath": "", "folder": "" })), Ok(Value::Null));
        assert!(dispatch("codex_defaults", json!({ "accountPath": "", "folder": "" })).is_ok());
        assert_eq!(dispatch("saved_title", json!({ "provider": "codex", "accountPath": "", "sessionId": "x" })), Ok(Value::Null));
    }

    #[test]
    fn properties_only_looks_up_a_bounded_session_id() {
        assert_eq!(dispatch("session_properties", serde_json::json!({ "id": "missing-properties-session" })), Ok(Value::Null));
        assert_eq!(dispatch("session_properties", serde_json::json!({ "id": "x".repeat(257) })), Err("invalid session ID".into()));
    }

    #[test]
    fn properties_returns_a_redacted_launch_and_no_registry_settings() {
        use crate::applied::{Item, PropertyScrub};
        let id = "properties-redacted-launch";
        let url = "https://url-user:url-password@host.test/query?token=query-secret";
        let bare = "sk-fixture-bare-model-token";
        let token = crate::agents::register(
            id,
            Provider::Claude,
            "properties-fixture",
            "properties-account",
            None,
            true,
            serde_json::json!({
                "private_field": "private-registry-setting",
                "model": bare,
                "effort": "Authorization: Bearer effort-secret",
                "constraints": [{"from": "parent", "text": r#"Provider connection {"X-API-Key": "json-header-secret"}"#}],
            }),
        )
        .unwrap();
        let record = crate::applied::record_launch(
            Provider::Claude,
            ["--settings", "secret-settings.json", "-c", &token, "--model", bare],
            &[
                Item::Model.with(format!("--model {bare}")),
                Item::Model.with(format!("model {url} of the thread")),
                Item::HelperMcpAlone.with("Thread config http_headers_helper=header-secret"),
            ],
            id,
            &PropertyScrub::new(&[("HELPER_HTTP_HEADER", "header-secret".into())]),
        );
        crate::agents::record_chat_launch(id, 100, record);
        let response = dispatch("session_properties", serde_json::json!({ "id": id })).unwrap();
        let serialized = response.to_string();
        for secret in [
            token.as_str(),
            "secret-settings.json",
            "private-registry-setting",
            "url-password",
            "query-secret",
            "effort-secret",
            "header-secret",
            "json-header-secret",
            bare,
        ] {
            assert!(!serialized.contains(secret));
        }
        assert_eq!(response["launch"]["command"], "claude --settings [redacted] -c [redacted] --model [redacted]");
        assert_eq!(response["launchModel"], format!("custom model ({} bytes)", bare.len()));
        assert_eq!(response["launchModelComparable"], false);
        assert_eq!(response["launchEffort"], "custom effort (35 bytes)");
        assert_eq!(response["constraints"][0], "parent · [redacted]");
        assert_eq!(response["startedMs"], 100);
        crate::agents::forget(id);
    }

    /// The writes that may wait out a model ask's lock on the account's
    /// `.claude.json` (account_settings `rewriting_claude_config`, up to 35 s,
    /// claude/models.rs `ASK_WAIT`) reach the core by `core_call`, which the
    /// window runs off its own thread, and the core answers each on a thread
    /// of its own: neither the window nor the core's connection waits on them.
    #[test]
    fn writes_that_may_wait_on_a_model_ask_run_off_every_shared_thread() {
        for cmd in ["claude_trust_folder", "claude_untrust_folder"] {
            assert!(COMMANDS.iter().any(|(c, lane)| *c == cmd && matches!(lane, Lane::Call)), "{cmd} is a core call");
            assert!(!in_order(cmd), "{cmd} is not answered on the connection's thread");
        }
    }

    /// What may wait for a file or a folder is answered beside the keys.
    #[test]
    fn a_call_that_may_wait_for_the_disk_is_not_answered_among_the_keys() {
        for cmd in ["account_usage", "power_state"] {
            assert_eq!(lane(cmd), Some(Lane::Call));
            assert!(!in_order(cmd), "{cmd} would hold up the keys");
        }
        assert!(in_turn("account_usage") && !in_turn("power_state"), "one that hangs would hold the other");
    }

    #[test]
    fn arguments_arrive_as_the_page_names_them() {
        // A session that is not there, asked for in the page's own words:
        // the call reaches the function and its answer comes back.
        assert_eq!(dispatch("session_modes", json!({ "id": "nobody" })), Ok(Value::from("")));
        assert!(dispatch("write_session", json!({ "id": "nobody", "data": "x" })).unwrap_err().contains("no such session"));
        assert!(dispatch("session_modes", json!({})).unwrap_err().contains("bad arguments"));
        assert!(dispatch("nope", Value::Null).unwrap_err().contains("no command"));
        assert!(dispatch("power_state", Value::Null).is_ok(), "no arguments at all");
    }

    #[test]
    fn every_listed_command_is_answered_and_nothing_else_is() {
        // Arguments of the wrong shape must be refused. An attachment has
        // a connection-specific dispatcher and refuses this entry point.
        for (cmd, _) in COMMANDS {
            let guest_only = matches!(*cmd, "project_folder_create" | "read_guest_text_file" | "guest_text_file_modified");
            let guest_ui = guest_only.then(crate::pty::GuestUi::default);
            let err = dispatch_as(cmd, json!("not an object"), None, crate::agents::update_call_offs(), guest_ui, &AtomicBool::new(true))
                .unwrap_err();
            if *cmd == luna_window::guest_attachment::COMMAND {
                assert_eq!(err, ATTACHMENT_NEEDS_GUEST_UI);
            } else {
                assert!(err.contains("bad arguments"), "{cmd}: {err}");
            }
        }
        // The call dispatcher refuses protocol commands and retired calls.
        for cmd in ["hello", "info", "shutdown", "background_move", "background_move_targets", "codex_trust_folder", ""] {
            assert!(lane(cmd).is_none(), "{cmd}");
            assert!(dispatch(cmd, Value::Null).unwrap_err().contains("no command"), "{cmd}");
        }
    }

    #[test]
    fn folder_placement_overview_requires_a_guest_core() {
        assert_eq!(dispatch("library_folder_overview", json!({})), Err("Environment folder placement requires a guest core.".into()));
        assert_eq!(
            dispatch("library_move_folder_rules", json!({"from":"review","to":"audit"})),
            Err("Environment folder rules require a guest core.".into())
        );
    }

    #[test]
    fn an_operators_answer_requires_the_window_role() {
        let answer = json!({ "id": "0".repeat(32), "allow": true });
        assert!(dispatch("helper_approval_answer", answer.clone()).unwrap_err().contains("window connection"));
        let window = Some(crate::agents::Window::of(std::process::id()));
        let e = dispatch_as("helper_approval_answer", answer, window, 0, None, &AtomicBool::new(true)).unwrap_err();
        assert!(e.contains("no longer open"), "a request nobody made: {e}");
    }

    #[test]
    fn bad_paths_are_refused_before_anything_runs() {
        let rel = "projects/p";
        let up = if cfg!(windows) { r"C:\p\..\Windows" } else { "/p/../etc" };
        let elsewhere = if cfg!(windows) { r"C:\Windows" } else { "/etc" };
        let session = |folder: &str, account: &str| {
            json!({ "id": "x", "folder": folder, "accountPath": account, "model": "m", "effort": "e",
                    "permissionMode": "default", "worktree": false, "sandbox": "s", "approval": "a", "login": false })
        };
        for (cmd, args) in [
            ("ensure_claude_session", session(rel, elsewhere)),
            ("ensure_claude_session", session(up, elsewhere)),
            ("ensure_codex_session", session(elsewhere, up)),
            // A real folder, but no account of Luna's.
            ("ensure_claude_session", session(elsewhere, elsewhere)),
            ("codex_folder_trusted", json!({ "accountPath": elsewhere, "folder": elsewhere })),
            ("codex_folder_trusted", json!({ "accountPath": up, "folder": elsewhere })),
            ("claude_trust_folder", json!({ "accountPath": elsewhere, "folder": elsewhere })),
            ("claude_untrust_folder", json!({ "accountPath": elsewhere, "folder": elsewhere })),
            ("claude_trusted_folders", json!({ "accountPath": up })),
            ("chat_folder_check", json!({ "folder": up, "worktree": true })),
            ("set_accounts_root", json!({ "path": up })),
            ("edit_codex_trusted_root", json!({ "root": up, "add": true })),
            ("rename_account", json!({ "provider": "claude", "name": "a", "to": "b", "id": "id", "path": up })),
            ("delete_account_checked", json!({ "provider": "codex", "name": "a", "id": "id", "path": up })),
            ("library_set_source", json!({ "path": up })),
            ("library_set_folder", json!({ "path": up, "listed": true })),
            ("library_widen_folder", json!({ "path": up })),
            ("library_set_folder_skill", json!({ "path": up, "skill": "x", "accounts": null })),
            ("library_write_checked", json!({ "entry": {"skill": "x"}, "text": "", "root": up, "rootId": "id", "force": false })),
        ] {
            // Refused as the arguments are read: the session or trust function
            // behind it never runs.
            let err = dispatch(cmd, args).unwrap_err();
            let why = ["not a usable path", "account folder", "Documents directory"];
            assert!(err.starts_with("bad arguments") && why.iter().any(|w| err.contains(w)), "{cmd}: {err}");
        }
    }

    #[test]
    fn selector_commands_validate_names_and_answers_before_changing_settings() {
        for cmd in ["account_selectors", "move_account_selectors"] {
            assert!(matches!(lane(cmd), Some(Lane::Call)));
            let args = json!({"provider":"codex","name":"bad/path","to":"work","revision":"old"});
            assert!(dispatch(cmd, args).unwrap_err().contains("invalid characters"));
        }
        let args = json!({"provider":"codex","name":"work","to":"new","id":"id","path":std::env::current_dir().unwrap(),
            "selectors":{"revision":"test","moveShared":true,"extra":1}});
        assert!(dispatch("rename_account", args).unwrap_err().contains("bad arguments"));
    }

    #[test]
    fn account_settings_text_is_bounded_even_when_encoded() {
        for text in ["???".into(), STANDARD.encode([0xff]), STANDARD.encode(vec![b'x'; SETTINGS_MAX as usize + 1])] {
            for cmd in ["check_account_config", "format_account_config"] {
                let result = dispatch(cmd, json!({"provider":"claude", "name":"work", "accountId":"id", "text":text}));
                assert!(result.unwrap_err().starts_with("bad arguments"), "{cmd}");
            }
        }
    }

    /// One look at every chat: each answered, in the order asked, and a chat
    /// whose account path is none of Luna's answered as one with no session,
    /// nothing under the path read. One bad path does not fail the others.
    #[test]
    fn every_chat_is_looked_at_in_one_call_a_bad_account_path_answering_nothing() {
        let elsewhere = if cfg!(windows) { r"C:\Windows" } else { "/etc" };
        let chats = json!({ "chats": [
            { "id": "sm-a", "accountPath": elsewhere },
            { "id": "sm-b", "accountPath": "projects/p" },
            { "id": "sm-c", "accountPath": elsewhere },
        ] });
        let none = |id: &str| json!({ "id": id, "meta": null });
        assert_eq!(dispatch("sessions_meta", chats), Ok(json!([none("sm-a"), none("sm-b"), none("sm-c")])));
        assert_eq!(dispatch("sessions_meta", json!({ "chats": [] })), Ok(json!([])));
        assert!(dispatch("sessions_meta", json!({ "chats": [{ "id": "x" }] })).unwrap_err().starts_with("bad arguments"));
    }
}
