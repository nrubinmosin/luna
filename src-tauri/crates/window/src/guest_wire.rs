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

/// How many JSON values an event may be made of.
const EVENT_NODES: usize = 2048;

/// Whether `valid_event` takes a payload of this many parts: a core asks
/// before it sends one that has to arrive.
pub fn event_fits(value: &Value) -> bool {
    within(value, &mut { EVENT_NODES })
}

pub fn valid_event(name: &str, value: &Value, max_output: usize) -> bool {
    if name == event::PTY_OUTPUT {
        return Output::deserialize(value).is_ok_and(|o| {
            id(o.id) && !o.data.is_empty() && o.data.len() <= max_output && o.offset.checked_add(o.data.len() as u64).is_some()
        });
    }
    if !event_fits(value) {
        return false;
    }
    match name {
        event::PTY_EXIT => crate::models::PtyExit::deserialize(value).is_ok_and(|v| id(&v.id)),
        event::PTY_INPUT_REFUSED => crate::models::InputRefused::deserialize(value).is_ok_and(|v| id(&v.id)),
        event::HELPERS => typed::<Vec<crate::dialogs::rows::Helper>>(value),
        event::PTY_REMOVING => typed::<Vec<workspace::Removing>>(value),
        event::HELPER_APPROVAL => crate::dialogs::approval::valid_wire(value),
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
        panels::event::ACCOUNT_HEALTH | event::LIBRARY_LAID_OUT => value.is_null(),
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
    reply_shape(name, value).unwrap_or(false)
}

pub fn has_reply_shape(name: &str) -> bool {
    reply_shape(name, &Value::Null).is_some()
}

fn library_folders_valid(o: &crate::library::Overview) -> bool {
    use crate::guest_folders::absolute;
    o.selected_folder.as_ref().is_none_or(|path| o.folders.iter().any(|f| &f.path == path))
        && o.folders.iter().all(|f| {
            absolute(&f.path)
            && f.parents.iter().all(|p| absolute(p) && p != &f.path)
            && f.scope_parent
                .as_deref()
                .is_none_or(|p| absolute(p) && f.path.trim_end_matches('/').rsplit_once('/').is_some_and(|(parent, _)| p == parent))
            && f.repositories.len() <= 2
            // A Linux filename can have 255 bytes before lossy UTF-8 conversion.
            && f.repositories.iter().all(|name| !name.is_empty() && name.len() <= 255 * 3 && !name.contains('/'))
            && f.more_repositories <= 256
        })
}

fn library_folder_overview(value: &Value) -> bool {
    ["folders", "skills", "accounts"].into_iter().all(|field| value.get(field).is_some_and(Value::is_array))
        && crate::library::Overview::deserialize(value).is_ok_and(|o| library_folders_valid(&o))
}

pub fn valid_paste_reply(action: &str, value: &Value) -> bool {
    use crate::settings_paste::*;
    if action == "select" {
        return value.as_str().is_some_and(|text| !text.is_empty() && text.len() <= MAX_PATCH);
    }
    if !within(value, &mut { MAX_REPLY / 2 }) || value.to_string().len() > MAX_REPLY {
        return false;
    }
    let valid_rows = |keys: Vec<&Key>| {
        keys.len() <= MAX_ROWS
            && keys.iter().all(|key| valid_key(key))
            && keys.iter().copied().collect::<std::collections::BTreeSet<_>>().len() == keys.len()
    };
    match action {
        "beforeLogin" | "afterLogin" => value.is_boolean(),
        "preview" | "current" => Preview::deserialize(value).is_ok_and(|v| {
            v.revision.as_deref().is_none_or(hash)
                && (v.rows.is_empty() || v.revision.is_some())
                && valid_rows(v.rows.iter().map(|r| &r.key).collect())
                && v.rows.iter().all(|row| {
                    row.value.as_ref().is_none_or(|value| {
                        !row.empty_table
                            && row.unavailable.is_none()
                            && bounded_value(&value.data)
                            && value.toml.as_ref().is_none_or(|text| text.len() <= 2 * MAX_VALUE)
                    })
                })
        }),
        "apply" => Written::deserialize(value).is_ok_and(|v| match v {
            Written::Saved { revision, durability_error, .. } => {
                hash(&revision) && durability_error.as_ref().is_none_or(|s| s.len() <= 4096)
            }
            Written::Conflict { revision } => revision.is_none(),
            Written::CommentLoss { key } => valid_key(&key),
        }),
        _ => false,
    }
}

fn reply_shape(name: &str, value: &Value) -> Option<bool> {
    use crate::{accounts, dialogs, dto};
    use dialogs::{choice, helpers, rows};
    Some(match name {
        crate::guest_attachment::COMMAND => crate::guest_attachment::valid_reply(value),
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
        "project_folder_create" => value.is_null(),
        "read_guest_text_file" => crate::viewer::valid_guest_file(value),
        "guest_text_file_modified" => value.is_null() || value.as_str().is_some_and(crate::viewer::valid_modified),
        "library_folder_overview" | "library_set_folder" | "library_set_folder_skill" => library_folder_overview(value),
        "library_move_folder_rules" => value.is_null(),
        "library_widen_folder" => crate::library::Widened::deserialize(value).is_ok_and(|w| {
            crate::guest_folders::absolute(&w.selected_path)
                && value.get("overview").is_some_and(|o| if o.is_null() { w.layout_error.is_some() } else { library_folder_overview(o) })
        }),
        "cli_status" => typed::<Option<settings::CliStatus>>(value),
        "cli_versions" => typed::<Option<settings::CliVersions>>(value),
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
        "save_account_config" | "change_account_hook" => typed::<accounts::editor::Written>(value),
        "account_hooks" => crate::account_hooks::valid_listing(value),
        "account_hook_effects" => crate::account_hooks::valid_outlook(value),
        "format_account_config" => value.is_string(),
        "account_limits" => typed::<Option<crate::status::dto::ClaudeLimits>>(value),
        "codex_limits" => typed::<Option<crate::status::dto::CodexLimits>>(value),
        "settings_sync_state" | "set_settings_parent" | "set_settings_sync_on_start" => value.as_object().is_some_and(|o| {
            o.len() == 3
                && o.get("onStart").is_some_and(Value::is_boolean)
                && ["claude", "codex"].into_iter().all(|key| {
                    o.get(key).is_some_and(|value| value.is_null() || value.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 256))
                })
        }),
        "sync_settings_now" => value.as_object().is_some_and(|o| {
            o.len() == 2
                && ["synced", "failed"].into_iter().all(|key| {
                    o.get(key).and_then(Value::as_array).is_some_and(|rows| {
                        rows.len() <= 4096 && rows.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 4096))
                    })
                })
        }),
        "account_settings_paste" => {
            ["beforeLogin", "preview", "current", "select", "apply"].into_iter().any(|action| valid_paste_reply(action, value))
        }
        "helper_settings" | "set_max_helpers" | "set_delegate_auto_compact_tokens" | "set_agent_settings" => {
            typed::<settings::HelperSettings>(value)
        }
        "agent_blocked_accounts" => typed::<Vec<String>>(value),
        "copy_on_select" | "set_copy_on_select" => {
            value.as_str().is_some_and(|mode| settings::COPY_ON_SELECT.iter().any(|(key, _)| *key == mode))
        }
        "claude_defaults" => typed::<choice::ClaudeDefaults>(value),
        "codex_defaults" => typed::<choice::CodexDefaults>(value),
        "claude_default_model" => typed::<Option<String>>(value),
        "claude_models" => typed::<Vec<choice::ClaudeModel>>(value),
        "codex_models" => typed::<Vec<choice::CodexModel>>(value),
        "chat_folder_check" => typed::<dialogs::create::FolderCheck>(value),
        "saved_title" => typed::<Option<workspace::SavedTitle>>(value),
        "trust_codex_hooks" | "set_trust_codex_hooks" | "claude_untrust_folder" => value.is_boolean(),
        "claude_folder_trusted" => dto::ClaudeTrust::read(value).is_some(),
        "codex_folder_trusted" => typed::<dto::CodexFolderTrust>(value),
        "claude_trusted_folders" => typed::<Vec<dto::ClaudeTrustedFolder>>(value),
        "codex_trusted_roots" | "edit_codex_trusted_root" => typed::<Vec<String>>(value),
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
        "waiting_texts" | "set_waiting_texts" => typed::<dto::WaitingTexts>(value),
        "kill_session"
        | "clear_question"
        | "kill_orphan"
        | "background_delete"
        | "background_kill"
        | "chat_names"
        | "account_usage"
        | "delete_account_checked"
        | "claude_trust_folder"
        | "helper_approval_answer"
        | "cli_update_now" => value.is_null(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_event_cannot_invoke_desktop() {
        for name in [
            event::CORE_STATE,
            event::SETTINGS_UNREAD,
            event::ENVIRONMENT_DELIVERY,
            event::LIBRARY_HOOKS_TOLD,
            event::LIBRARY_INCOMING,
            event::SETTINGS_CHANGED,
            event::SETTINGS_NOT_MADE,
            event::NOTIFY,
            event::START_OVER,
            event::STATE_SAVED,
            crate::desktop::event::OPEN_CHAT,
            crate::desktop::event::UPDATE_PROGRESS,
            crate::status::event::POWER_STATE,
            crate::guest_attachment::COMMAND,
        ] {
            assert!(!valid_event(name, &serde_json::json!({"id":"same","data":"test","offset":0}), 64));
        }
        // It says that a pass ended, and nothing of what it did.
        assert!(valid_event(event::LIBRARY_LAID_OUT, &Value::Null, 64));
        assert!(!valid_event(event::LIBRARY_LAID_OUT, &serde_json::json!({ "written": [] }), 64));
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
    fn guest_paste_rejects_mismatched_actions_and_unbounded_rows() {
        use serde_json::json;
        let row = |data: Value| json!({"key":["k"],"value":{"data":data},"empty_table":false});
        let preview = |rows| json!({"revision":"a".repeat(64),"rows":rows});
        assert!(valid_paste_reply("preview", &preview(vec![row(Value::Null)])));
        assert!(!valid_paste_reply("select", &preview(vec![row(Value::Null)])));
        assert!(!valid_paste_reply("preview", &preview(vec![row(Value::Null), row(Value::Null)])));
        assert!(!valid_paste_reply("preview", &preview(vec![row(json!("a".repeat(crate::settings_paste::MAX_VALUE + 1)))])));
        let rows: Vec<_> = (0..=crate::settings_paste::MAX_ROWS).map(|i| json!({"key":[i.to_string()],"empty_table":false})).collect();
        assert!(!valid_paste_reply("preview", &preview(rows)));
        assert!(!valid_paste_reply("prepare", &json!({"seal":"a".repeat(64),"rows":[]})));
        assert!(!valid_paste_reply("apply", &json!({"status":"conflict","revision":"fixture"})));
    }

    #[test]
    fn a_guest_hook_listing_stays_within_its_bounds() {
        use crate::account_hooks::{MAX_EFFECTS, MAX_HOOKS, MAX_TEXT};
        use serde_json::json;
        let hook = |runs: String| {
            json!({"at":{"event":"Stop","group":0,"handler":0},"matcher":null,"kind":"command","runs":runs,"timeout":null,
                "fields":[],"editable":true,"removable":true,"missing":null,"review":null})
        };
        let listing = |hooks: Vec<Value>| json!([{"file":"settings.json","revision":"r","hooks":hooks,"error":null,"cut":false,"off":false,"willOverwriteOnSync":false}]);
        assert!(valid_reply("account_hooks", &listing(vec![hook("true".into())])));
        assert!(!valid_reply("account_hooks", &listing(vec![hook("x".repeat((MAX_TEXT + 1) * 4 + 1))])));
        assert!(!valid_reply("account_hooks", &listing(vec![hook("true".into()); MAX_HOOKS + 1])));
        assert!(!valid_reply("account_hooks", &json!({"hooks":[]})));
        let outlook = |n: usize| {
            let hook = json!({"event":"Stop","runs":"a","own":false,"fate":"needsReview"});
            json!({"status":"effects","effects":{"hooks":vec![hook; n]}})
        };
        assert!(valid_reply("account_hook_effects", &outlook(MAX_EFFECTS)));
        assert!(!valid_reply("account_hook_effects", &outlook(MAX_EFFECTS + 1)));
        assert!(valid_reply("account_hook_effects", &json!({"status":"conflict","revision":null})));
        assert!(valid_reply("change_account_hook", &json!({"status":"conflict","revision":"r"})));
        assert!(!valid_reply("change_account_hook", &json!({"status":"done"})));
    }

    #[test]
    fn attachments_and_settings_paste_use_their_own_reply_shapes() {
        use serde_json::json;
        let command = crate::guest_attachment::COMMAND;
        let begun = json!({"ticket":"a".repeat(32)});
        assert!(valid_reply(command, &begun));
        assert!(valid_reply(command, &Value::Null));
        assert!(!valid_paste_reply("preview", &begun));
        assert!(!valid_reply(command, &json!({"revision":"a".repeat(64),"rows":[]})));
    }

    #[test]
    fn guest_replies_do_not_change_shape_or_admit_desktop_actions() {
        let valid = serde_json::json!({"path":"/work","parent":"/","entries":["Project"],"next":null});
        assert!(valid_reply("folder_children", &valid));
        assert!(valid_reply("project_folder_create", &Value::Null));
        assert!(!valid_reply("project_folder_create", &serde_json::json!({"path":"/etc"})));
        assert!(!valid_reply("folder_children", &serde_json::json!({"path":7,"entries":[]})));
        assert!(!valid_reply("update_install", &Value::Null));
        assert!(!valid_reply("power_state", &Value::Null));
        assert!(valid_reply("rename_account", &serde_json::json!({"refused":"account in use"})));
        assert!(!valid_reply("rename_account", &serde_json::json!({"refused":"no","name":"wrong"})));
        for command in [
            "set_agent_account",
            "library_overview",
            "library_folder_overview",
            "library_move_folder_rules",
            "library_read",
            "library_sync",
            "library_set_accounts",
            "library_set_audience",
            "library_set_runs_on",
            "library_set_folder",
            "library_set_folder_skill",
            "library_widen_folder",
            "library_choose_instructions",
            "library_set_instructions",
        ] {
            assert!(!valid_reply(command, &serde_json::json!({})), "{command}");
            assert!(!valid_reply(command, &serde_json::json!([])), "{command}");
        }
    }

    #[test]
    fn a_guest_file_has_the_shape_and_size_the_viewer_reads() {
        use serde_json::json;
        let file = |text: &str, size: u64| {
            json!({"text":text,"lineCount":text.lines().count(),"modified":"2026-01-02T03:04:05Z","size":size,
                "encoding":"UTF-8","encodingNote":null})
        };
        let good = file("one\ntwo\n", 8);
        assert!(valid_reply("read_guest_text_file", &good));
        assert!(valid_reply("read_guest_text_file", &file("", 0)));
        for (field, value) in [
            ("text", json!(7)),
            ("text", json!("one\0\ntwo")),
            ("text", json!("x\n".repeat(16))),
            ("lineCount", json!(3)),
            ("size", json!(crate::FILE_MAX + 1)),
            ("size", json!(-1)),
            ("modified", json!("soon")),
            ("modified", json!(null)),
            ("encoding", json!("a\u{202e}b")),
            ("encodingNote", json!("n".repeat(257))),
            ("path", json!("/etc/hosts")),
        ] {
            let mut bad = good.clone();
            bad[field] = value;
            assert!(!valid_reply("read_guest_text_file", &bad), "{field}");
        }
        for bad in [Value::Null, json!("text"), json!([]), json!({}), json!({"text":"only"})] {
            assert!(!valid_reply("read_guest_text_file", &bad), "{bad}");
        }
        let largest = "x".repeat(crate::FILE_MAX as usize);
        assert!(valid_reply("read_guest_text_file", &file(&largest, crate::FILE_MAX)));
        // No longer than so many bytes can decode to.
        for (encoding, longest) in [("UTF-8", 8), ("UTF-16 LE", 12), ("UTF-16 BE", 12), ("Windows-1252", 24)] {
            for (length, valid) in [(longest, true), (longest + 1, false)] {
                let mut reply = file(&"x".repeat(length), 8);
                reply["encoding"] = json!(encoding);
                assert_eq!(valid_reply("read_guest_text_file", &reply), valid, "{length} of {encoding}");
            }
        }

        assert!(valid_reply("guest_text_file_modified", &json!("2026-01-02T03:04:05.123456789Z")));
        assert!(valid_reply("guest_text_file_modified", &Value::Null));
        for bad in [json!("soon"), json!("2".repeat(65)), json!(1), good] {
            assert!(!valid_reply("guest_text_file_modified", &bad));
        }
    }

    #[test]
    fn guest_library_folder_replies_require_a_placement_shape_and_guest_paths() {
        let valid = panels::demo::guest_folder_scope_overview();
        assert!(valid_reply("library_folder_overview", &valid));
        assert!(valid_reply("library_set_folder", &valid));
        assert!(valid_reply("library_set_folder_skill", &valid));
        let mut lossy_name = valid.clone();
        lossy_name["folders"][0]["repositories"] = serde_json::json!(["\u{FFFD}".repeat(255)]);
        assert!(valid_reply("library_folder_overview", &lossy_name));
        assert!(!valid_reply("library_overview", &valid));
        let mut bad = valid.clone();
        bad["folders"][0]["path"] = serde_json::json!(r"C:\work\repo");
        assert!(!valid_reply("library_folder_overview", &bad));
        bad = valid.clone();
        bad["folders"][0]["scopeParent"] = serde_json::json!("/home/agent");
        assert!(!valid_reply("library_folder_overview", &bad));
        assert!(!valid_reply(
            "library_widen_folder",
            &serde_json::json!({
                "selectedPath": "/home/agent/../elsewhere", "overview": valid
            })
        ));
    }
}
