//! The in-app windows over the main one: the library, settings, the accounts
//! and the environments (library/, settings/, accounts/, environments/). One is up at a time, over a
//! scrim that keeps the window below from being clicked, the way the page's
//! dialogs sit over it; Esc or its close button closes it. Each asks the host
//! for what the page's dialog asks for, by the same commands (`cmd`), and
//! shows long work by its state in words: nothing spins.
//!
//! Who opens them: the title bar's buttons (title_bar.rs; Settings moves to
//! the status bar when that comes), the demo scenes and, in the test build,
//! its driver (drive.rs). The layer starts below the title bar, so the
//! window's own buttons and the panels' stay in reach.

#[cfg(any(test, feature = "shots"))]
pub mod demo;
mod properties;
#[cfg(test)]
mod tests;

use crate::accounts::AccountsPanel;
use crate::environments::EnvironmentsPanel;
use crate::library::LibraryPanel;
use crate::models::Models;
use crate::scale::u;
use crate::selector::Selector;
use crate::settings::SettingsPanel;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyView, App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, KeyBinding, ParentElement, Render, Styled,
    Window, actions, div,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The commands the panels name, beside `cmd::ALL` and the desktop's (a test
/// in luna_lib holds its dispatch to these too). Their arguments and answers
/// are the page's (`src/ipc/library.ts`, `accounts.ts`, `cli.ts`, `trust.ts`,
/// `agents.ts`, `accountSettings.ts`), but for `window_prefs`,
/// `set_window_prefs`, `app_version`, `library_rename_skill`,
/// `library_write_checked`, the draft's, `account_identity`,
/// `delete_account_checked`, which are the native window's own.
pub mod cmd {
    pub const LIBRARY_INBOX: &str = "library_inbox";
    pub const LIBRARY_REVIEW: &str = "library_review";
    /// The rows waiting in Review, for the status bar: `{"pending": n}`.
    pub const LIBRARY_PENDING: &str = "library_pending";
    /// With no arguments, the Accept all plan; with its `token` and the `ids`
    /// shown, accepts them together.
    pub const LIBRARY_BATCH: &str = "library_batch";
    pub const LIBRARY_OVERVIEW: &str = "library_overview";
    pub const LIBRARY_FOLDER_OVERVIEW: &str = "library_folder_overview";
    pub const LIBRARY_MOVE_FOLDER_RULES: &str = "library_move_folder_rules";
    pub const LIBRARY_SYNC: &str = "library_sync";
    pub const LIBRARY_SET_SOURCE: &str = "library_set_source";
    pub const LIBRARY_CHOOSE_INSTRUCTIONS: &str = "library_choose_instructions";
    pub const LIBRARY_SET_INSTRUCTIONS: &str = "library_set_instructions";
    pub const LIBRARY_SET_ACCOUNTS: &str = "library_set_accounts";
    pub const LIBRARY_SET_AUDIENCE: &str = "library_set_audience";
    pub const LIBRARY_SET_RUNS_ON: &str = "library_set_runs_on";
    pub const LIBRARY_SET_FOLDER: &str = "library_set_folder";
    pub const LIBRARY_WIDEN_FOLDER: &str = "library_widen_folder";
    pub const LIBRARY_SET_FOLDER_SKILL: &str = "library_set_folder_skill";
    pub const LIBRARY_READ: &str = "library_read";
    /// `{ entry, text, root, rootId, revision, force }`: `Written`, a save bound to
    /// the library and the file as they were read (library/editor.rs).
    pub const LIBRARY_WRITE_CHECKED: &str = "library_write_checked";
    /// `{}`: the editor's text not saved when the window last went, if any.
    pub const LIBRARY_DRAFT: &str = "library_draft";
    /// `{ draft }`: keeps it; `{ draft: null, forget: id }` forgets the one
    /// kept only while it is that editor's. Sent, in order.
    pub const SET_LIBRARY_DRAFT: &str = "set_library_draft";
    pub const LIBRARY_CHECK_SYSTEM: &str = "library_check_system";
    pub const LIBRARY_SYSTEM_COMPARE: &str = "library_system_compare";
    pub const LIBRARY_SYSTEM_RESET: &str = "library_system_reset";
    pub const LIBRARY_NEW_SKILL: &str = "library_new_skill";
    pub const LIBRARY_RENAME_SKILL: &str = "library_rename_skill";
    pub const LIBRARY_DELETE_SKILL: &str = "library_delete_skill";
    pub const LIBRARY_NEW_INSTRUCTIONS: &str = "library_new_instructions";
    pub const LIBRARY_RENAME_INSTRUCTIONS: &str = "library_rename_instructions";
    pub const LIBRARY_DELETE_INSTRUCTIONS: &str = "library_delete_instructions";
    pub const LIBRARY_OPEN: &str = "library_open";
    /// The Library's own hooks (shared_hooks.rs `Listing`). Each command that
    /// changes one answers with all of them as they stand then.
    pub const LIBRARY_HOOKS: &str = "library_hooks";
    pub const LIBRARY_HOOK_VIEW: &str = "library_hook_view";
    pub const LIBRARY_HOOK_APPROVE: &str = "library_hook_approve";
    pub const LIBRARY_HOOK_ACCOUNTS: &str = "library_hook_accounts";
    pub const LIBRARY_HOOK_SETTLE: &str = "library_hook_settle";
    pub const LIBRARY_HOOK_LOOK: &str = "library_hook_look";
    pub const LIBRARY_HOOK_PUT_BACK: &str = "library_hook_put_back";
    pub const LIBRARY_HOOK_RENAME: &str = "library_hook_rename";
    pub const LIBRARY_HOOK_REACH: &str = "library_hook_reach";
    pub const LIBRARY_HOOK_DELETE: &str = "library_hook_delete";
    pub const LIBRARY_HOOK_SCRIPT: &str = "library_hook_script";
    pub const LIBRARY_HOOK_SHARE: &str = "library_hook_share";

    /// `{}`: `Prefs`, the window's own preferences.
    pub const WINDOW_PREFS: &str = "window_prefs";
    /// `{ prefs }`: keeps them. Sent, so changes reach the host in order.
    pub const SET_WINDOW_PREFS: &str = "set_window_prefs";
    /// `OldPrefs` (import.rs), what 0.19's window kept of them: each taken
    /// only where the host keeps none yet, so a choice made here, or one
    /// taken before, stays. Answered with `Prefs` as they then are.
    pub const IMPORT_WINDOW_PREFS: &str = "import_window_prefs";
    /// `{}`: Luna's version, the app's (this crate has its own).
    pub const APP_VERSION: &str = "app_version";
    pub const GET_ACCOUNTS_ROOT: &str = "get_accounts_root";
    pub const SET_ACCOUNTS_ROOT: &str = "set_accounts_root";
    /// `{ on, confirmed }`: on only with the window's own yes.
    pub const HELPER_SETTINGS: &str = "helper_settings";
    pub const SET_MAX_HELPERS: &str = "set_max_helpers";
    pub const SET_DELEGATE_AUTO_COMPACT_TOKENS: &str = "set_delegate_auto_compact_tokens";
    /// `{ on }`: whether chats may read and change Luna's settings; answered as `HELPER_SETTINGS`.
    pub const SET_AGENT_SETTINGS: &str = "set_agent_settings";
    pub const TRUST_CODEX_HOOKS: &str = "trust_codex_hooks";
    pub const SET_TRUST_CODEX_HOOKS: &str = "set_trust_codex_hooks";
    pub const CODEX_TRUSTED_ROOTS: &str = "codex_trusted_roots";
    pub const EDIT_CODEX_TRUSTED_ROOT: &str = "edit_codex_trusted_root";
    /// `{}`: copy on select as Settings has it, `off`, `on` or
    /// `account` (left as the account has it).
    pub const COPY_ON_SELECT: &str = "copy_on_select";
    /// `{ value }`: answered with the value as it then stands.
    pub const SET_COPY_ON_SELECT: &str = "set_copy_on_select";
    /// `{}`: `WaitingTexts`, what a report ends on when it waits for the person.
    pub const WAITING_TEXTS: &str = "waiting_texts";
    /// `{ value }`: answered with the texts as they are then kept.
    pub const SET_WAITING_TEXTS: &str = "set_waiting_texts";
    pub const CLI_STATUS: &str = "cli_status";
    pub const CLI_VERSIONS: &str = "cli_versions";
    pub const CLI_UPDATE_NOW: &str = "cli_update_now";
    pub const CLI_ROLL_BACK: &str = "cli_roll_back";

    /// The window's own (`crate::cmd`): the chat list asks for it too.
    pub const LIST_ACCOUNTS: &str = crate::cmd::LIST_ACCOUNTS;
    pub const CREATE_ACCOUNT: &str = "create_account";
    pub const ACCOUNT_SELECTORS: &str = "account_selectors";
    pub const MOVE_ACCOUNT_SELECTORS: &str = "move_account_selectors";
    pub const RENAME_ACCOUNT: &str = "rename_account";
    /// `{ provider, name }`: `{ path, id }`, the folder the Delete... question
    /// names.
    pub const ACCOUNT_IDENTITY: &str = "account_identity";
    pub const ACCOUNT_SETTINGS_PASTE: &str = "account_settings_paste";
    pub const EDIT_ACCOUNT_IDENTITY: &str = "edit_account_identity";
    pub const READ_ACCOUNT_CONFIG: &str = "read_account_config";
    pub const CHECK_ACCOUNT_CONFIG: &str = "check_account_config";
    pub const FORMAT_ACCOUNT_CONFIG: &str = "format_account_config";
    pub const WRITE_ACCOUNT_CONFIG_CHECKED: &str = "write_account_config_checked";
    pub const ACCOUNT_HOOKS: &str = "account_hooks";
    /// `{ accountPath }`: the folders a Claude Code account trusts
    /// (dto.rs `ClaudeTrustedFolder`).
    pub const CLAUDE_TRUSTED_FOLDERS: &str = "claude_trusted_folders";
    /// `{ accountPath, folder }`: whether there was a mark to take back.
    pub const CLAUDE_UNTRUST_FOLDER: &str = "claude_untrust_folder";
    /// The account's identity with `{ file, revision, change }`
    /// (account_hooks.rs `Change`): what it would do to other hooks.
    pub const ACCOUNT_HOOK_EFFECTS: &str = "account_hook_effects";
    /// The same with the `effects` the person was told of: written as Edit
    /// settings saves.
    pub const CHANGE_ACCOUNT_HOOK: &str = "change_account_hook";
    pub const ACCOUNT_CONFIG_DRAFT: &str = "account_config_draft";
    pub const REVIEW_ACCOUNT_CONFIG_DRAFT: &str = "review_account_config_draft";
    pub const DISCARD_ACCOUNT_CONFIG_DRAFT: &str = "discard_account_config_draft";
    pub const SET_ACCOUNT_CONFIG_DRAFT: &str = "set_account_config_draft";
    /// `{ provider, name, path, id }`: deleted only while it is still that
    /// folder.
    pub const DELETE_ACCOUNT_CHECKED: &str = "delete_account_checked";
    pub const ACCOUNT_LIMITS: &str = "account_limits";
    pub const CODEX_LIMITS: &str = "codex_limits";
    pub const SETTINGS_SYNC_STATE: &str = "settings_sync_state";
    pub const SET_SETTINGS_PARENT: &str = "set_settings_parent";
    pub const SET_SETTINGS_SYNC_ON_START: &str = "set_settings_sync_on_start";
    pub const SYNC_SETTINGS_NOW: &str = "sync_settings_now";
    /// `{}`: the accounts agents may not spawn on, as `provider/name`.
    pub const AGENT_BLOCKED_ACCOUNTS: &str = "agent_blocked_accounts";
    /// `{ provider, name, allowed }`: the list as it is then.
    pub const SET_AGENT_ACCOUNT: &str = "set_agent_account";

    pub const ENVIRONMENT_LIST: &str = "environment_list";
    pub const ENVIRONMENT_CREATE: &str = "environment_create";
    pub const ENVIRONMENT_ATTACH: &str = "environment_attach";
    pub const ENVIRONMENT_START: &str = "environment_start";
    pub const ENVIRONMENT_STOP: &str = "environment_stop";
    pub const ENVIRONMENT_OPEN_TERMINAL: &str = "environment_open_terminal";
    pub const ENVIRONMENT_REMOVE: &str = "environment_remove";
    pub const ENVIRONMENT_FORGET: &str = "environment_forget";
    pub const ENVIRONMENT_UPDATE: &str = "environment_update";
    pub const ENVIRONMENT_RECOVER: &str = "environment_recover";
    pub const ENVIRONMENT_WORK: &str = "environment_work";
    pub const ENVIRONMENT_CANCEL_CREATE: &str = "environment_cancel_create";
    pub const ENVIRONMENT_HOST_READ: &str = "environment_host_read";
    pub const ENVIRONMENT_REVOKE_NETWORK: &str = "environment_revoke_network";

    pub const CALLED: &[&str] = &[
        ENVIRONMENT_LIST,
        ENVIRONMENT_CREATE,
        ENVIRONMENT_ATTACH,
        ENVIRONMENT_START,
        ENVIRONMENT_STOP,
        ENVIRONMENT_OPEN_TERMINAL,
        ENVIRONMENT_REMOVE,
        ENVIRONMENT_FORGET,
        ENVIRONMENT_UPDATE,
        ENVIRONMENT_RECOVER,
        ENVIRONMENT_WORK,
        ENVIRONMENT_CANCEL_CREATE,
        ENVIRONMENT_HOST_READ,
        LIBRARY_INBOX,
        LIBRARY_REVIEW,
        LIBRARY_PENDING,
        LIBRARY_BATCH,
        LIBRARY_OVERVIEW,
        LIBRARY_FOLDER_OVERVIEW,
        LIBRARY_MOVE_FOLDER_RULES,
        LIBRARY_SYNC,
        LIBRARY_SET_SOURCE,
        LIBRARY_CHOOSE_INSTRUCTIONS,
        LIBRARY_SET_INSTRUCTIONS,
        LIBRARY_SET_ACCOUNTS,
        LIBRARY_SET_AUDIENCE,
        LIBRARY_SET_RUNS_ON,
        LIBRARY_SET_FOLDER,
        LIBRARY_WIDEN_FOLDER,
        LIBRARY_SET_FOLDER_SKILL,
        LIBRARY_READ,
        LIBRARY_WRITE_CHECKED,
        LIBRARY_DRAFT,
        LIBRARY_CHECK_SYSTEM,
        LIBRARY_SYSTEM_COMPARE,
        LIBRARY_SYSTEM_RESET,
        LIBRARY_NEW_SKILL,
        LIBRARY_RENAME_SKILL,
        LIBRARY_DELETE_SKILL,
        LIBRARY_NEW_INSTRUCTIONS,
        LIBRARY_RENAME_INSTRUCTIONS,
        LIBRARY_DELETE_INSTRUCTIONS,
        LIBRARY_OPEN,
        LIBRARY_HOOKS,
        LIBRARY_HOOK_VIEW,
        LIBRARY_HOOK_APPROVE,
        LIBRARY_HOOK_ACCOUNTS,
        LIBRARY_HOOK_SETTLE,
        LIBRARY_HOOK_LOOK,
        LIBRARY_HOOK_PUT_BACK,
        LIBRARY_HOOK_RENAME,
        LIBRARY_HOOK_REACH,
        LIBRARY_HOOK_DELETE,
        LIBRARY_HOOK_SCRIPT,
        LIBRARY_HOOK_SHARE,
        WINDOW_PREFS,
        IMPORT_WINDOW_PREFS,
        APP_VERSION,
        GET_ACCOUNTS_ROOT,
        SET_ACCOUNTS_ROOT,
        HELPER_SETTINGS,
        SET_MAX_HELPERS,
        SET_DELEGATE_AUTO_COMPACT_TOKENS,
        SET_AGENT_SETTINGS,
        CODEX_TRUSTED_ROOTS,
        EDIT_CODEX_TRUSTED_ROOT,
        TRUST_CODEX_HOOKS,
        SET_TRUST_CODEX_HOOKS,
        COPY_ON_SELECT,
        SET_COPY_ON_SELECT,
        WAITING_TEXTS,
        SET_WAITING_TEXTS,
        CLI_STATUS,
        CLI_VERSIONS,
        CLI_UPDATE_NOW,
        CLI_ROLL_BACK,
        CREATE_ACCOUNT,
        ACCOUNT_SELECTORS,
        MOVE_ACCOUNT_SELECTORS,
        RENAME_ACCOUNT,
        ACCOUNT_IDENTITY,
        EDIT_ACCOUNT_IDENTITY,
        ACCOUNT_SETTINGS_PASTE,
        READ_ACCOUNT_CONFIG,
        CHECK_ACCOUNT_CONFIG,
        FORMAT_ACCOUNT_CONFIG,
        WRITE_ACCOUNT_CONFIG_CHECKED,
        ACCOUNT_HOOKS,
        CLAUDE_TRUSTED_FOLDERS,
        CLAUDE_UNTRUST_FOLDER,
        ACCOUNT_HOOK_EFFECTS,
        CHANGE_ACCOUNT_HOOK,
        ACCOUNT_CONFIG_DRAFT,
        REVIEW_ACCOUNT_CONFIG_DRAFT,
        DISCARD_ACCOUNT_CONFIG_DRAFT,
        DELETE_ACCOUNT_CHECKED,
        ACCOUNT_LIMITS,
        CODEX_LIMITS,
        SETTINGS_SYNC_STATE,
        SET_SETTINGS_PARENT,
        SET_SETTINGS_SYNC_ON_START,
        SYNC_SETTINGS_NOW,
        AGENT_BLOCKED_ACCOUNTS,
        SET_AGENT_ACCOUNT,
    ];
    pub const SENT: &[&str] = &[SET_WINDOW_PREFS, SET_LIBRARY_DRAFT, SET_ACCOUNT_CONFIG_DRAFT];
}

/// The panels' events the inbox takes, beside `event::ALL`.
pub mod event {
    /// A CLI's update pass moved: its `CliStatus` (cli.rs).
    pub const CLI_STATUS: &str = "cli://status";
    /// A CLI's versions moved outside its pass: the canary's rollback, a
    /// version through its canary, Roll back (cli.rs, cli/canary.rs).
    pub const CLI_CANARY: &str = "cli://canary";
    /// An account's provider refusal or recovery was recorded in settings.
    pub const ACCOUNT_HEALTH: &str = "accounts://health";

    pub const ALL: &[&str] = &[CLI_STATUS, CLI_CANARY, ACCOUNT_HEALTH];
}

/// Even a new stamp on the same live reader invalidates pending account decisions.
pub(crate) fn reconcile_accounts(models: &Models, cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    if let Some(Open::Accounts(a)) = layer.read(cx).open.clone()
        && let Some(place) = a.read(cx).place_of(models, cx)
    {
        place.update(cx, |place, cx| place.reconcile(cx));
    }
}

/// One of the panels' events, to the open panel it is about.
pub(crate) fn on_event(models: &Models, name: &str, payload: &Value, cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    if name == event::ACCOUNT_HEALTH {
        if let Some(Open::Accounts(a)) = layer.read(cx).open.clone()
            && let Some(place) = a.read(cx).place_of(models, cx)
        {
            place.update(cx, |place, cx| place.reload_accounts(cx));
        }
        return;
    }
    let s = match layer.read(cx).open.clone() {
        Some(Open::Settings(s)) => s,
        Some(Open::Environments(v)) => return v.update(cx, |v, cx| v.versions_moved(models, cx)),
        _ => return,
    };
    match name {
        event::CLI_STATUS => s.update(cx, |s, cx| s.cli_status(models, payload.clone(), cx)),
        // No pass tells of these: Settings → Updates reads the CLI again, its
        // current version and the versions kept.
        event::CLI_CANARY => match serde_json::from_value::<Provider>(payload["provider"].clone()) {
            Ok(p) => s.update(cx, |s, cx| s.refresh_cli(models, p, cx)),
            Err(e) => log::warn!("{name}: {e}"),
        },
        _ => {}
    }
}

/// What the native window keeps of its own beside its theme (native/panels.rs
/// `WindowPrefs`): what the page keeps in its local storage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Prefs {
    /// Desktop notifications play the system's sound.
    pub sound: bool,
    pub editor: String,
    pub new_chat: NewChatStart,
    /// Where NVIDIA's driver takes no profile of Luna's for its exe, as
    /// another profile holds its name, the window asks whether to turn
    /// G-SYNC off there (`desktop::event::GSYNC_OFFER`): its Don't ask again
    /// turns this off. Settings can still turn G-SYNC off.
    pub gsync_ask: bool,
}

/// How the new-chat dialog's boxes start in a folder with no start of its own.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewChatStart {
    pub worktree: bool,
    pub tools: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { sound: true, editor: String::new(), new_chat: NewChatStart::default(), gsync_ask: true }
    }
}

impl Default for NewChatStart {
    fn default() -> Self {
        NewChatStart { worktree: true, tools: false }
    }
}

/// The CLIs, by the names the host knows them by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    Claude,
    Codex,
}

impl Provider {
    pub const ALL: [Provider; 2] = [Provider::Claude, Provider::Codex];

    pub fn key(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex",
        }
    }
}

impl From<Provider> for crate::term::paste::Provider {
    fn from(p: Provider) -> Self {
        match p {
            Provider::Claude => Self::Claude,
            Provider::Codex => Self::Codex,
        }
    }
}

/// Whether `why` is one of Luna's refusals, a thing asked for that was not done
/// and that the person read where they asked: something holds it, it is not as
/// they confirmed it, or Luna will not give it. Errors cross as words, so a
/// refusal is the whole message its producer sends (each producer's tests hold
/// that it is known here): a failure that only quotes one is still a failure.
/// Anything else is for someone to look into.
pub fn refusal(why: &str) -> bool {
    // The core's: `environments/update.rs` (`BUSY`, `UNNAMED`, `MOMENTARY`, which
    // a test of its `environments/control.rs` holds these to), `environments/host_read.rs`
    // (the folders it will not give a guest), `pty/control.rs` (`UNCONFIRMED`).
    const REFUSALS: [&str; 10] = [
        "This environment is in use. An open chat counts, even an idle one: end it with /exit. Let sign-ins, helpers, and removals \
         finish. If Luna cannot open its chats, stop its container in Docker Desktop instead.",
        "This environment is in use. Try again in a moment. If it still is, a program left running in it, such as an ssh-agent, may hold \
         it: end that program, or stop the environment's container in Docker Desktop, which ends everything in it. Its ~/.luna/luna.log \
         says why if its core is newer than 0.32.0.",
        "This environment is in use. Try again in a moment.",
        "This environment is in use. Luna is still writing the Library there. Try again in a moment.",
        "Luna protects the Windows user profile because it can contain personal files and credentials.",
        "Luna protects its data folder because it holds private settings and session data.",
        "Luna protects CLI account folders because they can contain sign-in credentials.",
        "Luna protects the test build's account folders because they can contain sign-in credentials.",
        "Luna refuses a whole Windows drive because it can contain private files and credentials.",
        "a session runs that the update's confirmation did not count among those it stops, so none is stopped: look again before installing",
    ];
    // `OUTSIDE_WORK` of `environments/update.rs`, which names the process.
    why.starts_with("A process outside Luna's sessions is still running: ")
        || why == crate::environments::ENVIRONMENT_CHANGED
        || why == crate::status::vitals::SESSIONS_CHANGED
        || REFUSALS.contains(&why)
}

/// A command that failed: a refusal is information, the rest a warning.
pub(crate) fn log_failure(cmd: &str, why: &str) {
    if refusal(why) {
        log::info!("{cmd}: {why}");
    } else {
        log::warn!("{cmd}: {why}");
    }
}

/// A command's answer, read as `T`, off the window's thread.
pub(crate) fn ask<T: DeserializeOwned + 'static>(host: &impl crate::host::CommandSource, cmd: &str, args: Value) -> crate::host::Answer<T> {
    let answer = host.command(cmd, args);
    let cmd = cmd.to_owned();
    Box::pin(async move {
        let value = answer.await.inspect_err(|e| log_failure(&cmd, e))?;
        serde_json::from_value(value).map_err(|e| {
            log::warn!("{cmd}: {e}");
            format!("{cmd} answered what the window cannot read: {e}")
        })
    })
}

/// Now, in milliseconds since the epoch.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

// A time Luna shows comes from a core as a number or a text: each step from it
// to the screen answers None for what is no instant, and what draws then
// leaves the time out.

/// A number of milliseconds since the epoch; None for NaN and the infinities.
/// One beyond an i64 stops at its end, which is no instant either.
pub(crate) fn millis(ms: f64) -> Option<i64> {
    ms.is_finite().then_some(ms as i64)
}

/// The instant `ms` after the epoch; None where there is no such instant.
pub(crate) fn instant(ms: i64) -> Option<jiff::Timestamp> {
    jiff::Timestamp::from_millisecond(ms).ok()
}

/// An RFC 3339 instant; None for any other text.
pub(crate) fn text_instant(at: &str) -> Option<jiff::Timestamp> {
    at.parse().ok()
}

/// The zone `at` is shown in. Windows is asked for it: it goes by the person's
/// settings (daylight saving turned off among them) and takes no `TZ`.
#[cfg(windows)]
pub(crate) fn zone_at(at: jiff::Timestamp) -> Option<jiff::tz::TimeZone> {
    offset_in(None, at).map(jiff::tz::TimeZone::fixed)
}

#[cfg(not(windows))]
pub(crate) fn zone_at(_: jiff::Timestamp) -> Option<jiff::tz::TimeZone> {
    Some(jiff::tz::TimeZone::system())
}

/// What Windows' rules for `zone` (None: the PC's own) add to UTC at `at`.
#[cfg(windows)]
fn offset_in(zone: Option<&windows::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION>, at: jiff::Timestamp) -> Option<jiff::tz::Offset> {
    use windows::Win32::{Foundation::SYSTEMTIME, System::Time::SystemTimeToTzSpecificLocalTimeEx};
    let utc = jiff::tz::TimeZone::UTC.to_datetime(at).with().subsec_nanosecond(0).build().ok()?;
    let asked = SYSTEMTIME {
        wYear: u16::try_from(utc.year()).ok()?,
        wMonth: utc.month() as u16,
        wDay: utc.day() as u16,
        wHour: utc.hour() as u16,
        wMinute: utc.minute() as u16,
        wSecond: utc.second() as u16,
        ..Default::default()
    };
    let mut got = SYSTEMTIME::default();
    // SAFETY: each pointer is to a value that outlives the call.
    unsafe { SystemTimeToTzSpecificLocalTimeEx(zone.map(std::ptr::from_ref), &asked, &mut got) }.ok()?;
    let (month, day) = (got.wMonth as i8, got.wDay as i8);
    let local = jiff::civil::DateTime::new(got.wYear as i16, month, day, got.wHour as i8, got.wMinute as i8, got.wSecond as i8, 0);
    jiff::tz::Offset::from_seconds(i32::try_from(utc.duration_until(local.ok()?).as_secs()).ok()?).ok()
}

/// `at` on the clock of `zone`, laid out as `format` says.
pub(crate) fn on_clock(at: jiff::Timestamp, zone: &jiff::tz::TimeZone, format: &str) -> Option<String> {
    jiff::fmt::strtime::format(format, &at.to_zoned_datetime(zone.clone())).ok()
}

/// A moment as the clock on the wall says it, laid out as `today` says where
/// its day is today's and as `other` on another. `zone` gives each instant its
/// own: summer time may lie between the two.
pub(crate) fn wall(
    at: jiff::Timestamp,
    zone: impl Fn(jiff::Timestamp) -> Option<jiff::tz::TimeZone>,
    [today, other]: [&str; 2],
) -> Option<String> {
    let there = zone(at)?;
    let now = jiff::Timestamp::now();
    let same = at.to_zoned_datetime(there.clone()).date() == now.to_zoned_datetime(zone(now)?).date();
    on_clock(at, &there, if same { today } else { other })
}

/// The time alone today, the day with it on another. Said once, as the panel
/// draws, it stays true while the panel is up: nothing counts down.
const SHORT: [&str; 2] = ["%H:%M", "%a %-d %b %H:%M"];

/// `ms` since the epoch, on the wall clock.
pub(crate) fn local_time(ms: i64) -> Option<String> {
    wall(instant(ms)?, zone_at, SHORT)
}

/// An RFC 3339 instant (a limit's reset), on the wall clock.
pub(crate) fn local_reset(at: &str) -> Option<String> {
    wall(text_instant(at)?, zone_at, SHORT)
}

#[cfg(test)]
mod clock_tests {
    use super::*;
    use jiff::tz::{TimeZone, offset};

    fn zones() -> [TimeZone; 2] {
        [TimeZone::fixed(offset(14)), TimeZone::fixed(offset(-12))]
    }

    #[test]
    fn a_number_that_is_no_instant_is_no_time() {
        let (first, last) = (jiff::Timestamp::MIN.as_millisecond(), jiff::Timestamp::MAX.as_millisecond());
        for zone in zones() {
            let say = |ms: Option<i64>| ms.and_then(instant).and_then(|at| wall(at, |_| Some(zone.clone()), SHORT));
            for ms in [f64::MAX, f64::MIN, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 1e18, -1e18] {
                assert_eq!(say(millis(ms)), None, "{ms} in {zone:?}");
            }
            for ms in [i64::MAX, i64::MIN, last + 1, first - 1] {
                assert_eq!(say(Some(ms)), None, "{ms} in {zone:?}");
            }
            // The first and last instants there are have a time in any zone.
            for ms in [first, last, 0, -1] {
                assert!(say(Some(ms)).is_some(), "{ms} in {zone:?}");
            }
        }
    }

    #[test]
    fn a_time_is_said_on_the_clock_of_its_zone() {
        let at = instant(0).unwrap();
        let [east, west] = zones();
        assert_eq!(on_clock(at, &east, "%a %-d %b %H:%M").as_deref(), Some("Thu 1 Jan 14:00"));
        assert_eq!(on_clock(at, &west, "%a %-d %b %H:%M").as_deref(), Some("Wed 31 Dec 12:00"));
    }

    #[test]
    fn a_text_that_is_no_instant_is_no_time() {
        for at in ["", "tomorrow", "9999-12-31T23:59:59Z", "+999999-01-01T00:00:00Z", "-999999-01-01T00:00:00Z"] {
            assert_eq!(local_reset(at), None, "{at}");
        }
    }

    /// The offset is Windows' own for the zone asked about, the sign and a
    /// change of day and year with it.
    #[cfg(windows)]
    #[test]
    fn windows_says_what_a_zone_adds() {
        use windows::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION;
        let minutes = |key: &str, at: &str| {
            // Windows finds a zone's rules in its registry by this name alone.
            let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
            zone.TimeZoneKeyName.iter_mut().zip(key.encode_utf16()).for_each(|(to, unit)| *to = unit);
            offset_in(Some(&zone), at.parse().unwrap()).map(|o| o.seconds() / 60)
        };
        for at in ["2026-12-31T23:30:00Z", "2026-01-01T00:30:00Z"] {
            let (east, west) = (minutes("Line Islands Standard Time", at), minutes("Dateline Standard Time", at));
            assert_eq!((east, west), (Some(14 * 60), Some(-12 * 60)), "{at}");
        }
        // Summer time where the rules have it, none where they have not.
        let (january, july) = ("2026-01-15T12:00:00Z", "2026-07-15T12:00:00Z");
        let both = |key: &str| (minutes(key, january), minutes(key, july));
        assert_eq!(both("W. Europe Standard Time"), (Some(60), Some(120)));
        assert_eq!(both("India Standard Time"), (Some(330), Some(330)));
        // The PC's own rules answer, and an instant Windows has no date for is no time.
        assert!(zone_at(jiff::Timestamp::now()).is_some());
        assert_eq!(local_time(jiff::Timestamp::MIN.as_millisecond()), None);
    }
}

/// Which panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Library,
    Settings,
    Accounts,
    Environments,
    Properties,
}

impl Panel {
    pub fn name(self) -> &'static str {
        match self {
            Panel::Library => "library",
            Panel::Settings => "settings",
            Panel::Accounts => "accounts",
            Panel::Environments => "environments",
            Panel::Properties => "properties",
        }
    }

    pub fn from_name(name: &str) -> Option<Panel> {
        [Panel::Library, Panel::Settings, Panel::Accounts, Panel::Environments, Panel::Properties].into_iter().find(|p| p.name() == name)
    }
}

/// The panel up, its view.
#[derive(Clone)]
pub(crate) enum Open {
    Library(Entity<LibraryPanel>),
    Settings(Entity<SettingsPanel>),
    Accounts(Entity<AccountsPanel>),
    Environments(Entity<EnvironmentsPanel>),
    Properties(Entity<properties::PropertiesPanel>),
}

impl Open {
    fn view(&self) -> AnyView {
        match self {
            Open::Library(v) => v.clone().into(),
            Open::Settings(v) => v.clone().into(),
            Open::Accounts(v) => v.clone().into(),
            Open::Environments(v) => v.clone().into(),
            Open::Properties(v) => v.clone().into(),
        }
    }

    pub(crate) fn panel(&self) -> Panel {
        match self {
            Open::Library(_) => Panel::Library,
            Open::Settings(_) => Panel::Settings,
            Open::Accounts(_) => Panel::Accounts,
            Open::Environments(_) => Panel::Environments,
            Open::Properties(_) => Panel::Properties,
        }
    }
}

actions!(luna_panel, [Close, Save]);

/// The key context every panel's frame sets.
pub(crate) const CONTEXT: &str = "LunaPanel";

/// Esc closes the panel up (a panel with a question open, or an editor with
/// unsaved text, takes it first); Ctrl+S (Cmd+S on macOS) saves the text
/// in the library or account settings editor.
pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", Close, Some(CONTEXT)),
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-s" } else { "ctrl-s" }, Save, Some(CONTEXT)),
    ]);
}

/// The layer the panels sit on, over the whole window (root.rs): nothing at
/// all while none is up.
pub struct PanelLayer {
    models: Models,
    pub(crate) open: Option<Open>,
    library_request: Option<String>,
    focus: FocusHandle,
}

/// The window's layer, for whoever opens a panel from outside its views.
struct Layer(gpui::WeakEntity<PanelLayer>);

impl gpui::Global for Layer {}

impl PanelLayer {
    pub(crate) fn focus_target(&mut self, models: Models) {
        self.models = models;
    }
    pub fn new(models: Models, cx: &mut Context<Self>) -> PanelLayer {
        cx.observe(&models.shell, |_, _, cx| cx.notify()).detach();
        let layer = Layer(cx.weak_entity());
        cx.set_global(layer);
        PanelLayer { models, library_request: None, open: None, focus: cx.focus_handle() }
    }

    pub fn shown(&self) -> Option<Panel> {
        self.open.as_ref().map(Open::panel)
    }

    /// Brings `panel` up in place of whichever was; the same one stays as it
    /// is.
    pub fn open(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown() == Some(panel) {
            return;
        }
        let models = if panel == Panel::Accounts {
            let Some(models) = crate::focused_models(cx) else { return };
            models
        } else if matches!(panel, Panel::Settings | Panel::Library | Panel::Environments) {
            let Some(native) = crate::target_models(&crate::identity::Target::ThisPc, cx) else { return };
            if panel == Panel::Environments && !native.host.offers_environments() {
                return;
            }
            native
        } else {
            self.models.clone()
        };
        let layer = cx.weak_entity();
        self.open = Some(match panel {
            Panel::Library => Open::Library(cx.new(|cx| LibraryPanel::new(models, layer, window, cx))),
            Panel::Settings => Open::Settings(cx.new(|cx| SettingsPanel::new(models, layer, window, cx))),
            Panel::Accounts => Open::Accounts(cx.new(|cx| AccountsPanel::new(models, layer, window, cx))),
            Panel::Environments => Open::Environments(cx.new(|cx| EnvironmentsPanel::new(models, layer, window, cx))),
            Panel::Properties => {
                if let Some(id) = models
                    .workspace
                    .read(cx)
                    .boards(cx)
                    .home_chat()
                    .filter(|p| p.target() == models.host.binding().target)
                    .map(|p| p.id().to_owned())
                {
                    self.open_properties(&id, window, cx);
                }
                return;
            }
        });
        let focus = match &self.open {
            Some(Open::Settings(v)) => v.read(cx).focus.clone(),
            Some(Open::Environments(v)) => v.read(cx).focus.clone(),
            _ => self.focus.clone(),
        };
        focus.focus(window, cx);
        cx.notify();
    }

    /// Where the keyboard goes while a panel is up: `before`, what had it, while
    /// that is still on the panel, else the panel's frame.
    fn keyboard(&self, before: Option<&FocusHandle>, window: &Window) -> Option<FocusHandle> {
        self.open.as_ref()?;
        Some(before.filter(|f| self.focus.contains(f, window)).unwrap_or(&self.focus).clone())
    }

    fn open_properties(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.properties_for(self.models.clone(), id, window, cx);
    }

    fn properties_for(&mut self, models: Models, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let layer = cx.weak_entity();
        self.open = Some(Open::Properties(cx.new(|cx| properties::PropertiesPanel::new(id, models, layer, cx))));
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The keyboard to the panel's frame, as opening it gives it.
    pub(crate) fn take_keyboard(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// Takes the panel down, at once: what asks first has asked already. The
    /// keyboard it had goes back as the window finds it lost (root.rs
    /// `keyboard_lost`).
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            cx.notify();
            crate::dialogs::panel_gone(cx);
        }
    }

    /// Esc, or a click on the scrim: the panel says whether it may go
    /// (a question open, text not saved).
    pub(crate) fn ask_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The sign-in terminal has the keyboard: Esc is its CLI's.
        if let Some(Open::Accounts(v)) = &self.open
            && v.read(cx).login_has_keyboard(window, cx)
        {
            cx.propagate();
            return;
        }
        if self.may_go(window, cx) {
            self.close(cx);
        }
    }

    /// Whether what is up may go: it asks first where something would be
    /// lost with it.
    fn may_go(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match &self.open {
            Some(Open::Library(v)) => v.update(cx, |v, cx| v.may_close(window, cx)),
            Some(Open::Settings(v)) => v.update(cx, |v, cx| v.may_close(cx)),
            Some(Open::Accounts(v)) => v.update(cx, |v, cx| v.may_close(window, cx)),
            Some(Open::Environments(v)) => v.update(cx, |v, cx| v.may_close(cx)),
            Some(Open::Properties(_)) | None => true,
        }
    }
}

/// Opens `panel` in the window whose layer this is: for the title bar, the
/// driver and the shots.
pub fn open(panel: Panel, window: &mut Window, cx: &mut App) {
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        layer.update(cx, |l, cx| l.open(panel, window, cx));
    }
}

/// Where the keyboard goes with a panel up and no dialog over it
/// (`PanelLayer::keyboard`); None while no panel is.
pub(crate) fn keyboard(before: Option<&FocusHandle>, window: &Window, cx: &App) -> Option<FocusHandle> {
    cx.try_global::<Layer>()?.0.upgrade()?.read(cx).keyboard(before, window)
}

/// Whether Environments is up: what it shows of work that went well needs no
/// notice.
pub(crate) fn environments_open(cx: &App) -> bool {
    up(Panel::Environments, cx)
}

pub(crate) fn up(panel: Panel, cx: &App) -> bool {
    shown(cx) == Some(panel)
}

pub(crate) fn any_up(cx: &App) -> bool {
    shown(cx).is_some()
}

fn shown(cx: &App) -> Option<Panel> {
    cx.try_global::<Layer>()?.0.upgrade()?.read(cx).shown()
}

/// Environments, on the page of the one of that name where there is one. A
/// panel in the way goes only as Esc would take it.
pub(crate) fn open_environment(name: Option<String>, window: &mut Window, cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    layer.update(cx, |l, cx| {
        if l.shown() != Some(Panel::Environments) && !l.may_go(window, cx) {
            return;
        }
        l.open(Panel::Environments, window, cx);
        if let (Some(Open::Environments(v)), Some(name)) = (&l.open, name) {
            v.update(cx, |v, cx| v.show(&name, cx));
        }
    });
}

/// Settings, on one of its pages, as `open_environment` brings its panel.
pub(crate) fn open_settings(page: crate::settings::Page, window: &mut Window, cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    layer.update(cx, |l, cx| {
        if l.shown() != Some(Panel::Settings) && !l.may_go(window, cx) {
            return;
        }
        l.open(Panel::Settings, window, cx);
        if let Some(Open::Settings(v)) = &l.open {
            v.update(cx, |v, cx| v.show(page, cx));
        }
    });
}

pub(crate) fn properties_from_pane(models: Models, id: &str, window: &mut Window, cx: &mut App) {
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        layer.update(cx, |l, cx| l.properties_for(models, id, window, cx));
    }
}

#[cfg(all(test, debug_assertions))]
pub(crate) fn open_properties(id: &str, window: &mut Window, cx: &mut App) {
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        layer.update(cx, |l, cx| l.open_properties(id, window, cx));
    }
}

pub(super) fn select_library_entry(sel: crate::library::Sel, window: &mut Window, cx: &mut App) {
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        layer.update(cx, |layer, cx| {
            layer.open(Panel::Library, window, cx);
            if let Some(Open::Library(view)) = &layer.open {
                view.update(cx, |view, cx| view.select(sel, window, cx));
            }
        });
    }
}

/// Library, open on Review: the status bar's Review button and a click on
/// Review's desktop notice. A panel in the way goes only as Esc would take
/// it (a sign-in running, text not saved, asks first).
pub(crate) fn open_review(window: &mut Window, cx: &mut App) {
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        layer.update(cx, |l, cx| {
            if l.shown() != Some(Panel::Library) && !l.may_go(window, cx) {
                return;
            }
            l.open(Panel::Library, window, cx);
            if let Some(Open::Library(v)) = &l.open {
                v.update(cx, |v, cx| v.show_incoming(cx));
            }
        });
    }
}

/// `panel` from another screen: Accounts on the place `models` is, or one
/// that is This PC's. A panel in the way goes only as Esc would take it.
pub(crate) fn open_for(panel: Panel, models: Models, window: &mut Window, cx: &mut App) {
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        layer.update(cx, |l, cx| {
            if l.shown() != Some(panel) && !l.may_go(window, cx) {
                return;
            }
            l.open(panel, window, cx);
            if let Some(Open::Accounts(v)) = &l.open {
                v.update(cx, |v, cx| v.go(models.host.binding().target, cx));
            }
        });
    }
}

/// Accounts, on the page of one account. What was up has asked already.
pub(crate) fn open_account(target: crate::identity::Target, account: &crate::library::AccountRef, window: &mut Window, cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    layer.update(cx, |l, cx| {
        l.open(Panel::Accounts, window, cx);
        if let Some(Open::Accounts(v)) = &l.open {
            v.update(cx, |v, cx| v.show_account(target, account, cx));
        }
    });
}

/// Accounts, with the form of a new account for the place `models` is.
pub(crate) fn add_account(models: Models, window: &mut Window, cx: &mut App) {
    let target = models.host.binding().target;
    open_for(Panel::Accounts, models, window, cx);
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade())
        && let Some(Open::Accounts(v)) = layer.read(cx).open.clone()
    {
        v.update(cx, |v, cx| v.ask_add(None, Some(target), window, cx));
    }
}

/// Library, on the hooks of `account`, `add` with the form of a new one:
/// Accounts' Hooks. Accounts goes only as
/// Esc would take it. Called from its own handler, so once that is over.
pub(crate) fn open_account_hooks(
    target: crate::identity::Target,
    account: crate::library::AccountRef,
    add: bool,
    window: &mut Window,
    cx: &mut App,
) {
    window.defer(cx, move |window, cx| {
        let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
        layer.update(cx, |l, cx| {
            if let Some(Open::Accounts(v)) = &l.open
                && !v.update(cx, |v, cx| v.may_close(window, cx))
            {
                return;
            }
            l.open(Panel::Library, window, cx);
            if let Some(Open::Library(v)) = &l.open {
                v.update(cx, |v, cx| v.show_hooks_of(target, account, add, window, cx));
            }
        });
    });
}

/// Whether Library is up on Review.
pub(crate) fn review_open(cx: &App) -> bool {
    cx.try_global::<Layer>()
        .and_then(|l| l.0.upgrade())
        .is_some_and(|layer| matches!(&layer.read(cx).open, Some(Open::Library(v)) if v.read(cx).review_is_open()))
}

/// A chat changed Luna's settings: the open panel shows them as they now are.
pub(crate) fn settings_changed(cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    match layer.read(cx).open.clone() {
        Some(Open::Settings(v)) => v.update(cx, |v, cx| v.settings_changed(cx)),
        Some(Open::Accounts(v)) => v.update(cx, |v, cx| v.settings_changed(cx)),
        Some(Open::Library(v)) => v.update(cx, |v, cx| v.settings_changed(cx)),
        _ => {}
    }
}

pub(crate) fn incoming(request: Option<&str>, pending: Option<usize>, cx: &mut App) {
    if let Some(pending) = pending {
        crate::library::signal::set(pending, cx);
    }
    if let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) {
        layer.update(cx, |l, cx| {
            l.library_request = request.map(str::to_owned);
            if let Some(Open::Library(v)) = &l.open {
                v.update(cx, |panel, cx| panel.refresh_incoming(cx));
            }
            cx.notify();
        });
    }
}

impl Render for PanelLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.open else {
            let Some(request) = &self.library_request else { return div().id("panels") };
            let p = self.models.shell.read(cx).palette();
            let this = cx.weak_entity();
            let review = std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |l, cx| {
                    if l.open.is_some() {
                        return;
                    }
                    l.open(Panel::Library, window, cx);
                    if let Some(Open::Library(v)) = &l.open {
                        v.update(cx, |v, cx| v.show_incoming(cx));
                    }
                });
            });
            return div().id("panels").absolute().top(crate::title_bar::height()).left_0().right_0().occlude().child(
                crate::kit::card(&p)
                    .flex()
                    .items_center()
                    .p(u(6.))
                    .gap(u(8.))
                    .child(div().min_w_0().flex_1().truncate().child(format!("Library review requested • {request}")))
                    .child(crate::kit::button("open-library-review", &p, "Review", true, review)),
            );
        };
        // A click beside the panel gives the focus to this frame.
        if self.focus.is_focused(window)
            && let Open::Library(v) = open
            && let Some(home) = v.read(cx).approval_focus(cx)
        {
            let frame = self.focus.clone();
            window.defer(cx, move |window, cx| {
                if frame.is_focused(window) {
                    home.focus(window, cx);
                }
            });
        }
        let p = self.models.shell.read(cx).palette();
        div()
            .id("panels")
            .selector(|| "panels".into())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .when(matches!(open, Open::Library(_) | Open::Environments(_) | Open::Settings(_)), |d| {
                d.tab_group().on_key_down(|e: &gpui::KeyDownEvent, window, cx| {
                    let key = &e.keystroke;
                    let m = &key.modifiers;
                    if key.key == "tab" && !(m.control || m.alt || m.platform || m.function) {
                        if m.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                        cx.stop_propagation();
                    }
                })
            })
            .on_action(cx.listener(|this, _: &Close, window, cx| this.ask_close(window, cx)))
            .absolute()
            .top(crate::title_bar::height())
            .left_0()
            .right_0()
            .bottom_0()
            .flex()
            .items_center()
            .justify_center()
            .p(u(16.))
            // A dither would be the period's; a flat tint is what GPUI draws
            // without a texture, and it stays still.
            .bg(crate::kit::scrim(&p))
            // Nothing under it takes a click or a hover while a panel is up.
            .occlude()
            .child(open.view())
    }
}

/// What is up, for the driver's `panels` line: the panel, and over the
/// accounts' the sign-in window and where its session stands.
#[cfg(luna_test)]
pub(crate) fn describe(cx: &App) -> String {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return "no panels".into() };
    match &layer.read(cx).open {
        None => "no panel up".into(),
        Some(Open::Library(v)) => format!("library up, incoming {}", v.read(cx).incoming_item()),
        Some(Open::Accounts(v)) => format!(
            "accounts up, sign-in {}, {}",
            v.read(cx).login_state(cx).unwrap_or_else(|| "none".into()),
            v.read(cx).account_state(cx)
        ),
        Some(open) => format!("{} up", open.panel().name()),
    }
}

/// The driver's lines for the panels (drive.rs, and the shots' scenes):
/// `panel library|settings|accounts|environments|none`, `environment <verb>
/// <name>` (environments/view.rs), `trust-folder <environment>` (Settings), `select instructions|skill|
/// system <name>` (the editor focused on it), `new instructions|skill
/// <name>`, `rename skill|instructions <from> <to>`, `save`, `reload`,
/// `overwrite`, `restore` (the draft on offer), `source <folder>|default`
/// (the library's folder), `sync`, `menu <id>` (the library's or the
/// accounts' drop-down open), `library-problems`, `library-group
/// all|instructions|skills|hooks|luna|folders`, `library-rule <environment>|pc
/// [folder]` (a folder's own choice for the skill picked), `library-check
/// [chat|lead|helper] [<cli>/<account>] [at=<environment>|pc] [in=<folder>]`
/// (Check a session), `library-hook <action> [text]` (view/hooks.rs),
/// `shared-hook <action> [text]` (view/shared.rs),
/// `library-says` (what the page of the hook that is up says of it, and on
/// each account, into Luna's log),
/// `library-page-end`, `library-confirm-layout`, `library-edit <n>` (Review's nth), `compare <system text>`,
/// `page <key>`, `settings-ask restart|accounts-root|claude|codex [environment]` (a
/// question of Settings put up), `setting sound on|off`, `setting copy-on-select
/// off|on|account`, `cli-check claude|codex`,
/// `update-check`, `update-confirm`, `yes` (the library's question up), and
/// those of Accounts (accounts/view.rs), each doing what its click does. True when the line was one
/// of these and its panel is up. No line answers Settings' questions: Luna's update
/// takes a person's yes.
#[cfg(any(test, luna_test, feature = "shots"))]
pub(crate) fn drive(verb: &str, rest: &str, window: &mut Window, cx: &mut App) -> bool {
    use crate::library::Sel;
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return false };
    if verb == "panel" {
        match Panel::from_name(rest) {
            Some(panel) => layer.update(cx, |l, cx| l.open(panel, window, cx)),
            None => layer.update(cx, |l, cx| l.close(cx)),
        }
        return true;
    }
    if verb == "properties" && !rest.is_empty() {
        layer.update(cx, |l, cx| l.open_properties(rest, window, cx));
        return true;
    }
    let open = layer.read(cx).open.clone();
    match (verb, &open) {
        ("environment", Some(Open::Environments(v))) => v.update(cx, |v, cx| v.drive(rest, window, cx)),
        ("trust-folder", Some(Open::Settings(v))) => v.update(cx, |v, cx| v.drive_trust_folder(rest, window, cx)),
        ("property-section", Some(Open::Properties(v))) => v.update(cx, |v, cx| v.jump(rest, cx)),
        ("property-expand-command", Some(Open::Properties(v))) => {
            v.update(cx, |v, cx| v.expand_command(cx));
            true
        }
        ("select", Some(Open::Library(v))) => {
            let (kind, name) = rest.split_once(' ').unwrap_or((rest, ""));
            let sel = match kind {
                "instructions" => Sel::Instructions(name.to_owned()),
                "skill" => Sel::Skill(name.to_owned()),
                "system" => Sel::System(name.to_owned()),

                _ => return false,
            };
            v.clone().update(cx, |v, cx| {
                v.select(sel, window, cx);
                if let Some(e) = v.editor.clone() {
                    let state = e.read(cx).state.clone();
                    state.update(cx, |s, cx| s.focus(window, cx));
                }
            });
            true
        }
        ("new", Some(Open::Library(v))) => {
            let (kind, name) = rest.split_once(' ').unwrap_or((rest, ""));
            let skill = match kind {
                "skill" => true,
                "instructions" => false,
                _ => return false,
            };
            v.clone().update(cx, |v, cx| {
                let field = if skill { v.new_skill.clone() } else { v.new_instructions.clone() };
                field.update(cx, |f, cx| f.set_value(name.to_owned(), window, cx));
                v.create(skill, window, cx);
            });
            true
        }
        ("save", Some(Open::Library(v))) => {
            if let Some(e) = v.read(cx).editor.clone() {
                e.update(cx, |e, cx| e.save(cx));
            }
            true
        }
        ("rename", Some(Open::Library(v))) => {
            let mut words = rest.split_whitespace();
            let (Some(kind), Some(from), Some(to)) = (words.next(), words.next(), words.next()) else { return false };
            let entry = match kind {
                "skill" => crate::library::Entry::Skill(from.to_owned()),
                "instructions" => crate::library::Entry::Instructions(from.to_owned()),
                _ => return false,
            };
            v.clone().update(cx, |v, cx| v.rename_to(entry, to, window, cx));
            true
        }
        ("reload" | "overwrite", Some(Open::Library(v))) => {
            v.clone().update(cx, |v, cx| v.settle_conflict(verb == "overwrite", window, cx));
            true
        }
        ("restore", Some(Open::Library(v))) => {
            v.clone().update(cx, |v, cx| v.restore_offer(window, cx));
            true
        }
        ("source", Some(Open::Library(v))) => {
            let path = if rest == "default" { String::new() } else { rest.to_owned() };
            v.clone().update(cx, |v, cx| v.guard(crate::library::Next::Source(path), window, cx));
            true
        }
        ("sync", Some(Open::Library(v))) => {
            let library = v.read(cx).library.clone();
            library.update(cx, |l, cx| l.sync_now(cx));
            true
        }
        ("library-incoming", Some(Open::Library(v))) => {
            v.update(cx, |v, cx| v.show_incoming(cx));
            true
        }
        ("library-group", Some(Open::Library(v))) => v.update(cx, |v, cx| v.drive_group(rest, window, cx)),
        ("library-rule", Some(Open::Library(v))) => {
            let (name, path) = rest.split_once(' ').map_or((rest, None), |(name, path)| (name, Some(path)));
            v.update(cx, |v, cx| v.drive_rule(name, path, window, cx))
        }
        ("library-check", Some(Open::Library(v))) => v.update(cx, |v, cx| v.drive_check(rest, cx)),
        ("library-hook", Some(Open::Library(v))) => {
            let (action, text) = rest.split_once(' ').unwrap_or((rest, ""));
            v.update(cx, |v, cx| v.drive_hook(action, text, window, cx))
        }
        ("shared-hook", Some(Open::Library(v))) => {
            let (action, text) = rest.split_once(' ').unwrap_or((rest, ""));
            v.update(cx, |v, cx| v.drive_shared(action, text, window, cx))
        }
        ("library-says", Some(Open::Library(v))) => {
            let said = v.read(cx).hook_told(cx);
            log::warn!("drive: library-says {said:?}");
            !said.is_empty()
        }
        ("library-confirm-layout", Some(Open::Library(v))) => v.update(cx, |v, cx| v.drive_layout_question(cx)),
        ("library-page-end", Some(Open::Library(v))) => v.update(cx, |v, cx| v.drive_page_end(cx)),
        ("library-edit", Some(Open::Library(v))) => match rest.parse::<usize>() {
            Ok(i) => v.update(cx, |v, cx| v.drive_edit(i, cx)),
            Err(_) => false,
        },
        ("library-accept", Some(Open::Library(v))) => v.update(cx, |v, cx| v.drive_accept(rest, cx)),
        ("library-accept-all", Some(Open::Library(v))) => v.update(cx, |v, cx| v.drive_accept_all(rest == "open", cx)),
        ("library-saved", Some(Open::Library(v))) => v.update(cx, |v, cx| v.drive_saved(cx)),
        ("library-problems", Some(Open::Library(v))) => {
            v.clone().update(cx, |v, cx| v.show_layout_problems(cx));
            true
        }
        ("library-create", Some(Open::Library(v))) => {
            let (kind, name) = rest.split_once(' ').unwrap_or((rest, ""));
            v.clone().update(cx, |v, cx| v.demo_creation(kind == "skill", name, window, cx));
            matches!(kind, "skill" | "instructions")
        }
        ("library-split", Some(Open::Library(v))) => {
            v.clone().update(cx, |v, cx| v.demo_split(cx));
            true
        }

        ("yes", Some(Open::Library(v))) => {
            v.clone().update(cx, |v, cx| v.answer_yes(window, cx));
            true
        }
        ("page", Some(Open::Settings(v))) => match crate::settings::Page::ALL.into_iter().find(|p| p.key() == rest) {
            Some(page) => {
                v.clone().update(cx, |v, cx| v.show(page, cx));
                true
            }
            None => false,
        },
        ("settings-ask", Some(Open::Settings(v))) => v.clone().update(cx, |v, cx| v.drive_ask(rest, window, cx)),
        ("setting", Some(Open::Settings(v))) => match rest.split_once(' ') {
            Some(("sound", on)) => {
                let on = on == "on";
                v.clone().update(cx, |v, cx| v.set_prefs(|p| p.sound = on, cx));
                true
            }
            Some(("copy-on-select", value)) if crate::settings::COPY_ON_SELECT.iter().any(|(k, _)| *k == value) => {
                v.clone().update(cx, |v, cx| v.set_copy_on_select(value, cx));
                true
            }
            _ => false,
        },
        ("menu", Some(Open::Library(v))) => {
            v.clone().update(cx, |v, cx| v.toggle_menu(rest, cx));
            true
        }
        ("compare", Some(Open::Library(v))) => {
            v.clone().update(cx, |v, cx| v.compare_with_luna(rest.to_owned(), cx));
            true
        }
        ("update-check", Some(Open::Settings(v))) => {
            v.clone().update(cx, |v, cx| v.check_update(cx));
            true
        }
        ("update-confirm", Some(Open::Settings(v))) => {
            v.clone().update(cx, |v, cx| v.open_update(cx));
            true
        }
        ("cli-check", Some(Open::Settings(v))) => match [Provider::Claude, Provider::Codex].into_iter().find(|p| p.key() == rest) {
            Some(provider) => {
                v.clone().update(cx, |v, cx| v.check_cli(provider, cx));
                true
            }
            None => false,
        },
        (_, Some(Open::Accounts(v))) => v.clone().update(cx, |v, cx| v.drive(verb, rest, window, cx)),
        _ => false,
    }
}
