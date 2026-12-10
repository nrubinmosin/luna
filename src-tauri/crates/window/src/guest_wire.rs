//! The UI data allowed off a guest wire. Desktop, power, lifecycle and
//! updater events are never in this table, even if they look well formed.

use crate::{event, panels, settings, workspace};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Output<'a> {
    id: &'a str,
    data: &'a str,
    offset: u64,
}

fn id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}

fn typed<T: DeserializeOwned>(v: &Value) -> bool {
    T::deserialize(v).is_ok()
}

/// JSON arrays of tiny values expand far more than strings do. Limit that
/// expansion separately from the relay's wire byte limit.
fn within(value: &Value, nodes: &mut usize) -> bool {
    let Some(left) = nodes.checked_sub(1) else { return false };
    *nodes = left;
    match value {
        Value::Array(children) => children.iter().all(|v| within(v, nodes)),
        Value::Object(children) => children.iter().all(|(key, v)| key.len() <= 4096 && within(v, nodes)),
        _ => true,
    }
}

pub fn valid_event(name: &str, value: &Value, max_output: usize) -> bool {
    if !within(value, &mut 2048) {
        return false;
    }
    match name {
        event::PTY_OUTPUT => Output::deserialize(value)
            .is_ok_and(|o| id(o.id) && o.data.len() <= max_output && o.offset.checked_add(o.data.len() as u64).is_some()),
        event::PTY_EXIT => crate::models::PtyExit::deserialize(value).is_ok_and(|v| id(&v.id)),
        event::PTY_INPUT_REFUSED => crate::models::InputRefused::deserialize(value).is_ok_and(|v| id(&v.id)),
        event::HELPERS => typed::<Vec<crate::dialogs::rows::Helper>>(value),
        event::PTY_REMOVING => typed::<Vec<workspace::Removing>>(value),
        panels::event::CLI_STATUS => settings::CliStatus::deserialize(value).is_ok_and(|v| v.provider.is_some() && v.path.len() <= 4096),
        panels::event::CLI_CANARY => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Canary<'a> {
                provider: panels::Provider,
                version: &'a str,
            }
            Canary::deserialize(value).is_ok_and(|v| panels::Provider::ALL.contains(&v.provider) && v.version.len() <= 128)
        }
        panels::event::ACCOUNT_HEALTH => value.is_null(),
        _ => false,
    }
}

/// Validate data that can select a session, a path or a settings action
/// before exposing it to a caller. The other read models deserialize their
/// own DTOs, and cannot authorize a desktop action.
pub fn valid_reply(name: &str, value: &Value) -> bool {
    if !within(value, &mut 64_000) {
        return false;
    }
    match name {
        "ensure_claude_session" | "ensure_codex_session" => crate::term::valid_guest_attachment(value),
        "sessions_meta" => typed::<Vec<workspace::Look>>(value),
        "background_helpers" => typed::<Vec<crate::dialogs::rows::Helper>>(value),
        "worktree_removals" => typed::<Vec<workspace::Removing>>(value),
        "list_accounts" => typed::<Vec<workspace::Account>>(value),
        "folder_children" => typed::<crate::guest_folders::Page>(value),
        "cli_status" => typed::<Option<settings::CliStatus>>(value),
        "cli_versions" => typed::<Option<settings::CliVersions>>(value),
        "library_overview" => typed::<crate::library::Overview>(value),
        "library_sync"
        | "library_set_source"
        | "library_set_instructions"
        | "library_set_accounts"
        | "library_set_folder"
        | "library_set_folder_skill"
        | "library_system_reset"
        | "library_new_skill"
        | "library_delete_skill"
        | "library_new_instructions"
        | "library_rename_instructions"
        | "library_delete_instructions" => typed::<crate::library::Overview>(value),
        "library_read" => typed::<crate::library::LibraryFile>(value),
        "library_check_system" => typed::<Option<String>>(value),
        "library_system_compare" => typed::<crate::library::SystemCompare>(value),
        "library_rename_skill" => typed::<crate::library::Renamed>(value),
        "orphan_sessions" => typed::<Vec<crate::status::dto::Orphan>>(value),
        "account_identity" | "edit_account_identity" => typed::<crate::accounts::Identity>(value),
        "account_limits" => typed::<Option<crate::status::dto::ClaudeLimits>>(value),
        "codex_limits" => typed::<Option<crate::status::dto::CodexLimits>>(value),
        "settings_sync_state" | "set_settings_parent" | "set_settings_sync_on_start" => typed::<crate::accounts::SyncState>(value),
        "sync_settings_now" => typed::<crate::accounts::SyncReport>(value),
        "helper_settings" | "set_max_helpers" | "set_delegate_auto_compact_tokens" => typed::<settings::HelperSettings>(value),
        "claude_folder_trusted" => value.is_boolean(),
        "codex_folder_trusted" => typed::<crate::dto::CodexFolderTrust>(value),
        "codex_trusted_roots" | "set_codex_trusted_roots" => typed::<Vec<String>>(value),
        "cli_roll_back" => typed::<settings::RolledBack>(value),
        "session_modes" => value.is_string(),
        "get_accounts_root" | "set_accounts_root" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Root<'a> {
                path: &'a str,
                is_default: bool,
            }
            Root::deserialize(value).is_ok_and(|v| v.is_default && v.path.starts_with('/') && v.path.len() <= 4096)
        }
        "orphan_live" => value.is_boolean(),
        // The receiving command's model checks its own shape.
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_event_cannot_invoke_desktop() {
        for name in [
            event::CORE_STATE,
            event::NOTIFY,
            event::START_OVER,
            event::STATE_SAVED,
            crate::desktop::event::OPEN_CHAT,
            crate::desktop::event::UPDATE_PROGRESS,
            crate::status::event::POWER_STATE,
        ] {
            assert!(!valid_event(name, &serde_json::json!({"id":"same","data":"test","offset":0}), 64));
        }
        assert!(valid_event(event::PTY_OUTPUT, &serde_json::json!({"id":"same","data":"test","offset":0}), 64));
        assert!(!valid_event(event::PTY_OUTPUT, &serde_json::json!({"id":"same","data":"test","offset":u64::MAX}), 64));
    }
}
