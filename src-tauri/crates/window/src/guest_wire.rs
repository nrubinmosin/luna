//! The UI data allowed off a guest wire. Desktop, power, lifecycle and
//! updater events are never in this table, even if they look well formed.

use crate::{event, panels, settings, workspace};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

/// Decoded UTF-8 bytes per live PTY event, shared with the producer.
pub const PTY_PIECE_MAX: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Output<'a> {
    id: &'a str,
    data: &'a str,
    offset: u64,
    #[serde(default)]
    #[serde(rename = "key_timing")]
    _key_timing: Option<serde::de::IgnoredAny>,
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
    if name == event::PTY_OUTPUT {
        return Output::deserialize(value).is_ok_and(|o| {
            id(o.id) && !o.data.is_empty() && o.data.len() <= max_output && o.offset.checked_add(o.data.len() as u64).is_some()
        });
    }
    if !within(value, &mut 2048) {
        return false;
    }
    match name {
        event::PTY_EXIT => crate::models::PtyExit::deserialize(value).is_ok_and(|v| id(&v.id)),
        event::PTY_INPUT_REFUSED => crate::models::InputRefused::deserialize(value).is_ok_and(|v| id(&v.id)),
        event::HELPERS => typed::<Vec<crate::dialogs::rows::Helper>>(value),
        event::PTY_REMOVING => typed::<Vec<workspace::Removing>>(value),
        event::DOCKER_GUARD_ASK => crate::dialogs::valid_docker_ask(value),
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

/// Validate successful responses using the receiving window models' DTOs
/// before exposing them to a caller. Adding a guest command requires a
/// response shape here as well as a lane on the core.
pub fn valid_reply(name: &str, value: &Value) -> bool {
    if !within(value, &mut 64_000) {
        return false;
    }
    use crate::{accounts, dialogs, dto, library};
    use dialogs::{choice, helpers, rows};
    match name {
        "ensure_claude_session" | "ensure_codex_session" => crate::term::valid_guest_attachment(value),
        "sessions_meta" => typed::<Vec<workspace::Look>>(value),
        "session_properties" => typed::<Option<dto::SessionProperties>>(value),
        "delete_session" => value.get("removing").is_some_and(Value::is_boolean),
        "background_helpers" => typed::<Vec<rows::Helper>>(value),
        "background_promote" => typed::<helpers::Promoted>(value),
        "background_promoted" => value.is_boolean(),
        "background_at_stake" => typed::<Vec<rows::AtStake>>(value),
        "background_transcript" => typed::<helpers::Transcript>(value),
        "worktree_removals" => typed::<Vec<workspace::Removing>>(value),
        "list_accounts" => typed::<Vec<workspace::Account>>(value),
        "folder_children" => typed::<crate::guest_folders::Page>(value),
        "cli_status" => typed::<Option<settings::CliStatus>>(value),
        "cli_versions" => typed::<Option<settings::CliVersions>>(value),
        "library_overview"
        | "library_sync"
        | "library_set_source"
        | "library_set_folder"
        | "library_system_reset"
        | "library_new_skill"
        | "library_delete_skill"
        | "library_new_instructions"
        | "library_rename_instructions"
        | "library_delete_instructions" => typed::<library::Overview>(value),
        "library_read" => typed::<library::LibraryFile>(value),
        "library_write_checked" => typed::<library::Written>(value),
        "library_check_system" => typed::<Option<String>>(value),
        "library_system_compare" => typed::<library::SystemCompare>(value),
        "library_rename_skill" => typed::<library::Renamed>(value),
        "orphan_sessions" => typed::<Vec<crate::status::dto::Orphan>>(value),
        "account_identity" | "edit_account_identity" => typed::<accounts::Identity>(value),
        "create_account" => typed::<accounts::Account>(value) && value.get("id").and_then(Value::as_str).is_some_and(id),
        "rename_account" => {
            if let Some(reason) = value.get("refused") {
                value.as_object().is_some_and(|o| o.len() == 1) && reason.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 4096)
            } else {
                typed::<accounts::Account>(value)
            }
        }
        "read_account_config" => typed::<accounts::editor::File>(value),
        "check_account_config" => typed::<Option<accounts::editor::Problem>>(value),
        "save_account_config" => typed::<accounts::editor::Written>(value),
        "format_account_config" => value.is_string(),
        "account_limits" => typed::<Option<crate::status::dto::ClaudeLimits>>(value),
        "codex_limits" => typed::<Option<crate::status::dto::CodexLimits>>(value),
        "settings_sync_state" => typed::<accounts::SyncState>(value),
        "helper_settings" | "set_max_helpers" | "set_delegate_auto_compact_tokens" => typed::<settings::HelperSettings>(value),
        "agent_blocked_accounts" => typed::<Vec<String>>(value),
        "copy_on_select" | "set_copy_on_select" => {
            value.as_str().is_some_and(|mode| settings::COPY_ON_SELECT.iter().any(|(key, _)| *key == mode))
        }
        "claude_defaults" => typed::<choice::ClaudeDefaults>(value),
        "codex_defaults" => typed::<choice::CodexDefaults>(value),
        "claude_models" => typed::<Vec<choice::ClaudeModel>>(value),
        "codex_models" => typed::<Vec<choice::CodexModel>>(value),
        "chat_folder_check" => typed::<dialogs::create::FolderCheck>(value),
        "saved_title" => typed::<Option<workspace::SavedTitle>>(value),
        "claude_folder_trusted" | "trust_codex_hooks" | "set_trust_codex_hooks" => value.is_boolean(),
        "codex_folder_trusted" => typed::<dto::CodexFolderTrust>(value),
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
        "kill_session"
        | "kill_orphan"
        | "background_delete"
        | "background_kill"
        | "chat_names"
        | "account_usage"
        | "delete_account_checked"
        | "claude_trust_folder"
        | "docker_guard_answer"
        | "cli_update_now" => value.is_null(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_event_cannot_invoke_desktop() {
        for name in [
            event::CORE_STATE,
            event::ENVIRONMENT_DELIVERY,
            event::LIBRARY_INCOMING,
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
        let timing = serde_json::json!({
            "id": 13, "received_us": 1000, "read_us": 4000, "receive_to_write_us": 2000, "write_to_read_us": 1000,
            "read_to_emit_us": 1500
        });
        let mut output = serde_json::json!({"id":"same","data":"test","offset":0,"key_timing":timing});
        assert!(valid_event(event::PTY_OUTPUT, &output, 64));
        use crate::diagnostics::keys::CoreOutput;
        assert!(CoreOutput::from_payload(&output).is_some());
        output["key_timing"]["receive_to_write_us"] = 61_000_000.into();
        assert!(valid_event(event::PTY_OUTPUT, &output, 64));
        assert!(CoreOutput::from_payload(&output).is_none());
        output["key_timing"]["secret"] = "LEAK_MARKER".into();
        assert!(valid_event(event::PTY_OUTPUT, &output, 64));
        assert!(CoreOutput::from_payload(&output).is_none());
        output["key_timing"] = serde_json::json!([vec!["LEAK_MARKER"; 2100]]);
        assert!(valid_event(event::PTY_OUTPUT, &output, 64));
        assert!(CoreOutput::from_payload(&output).is_none());
        let good = serde_json::json!({"id":13,"received_us":1000,"read_us":4000,"receive_to_write_us":2000,
            "write_to_read_us":1000,"read_to_emit_us":1500});
        output["key_timing"] = serde_json::json!({"newest":good,"first":{"id":"bad","secret":"LEAK_MARKER"}});
        assert!(valid_event(event::PTY_OUTPUT, &output, 64));
        let timings = crate::diagnostics::keys::Timing::from_payload(&output);
        assert_eq!(timings.newest.unwrap().id, 13);
        assert!(timings.first.is_none());
        output["other"] = 1.into();
        assert!(!valid_event(event::PTY_OUTPUT, &output, 64));
        assert!(!valid_event(event::PTY_OUTPUT, &serde_json::json!({"id":"same","data":"test","offset":u64::MAX}), 64));
    }

    #[test]
    fn guest_replies_do_not_change_shape_or_admit_desktop_actions() {
        let valid = serde_json::json!({"path":"/work","parent":"/","entries":["Project"],"next":null});
        assert!(valid_reply("folder_children", &valid));
        assert!(!valid_reply("folder_children", &serde_json::json!({"path":7,"entries":[]})));
        assert!(!valid_reply("update_install", &Value::Null));
        assert!(!valid_reply("power_state", &Value::Null));
        assert!(valid_reply("rename_account", &serde_json::json!({"refused":"account in use"})));
        assert!(!valid_reply("rename_account", &serde_json::json!({"refused":"no","name":"wrong"})));
        for command in [
            "set_agent_account",
            "set_settings_parent",
            "set_settings_sync_on_start",
            "sync_settings_now",
            "library_set_accounts",
            "library_set_audience",
            "library_set_folder_skill",
            "library_set_instructions",
        ] {
            assert!(!valid_reply(command, &serde_json::json!({})), "{command}");
            assert!(!valid_reply(command, &serde_json::json!([])), "{command}");
        }
    }
}
