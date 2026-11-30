//! Per-process trust for project hook declarations. Codex still discovers and
//! runs the hooks. Luna contributes only the keys and hashes it observed.

use super::{config, hooks, trust};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use toml_edit::{InlineTable, Item};

#[derive(Serialize)]
pub(crate) struct SkippedHook {
    event: &'static str,
    command: String,
}

#[derive(Default)]
pub(crate) struct ProjectHooks {
    pub(crate) state: InlineTable,
    pub(crate) skipped: Vec<SkippedHook>,
}

pub(crate) fn for_run(account: &str, cwd: &str, trust_key: Option<&str>, report_skipped: bool) -> ProjectHooks {
    for_roots(account, cwd, trust_key, &crate::settings::get().codex_trusted_roots, report_skipped)
}

fn for_roots(account: &str, cwd: &str, trust_key: Option<&str>, roots: &[String], report_skipped: bool) -> ProjectHooks {
    let cwd = trust::native(cwd);
    let mut result = ProjectHooks::default();
    if !report_skipped && roots.is_empty() {
        return result;
    }
    let Some((_, cwd_inside)) = crate::checkout::project_dir(Path::new(&cwd), roots) else { return result };
    if !report_skipped && !cwd_inside {
        return result;
    }
    let Ok((root, layers)) = config::project_root_and_layers(account, &cwd) else { return result };
    if layers.is_empty() {
        return result;
    }
    let decisions = trust::Decisions::of(account, &cwd, trust_key);
    let saved = config::read(&Path::new(account).join("config.toml")).unwrap_or_default();
    let saved_state = saved.get("hooks").and_then(|h| h.get("state")).and_then(Item::as_table_like);
    let linked =
        trust::checkout_of(&cwd).and_then(|checkout| crate::checkout::registered_repo_of_linked(&checkout).map(|repo| (checkout, repo)));
    for layer in layers {
        let dir = config::layer_dir(&layer);
        let loaded = decisions.layer_trusted(&dir, &root.to_string_lossy(), &cwd);
        // Codex 0.172.0 looks up the corresponding hook folder in a linked
        // worktree's main checkout. Older versions use the local source.
        let source = linked
            .as_ref()
            .and_then(|(checkout, repo)| Some(Path::new(repo).join(Path::new(&dir).strip_prefix(checkout).ok()?).join(".codex")))
            .unwrap_or_else(|| layer.parent().unwrap().to_path_buf());
        let Some((parent, inside)) = crate::checkout::project_dir(source.parent().unwrap(), roots) else { continue };
        if !report_skipped && (!inside || !loaded) {
            continue;
        }
        let Ok(dot_codex) = parent.comparison_child(".codex") else { continue };
        if crate::pty::same_dir(&source.to_string_lossy(), account) {
            continue;
        }
        for name in ["hooks.json", "config.toml"] {
            let Some(events) = read_events(&dot_codex, name) else { continue };
            let path = source.join(name);
            let Some(path) = path.to_str() else { continue };
            for (event, label, matcher_applies, context_applies) in EVENTS {
                let Some(groups) = events.get(event).and_then(|v| Vec::<Group>::deserialize(v).ok()) else { continue };
                for (g, group) in groups.into_iter().enumerate() {
                    let matcher = group.matcher.filter(|_| matcher_applies);
                    for (h, handler) in group.hooks.into_iter().enumerate() {
                        let Some((command, normalized)) = handler.normalize(event, context_applies) else { continue };
                        let key = format!("{path}:{label}:{g}:{h}");
                        let mut identity = json!({"event_name": label, "hooks": [normalized]});
                        if let Some(matcher) = &matcher {
                            identity["matcher"] = json!(matcher);
                        }
                        let hash = hooks::identity_hash(identity);
                        let saved = saved_state.and_then(|state| state.get(&key));
                        if saved.and_then(|s| s.get("enabled")).and_then(Item::as_bool) == Some(false) {
                            continue;
                        }
                        if loaded && saved.and_then(|s| s.get("trusted_hash")).and_then(Item::as_str) == Some(hash.as_str()) {
                            continue;
                        }
                        // Leave room in the Windows command line for the
                        // other overrides, including Luna's status hooks.
                        if loaded && cwd_inside && inside && add_entry(&mut result.state, &key, hash) {
                            continue;
                        }
                        if report_skipped && result.skipped.len() < 64 {
                            let command = match command.char_indices().nth(512) {
                                Some((end, _)) => format!("{}…", &command[..end]),
                                None => command,
                            };
                            result.skipped.push(SkippedHook { event, command });
                        }
                    }
                }
            }
        }
    }
    result
}

fn add_entry(state: &mut InlineTable, key: &str, hash: String) -> bool {
    hooks::trust(state, key, hash);
    if state.to_string().len() <= 8192 {
        return true;
    }
    state.remove(key);
    false
}

type Events = BTreeMap<String, Value>;

fn read_events(dir: &crate::held::Dir, name: &str) -> Option<Events> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        #[serde(rename = "description")]
        _description: Option<String>,
        hooks: Events,
    }
    let mut text = String::new();
    let cap = crate::boundary::SETTINGS_MAX;
    if dir.open_file(name).ok()??.take(cap + 1).read_to_string(&mut text).ok()? as u64 > cap {
        return None;
    }
    if name == "hooks.json" {
        return serde_json::from_str::<File>(&text).ok().map(|file| file.hooks);
    }
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let table = doc.get("hooks")?.as_table_like()?;
    Some(EVENTS.into_iter().filter_map(|(event, ..)| Some((event.to_owned(), toml_json(table.get(event)?)))).collect())
}

fn toml_json(item: &Item) -> Value {
    if let Some(table) = item.as_table_like() {
        return toml_json_table(table);
    }
    if let Some(array) = item.as_array_of_tables() {
        return Value::Array(array.iter().map(|table| toml_json_table(table)).collect());
    }
    item.as_value().map_or(Value::Null, toml_json_value)
}

fn toml_json_table(table: &dyn toml_edit::TableLike) -> Value {
    Value::Object(table.iter().map(|(key, item)| (key.to_owned(), toml_json(item))).collect())
}

fn toml_json_value(value: &toml_edit::Value) -> Value {
    match value {
        toml_edit::Value::InlineTable(table) => toml_json_table(table),
        toml_edit::Value::Array(array) => Value::Array(array.iter().map(toml_json_value).collect()),
        toml_edit::Value::String(value) => json!(value.value()),
        toml_edit::Value::Integer(value) => json!(value.value()),
        toml_edit::Value::Float(value) => json!(value.value()),
        toml_edit::Value::Boolean(value) => json!(value.value()),
        _ => Value::Null,
    }
}

// Event name, Codex's trust label, and whether the runtime uses the
// declaration's matcher and additional-context limit.
const EVENTS: [(&str, &str, bool, bool); 14] = [
    ("PreModelRequest", "pre_model_request", false, false),
    ("PostModelRequest", "post_model_request", false, false),
    ("PreToolUse", "pre_tool_use", true, true),
    ("PermissionRequest", "permission_request", true, false),
    ("PostToolUse", "post_tool_use", true, true),
    ("PreCompact", "pre_compact", true, false),
    ("PostCompact", "post_compact", true, false),
    ("SessionStart", "session_start", true, true),
    ("SessionEnd", "session_end", true, false),
    ("UserPromptSubmit", "user_prompt_submit", false, true),
    ("SubagentStart", "subagent_start", true, true),
    ("SubagentStop", "subagent_stop", true, false),
    ("Stop", "stop", false, false),
    ("Interrupt", "interrupt", false, false),
];

#[derive(Deserialize)]
struct Group {
    matcher: Option<String>,
    #[serde(default)]
    hooks: Vec<Handler>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
enum Handler {
    Command {
        command: String,
        #[serde(alias = "command_windows")]
        command_windows: Option<String>,
        timeout: Option<u64>,
        #[serde(default)]
        r#async: bool,
        status_message: Option<String>,
        additional_context_limit: Option<usize>,
    },
    McpTool {
        server: String,
        tool: String,
        #[serde(default)]
        input: BTreeMap<String, Value>,
        timeout: Option<u64>,
        status_message: Option<String>,
    },
    Prompt,
    Agent,
}

impl Handler {
    fn normalize(self, event: &str, context_applies: bool) -> Option<(String, Value)> {
        let timeout_sec = |timeout: Option<u64>| match event {
            "SessionEnd" | "Interrupt" => timeout.unwrap_or(1).clamp(1, 3),
            _ => timeout.unwrap_or(600).max(1),
        };
        let (command, mut normalized, status) = match self {
            Self::Command { command, command_windows, timeout, r#async, status_message, additional_context_limit } => {
                let command = if cfg!(windows) { command_windows.unwrap_or(command) } else { command };
                if command.trim().is_empty() {
                    return None;
                }
                let mut value = json!({"type": "command", "command": &command, "timeout": timeout_sec(timeout), "async": r#async});
                if let Some(limit) = additional_context_limit.filter(|limit| context_applies && *limit != 2500) {
                    value["additionalContextLimit"] = json!(limit);
                }
                (command, value, status_message)
            }
            Self::McpTool { server, tool, input, timeout, status_message }
                if event != "SessionEnd" && !server.trim().is_empty() && !tool.trim().is_empty() =>
            {
                let value = json!({"type": "mcp_tool", "server": &server, "tool": &tool, "input": input, "timeout": timeout_sec(timeout)});
                (format!("{server}/{tool}"), value, status_message)
            }
            _ => return None,
        };
        if let Some(status) = status {
            normalized["statusMessage"] = json!(status);
        }
        Some((command, normalized))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fixture(std::path::PathBuf);

    impl Fixture {
        fn new() -> Self {
            config::use_empty_machine_layers_for_test();
            let base = std::env::temp_dir().canonicalize().unwrap();
            // The test config takes the ordinary absolute path syntax.
            let base = base.to_str().unwrap().trim_start_matches(r"\\?\");
            let base = Path::new(base).join(format!("luna-project-hooks-{}", crate::secret::random_hex(8)));
            fs::create_dir_all(base.join("account")).unwrap();
            Self(base)
        }

        fn plan(&self, path: &Path, roots: &[String]) -> ProjectHooks {
            let cwd = path.to_str().unwrap();
            for_roots(self.0.join("account").to_str().unwrap(), cwd, Some(&trust::override_key(cwd)), roots, true)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_hook_edit_needs_a_new_hash_and_keeps_the_account_file_untouched() {
        let fixture = Fixture::new();
        let project = fixture.0.join("project");
        let dot = project.join(".codex");
        fs::create_dir_all(&dot).unwrap();
        let account_config = fixture.0.join("account/config.toml");
        fs::write(&account_config, "# kept byte for byte\n").unwrap();
        let root = vec![fixture.0.to_str().unwrap().to_owned()];
        let json = dot.join("hooks.json");
        let write = |cmd| {
            fs::write(
                &json,
                serde_json::to_vec(&json!({"hooks":{"UserPromptSubmit":[{
                    "matcher": "*", "hooks":[{"type":"command","command":cmd}]
                }]}}))
                .unwrap(),
            )
            .unwrap();
        };
        let config = dot.join("config.toml");
        fs::write(&config, "[[hooks.SessionEnd]]\n[[hooks.SessionEnd.hooks]]\ntype = 'command'\ncommand = 'end'\n").unwrap();
        let command = r#"cmd.exe /d /c "echo prompt>codex-prompt-marker""#;
        write(command);
        let before = fixture.plan(&project, &root);
        let key = format!("{}:user_prompt_submit:0:0", json.display());
        let end = format!("{}:session_end:0:0", config.display());
        let hash = |state: &InlineTable, key| {
            state.get(key).unwrap().as_inline_table().unwrap().get("trusted_hash").unwrap().as_str().unwrap().to_owned()
        };
        assert_eq!(before.state.len(), 2);
        assert!(before.skipped.is_empty());
        // Codex 0.172.0 hooks/list hashes the command with the default
        // timeout and leaves the UserPromptSubmit matcher out.
        assert_eq!(hash(&before.state, &key), "sha256:44405804d849555aa8a6ac2b735317a37474038fbe50351321ba1627aef3ee52");
        assert_eq!(hash(&before.state, &end), hooks::trusted_hash("session_end", "end", 1));
        write("different command");
        let after = fixture.plan(&project, &root);
        assert_ne!(hash(&before.state, &key), hash(&after.state, &key));
        assert_eq!(hash(&before.state, &end), hash(&after.state, &end));
        assert_eq!(fs::read_to_string(account_config).unwrap(), "# kept byte for byte\n");

        let outside = fixture.plan(&project, &[]);
        assert!(outside.state.is_empty());
        assert_eq!(
            serde_json::to_value(outside.skipped).unwrap(),
            json!([
                {"event":"UserPromptSubmit","command":"different command"}, {"event":"SessionEnd","command":"end"}
            ])
        );
    }

    #[test]
    fn a_nested_repo_gets_its_own_hooks_and_a_linked_hook_dir_earns_no_trust() {
        let fixture = Fixture::new();
        let outer = fixture.0.join("outer");
        let nested = outer.join("nested");
        let outside = fixture.0.join("outer-other").join(".codex");
        let roots = [outer.to_str().unwrap().to_owned()];
        #[cfg(windows)]
        let roots = roots.map(|root| root.to_lowercase().replace('\\', "/"));
        for project in [&outer, &nested] {
            fs::create_dir_all(project.join(".git")).unwrap();
            fs::write(project.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
        }
        for dir in [&outer.join(".codex"), &nested.join(".codex"), &outside] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"report"}]}]}}"#).unwrap();
        }
        let plan = fixture.plan(&nested, &roots);
        assert_eq!(plan.state.len(), 1);
        assert!(plan.state.contains_key(&format!("{}:stop:0:0", nested.join(".codex").join("hooks.json").display())));
        assert!(fixture.plan(outside.parent().unwrap(), &roots).state.is_empty(), "a sibling with the same path prefix");
        let dot = nested.join(".codex");
        fs::remove_dir_all(&dot).unwrap();
        crate::checkout::link_dir(&dot, &outside);
        let plan = fixture.plan(&nested, &roots);
        assert!(plan.state.is_empty());
        assert!(plan.skipped.is_empty(), "commands behind the link are not disclosed");
    }
}
