//! The only launch data that may leave the core for Session Properties.

use super::{Applied, Class, Item};
use crate::provider::Provider;
use luna_window::dto::{custom_property_value, AppliedGroup, AppliedSetting, LaunchRecord, LibraryReceipt};
use std::ffi::OsStr;

pub(crate) const REDACTED: &str = "[redacted]";

pub(crate) use luna_window::dto::property_identifier as identifier;

pub(crate) fn record_launch(
    provider: Provider,
    argv: impl IntoIterator<Item = impl AsRef<OsStr>>,
    applied: &[Applied],
    id: &str,
    scrub: &PropertyScrub,
) -> LaunchRecord {
    // The managed executable's directory can itself contain private text.
    // Fixed CLI spellings give context without including the executable path.
    let exe = match provider {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
    };
    let mut command = exe.to_owned();
    command.push_str(&display_args(argv, scrub));
    let model = launch_value(applied, Item::Model, model_value);
    let effort = launch_value(applied, Item::Effort, effort_value);
    LaunchRecord {
        command,
        version: crate::cli::session_version(id).map(|v| scrub.id(&v).to_owned()),
        applied: scrub.settings(applied),
        conversation: applied
            .iter()
            .find(|item| item.kind == Item::ConversationId)
            .and_then(|item| item.value.strip_prefix("--session-id "))
            .map(|v| scrub.id(v).to_owned()),
        library: PropertyScrub::library(applied),
        model: model.map(|value| {
            if provider == Provider::Claude && crate::claude::models::ALIASES.contains(&value) {
                scrub.observed_model(value)
            } else {
                scrub.model_label(value)
            }
        }),
        resolved_model: model.and_then(|value| scrub.resolved_model(value)),
        effort: effort.map(|value| scrub.effort(value).map_or_else(|| custom_property_value("effort", value), str::to_owned)),
    }
}

fn display_args(argv: impl IntoIterator<Item = impl AsRef<OsStr>>, scrub: &PropertyScrub) -> String {
    let mut command = String::new();
    let mut argument_of = None;
    let mut positional_only = false;
    for (index, word) in argv.into_iter().take(128).enumerate() {
        let word = word.as_ref().to_str().unwrap_or_default();
        let shown = match argument_of.take() {
            Some("model") => scrub.model(word).unwrap_or(REDACTED),
            Some("effort") => scrub.effort(word).unwrap_or(REDACTED),
            Some(flag) => scrub.clean(safe_value(flag, word).unwrap_or(REDACTED)),
            None if positional_only => REDACTED,
            None => match word {
                "--" => {
                    positional_only = true;
                    "--"
                }
                "-c"
                | "-C"
                | "--model"
                | "--effort"
                | "--permission-mode"
                | "--sandbox"
                | "--ask-for-approval"
                | "--resume"
                | "--session-id"
                | "--settings"
                | "--mcp-config"
                | "--append-system-prompt-file"
                | "--add-dir"
                | "--allowedTools"
                | "--disallowedTools"
                | "--agent"
                | "--plugin-dir"
                | "--input-format"
                | "--output-format"
                | "--permission-prompt-tool"
                | "--worktree" => {
                    // Claude's --worktree may have a name, Codex's never does.
                    argument_of = (word != "--worktree").then(|| value_kind(word));
                    word
                }
                "--no-daemon"
                | "--dangerously-bypass-approvals-and-sandbox"
                | "--strict-mcp-config"
                | "--verbose"
                | "--include-partial-messages"
                | "--replay-user-messages"
                | "--print"
                | "-p"
                | "--fresh-system-prompt" => word,
                "--token"
                | "--auth-token"
                | "--api-key"
                | "--password"
                | "--secret"
                | "--authorization"
                | "--system-prompt"
                | "--append-system-prompt" => {
                    argument_of = Some("");
                    REDACTED
                }
                "resume" if index == 0 => {
                    argument_of = Some("identifier");
                    word
                }
                "app-server" | "login" if index == 0 => word,
                // This covers positional prompts, unknown flags (which may
                // carry a value inline), and unknown configuration overrides.
                _ => REDACTED,
            },
        };
        command.push(' ');
        command.push_str(shown);
    }
    command
}

fn value_kind(flag: &str) -> &'static str {
    match flag {
        "--permission-mode" => "permission",
        "--sandbox" => "sandbox",
        "--ask-for-approval" => "approval",
        "--effort" => "effort",
        "--model" => "model",
        "--session-id" | "--resume" | "--agent" => "identifier",
        "--input-format" | "--output-format" => "format",
        "--permission-prompt-tool" => "prompt-tool",
        _ => "",
    }
}

fn safe_value<'a>(kind: &str, value: &'a str) -> Option<&'a str> {
    if kind == "identifier" {
        return Some(identifier(value));
    }
    let allowed: &[&str] = match kind {
        "permission" => &["default", "acceptEdits", "bypassPermissions", "dontAsk", "plan", "auto"],
        "sandbox" => &["read-only", "workspace-write", "danger-full-access"],
        "approval" => &["never", "on-request", "on-failure", "untrusted"],
        "reviewer" => &["user", "auto_review", "guardian_subagent"],
        "effort" => &["minimal", "low", "medium", "high", "xhigh", "max"],
        "format" => &["stream-json", "json", "text"],
        "prompt-tool" => &["stdio"],
        _ => &[],
    };
    allowed.contains(&value).then_some(value)
}

fn model_value(value: &str) -> Option<&str> {
    value.strip_prefix("--model ").or_else(|| value.strip_prefix("model ")?.strip_suffix(" of the thread"))
}

fn effort_value(value: &str) -> Option<&str> {
    value
        .strip_prefix("--effort ")
        .or_else(|| value.strip_prefix("-c model_reasoning_effort=\"")?.strip_suffix('"'))
        .or_else(|| value.strip_prefix("effort ")?.strip_suffix(" of turn/start"))
}

fn launch_value(applied: &[Applied], item: Item, value: fn(&str) -> Option<&str>) -> Option<&str> {
    applied.iter().find(|setting| setting.kind == item).and_then(|setting| value(&setting.value)).filter(|v| !v.is_empty())
}

struct CatalogModel {
    slug: String,
    id: Option<String>,
    efforts: Vec<String>,
}

/// Only fixed vocabulary and typed, validated fields can cross the window link.
/// The launch ledger itself is used by provider builders and may hold free text.
#[derive(Default)]
pub(crate) struct PropertyScrub {
    secrets: Vec<String>,
    catalog: Vec<CatalogModel>,
}

impl PropertyScrub {
    pub(crate) fn new(env: &[(&str, String)]) -> Self {
        let mut secrets: Vec<_> = env
            .iter()
            .filter(|(key, value)| secret_env(key) && !value.is_empty())
            .flat_map(|(_, value)| {
                [Some(value.as_str()), value.split("/hook/").nth(1).and_then(|path| path.rsplit_once('/').map(|(_, token)| token))]
            })
            .flatten()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        secrets.extend(std::env::vars_os().filter_map(|(key, value)| {
            if !secret_env(key.to_str()?) {
                return None;
            }
            value.into_string().ok().filter(|value| !value.is_empty())
        }));
        Self { secrets, catalog: Vec::new() }
    }

    pub(crate) fn for_launch(provider: Provider, account: &str, env: &[(&str, String)]) -> Self {
        let mut scrub = Self::new(env);
        scrub.catalog = match provider {
            Provider::Claude => crate::claude::models::models_known(account)
                .into_iter()
                .map(|m| CatalogModel { slug: m.slug, id: m.model_id, efforts: m.efforts })
                .collect(),
            Provider::Codex => crate::codex::models::models_known(account)
                .into_iter()
                .map(|m| CatalogModel { id: Some(m.slug.clone()), slug: m.slug, efforts: m.efforts })
                .collect(),
        };
        scrub
    }

    fn model<'a>(&self, value: &'a str) -> Option<&'a str> {
        let trusted = self.catalog.iter().any(|m| m.slug == value || m.id.as_deref() == Some(value));
        trusted.then(|| self.id(value)).filter(|v| *v != REDACTED)
    }

    fn model_label(&self, value: &str) -> String {
        self.model(value).map_or_else(|| custom_property_value("model", value), str::to_owned)
    }

    fn resolved_model(&self, value: &str) -> Option<String> {
        self.model(value)?;
        let id = self.catalog.iter().find(|m| m.slug == value).map_or(Some(value), |m| m.id.as_deref())?;
        Some(self.id(id)).filter(|v| *v != REDACTED).map(str::to_owned)
    }

    pub(crate) fn observed_model(&self, value: &str) -> String {
        let shown = self.id(value);
        if shown == REDACTED {
            custom_property_value("model", value)
        } else {
            shown.to_owned()
        }
    }

    fn effort<'a>(&self, value: &'a str) -> Option<&'a str> {
        let effort = self.observed_effort(value)?;
        self.catalog.iter().any(|m| m.efforts.iter().any(|level| level == value)).then_some(effort)
    }

    pub(crate) fn observed_effort<'a>(&self, value: &'a str) -> Option<&'a str> {
        safe_value("effort", value).map(|v| self.clean(v)).filter(|v| *v != REDACTED)
    }

    fn clean<'a>(&self, value: &'a str) -> &'a str {
        if self.secrets.iter().any(|secret| value.contains(secret)) {
            REDACTED
        } else {
            value
        }
    }

    pub(crate) fn id<'a>(&self, value: &'a str) -> &'a str {
        self.clean(identifier(value))
    }

    pub(crate) fn text<'a>(&self, value: &'a str, max_bytes: usize) -> &'a str {
        self.clean(luna_window::dto::property_text(value, max_bytes))
    }

    pub(crate) fn settings(&self, applied: &[Applied]) -> Vec<AppliedSetting> {
        applied
            .iter()
            .take(128)
            .map(|item| {
                let group = match item.key {
                    k if k == Item::ActivityHooks.key() || k == Item::LunaTools.key() || k == Item::HelperMcpAlone.key() => {
                        AppliedGroup::Mcp
                    }
                    k if k.starts_with("library.") || k.starts_with("role.") || k == Item::Constraints.key() => AppliedGroup::Library,
                    _ if item.class == Class::Workaround => AppliedGroup::Workaround,
                    _ => AppliedGroup::Runtime,
                };
                let value = match item.kind {
                    Item::Model => model_value(&item.value).and_then(|v| self.model(v)).unwrap_or(REDACTED),
                    Item::Effort => effort_value(&item.value).and_then(|v| self.effort(v)).unwrap_or(REDACTED),
                    Item::PermissionMode => item
                        .value
                        .strip_prefix("--permission-mode ")
                        .and_then(|v| safe_value("permission", v))
                        .map(|v| self.clean(v))
                        .unwrap_or(REDACTED),
                    Item::Approval => match item.value.as_str() {
                        "--dangerously-bypass-approvals-and-sandbox" => "never",
                        v => v
                            .strip_prefix("--ask-for-approval ")
                            .or_else(|| v.strip_prefix("-c approval_policy=\"")?.strip_suffix('"'))
                            .or_else(|| v.strip_prefix("approval policy ").and_then(|v| v.strip_suffix(" of the resumed thread")))
                            .and_then(|v| safe_value("approval", v))
                            .map(|v| self.clean(v))
                            .unwrap_or(REDACTED),
                    },
                    Item::Reviewer => item
                        .value
                        .strip_prefix("-c approvals_reviewer=\"")
                        .and_then(|v| v.strip_suffix('"'))
                        .and_then(|v| safe_value("reviewer", v))
                        .map(|v| self.clean(v))
                        .unwrap_or(REDACTED),
                    Item::Sandbox => item
                        .value
                        .strip_prefix("--sandbox ")
                        .or_else(|| item.value.split_once(',').or_else(|| item.value.split_once(':')).map(|(mode, _)| mode))
                        .and_then(|v| safe_value("sandbox", v))
                        .map(|v| self.clean(v))
                        .unwrap_or(REDACTED),
                    Item::ConversationId => item.value.strip_prefix("--session-id ").map(|v| self.id(v)).unwrap_or(REDACTED),
                    Item::ActivityHooks => "Enabled for this launch",
                    Item::LunaTools => "Luna server enabled",
                    Item::HelperMcpAlone => "Account connectors disabled",
                    Item::RoleLayers => "Role layers supplied",
                    Item::LibraryAccount => "Account instructions placed",
                    Item::LibraryAudience => "Library placement recorded",
                    Item::LibrarySkills => "Library skills supplied",
                    Item::LibraryHooks => "Library hooks checked",
                    Item::LibraryHidden => "Library skills hidden",
                    // A path of the person's: which program is in Settings.
                    Item::Editor => "The editor of Settings, as VISUAL",
                    Item::CopyOnSelect => copy_on_select(&item.value),
                    _ => REDACTED,
                }
                .to_owned();
                AppliedSetting { key: item.key.into(), group, value, why: item.why.into() }
            })
            .collect()
    }

    pub(crate) fn library(applied: &[Applied]) -> Vec<LibraryReceipt> {
        use luna_window::dto::LibraryReceiptKind::*;
        [Account, Role, Addition, Constraints, Skill, HiddenSkill]
            .into_iter()
            .flat_map(|kind| applied.iter().flat_map(|item| &item.library).filter(move |entry| entry.kind == kind))
            .take(128)
            .cloned()
            .collect()
    }
}

/// The words of Settings for what the start put in place. A refusal's own
/// text can name a file of the account, and stays out.
fn copy_on_select(value: &str) -> &'static str {
    match value {
        "-c tui.copy_on_select=\"always\"" => LaunchRecord::COPY_ON_SELECT_ON,
        "-c tui.copy_on_select=\"never\"" => LaunchRecord::COPY_ON_SELECT_OFF,
        v if v.contains("not written") => "Not written into the account",
        v if v.starts_with("on: ") => LaunchRecord::COPY_ON_SELECT_ON,
        v if v.starts_with("off: ") => LaunchRecord::COPY_ON_SELECT_OFF,
        _ => REDACTED,
    }
}

fn secret_env(key: &str) -> bool {
    let key = key.to_ascii_uppercase();
    key == crate::codex::hooks::HOOK_URL_ENV
        || ["TOKEN", "API_KEY", "SECRET", "PASSWORD", "CREDENTIAL", "HEADER", "AUTHORIZATION", "KEY"].iter().any(|k| key.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_display_drops_config_paths_inline_credentials_and_positional_prompts() {
        let shown = display_args(
            [
                "--settings",
                "C:/credential.json",
                "--mcp-config",
                "C:/mcp-secret.json",
                "-c",
                "mcp_servers.luna.url=\"http://127.0.0.1/hook/chat/secret\"",
                "--token=token-one",
                "--api-key",
                "--no-daemon",
                "--permission-mode",
                "acceptEdits",
                "prompt with password",
                "--",
                "--model",
            ],
            &PropertyScrub::default(),
        );
        assert_eq!(shown, " --settings [redacted] --mcp-config [redacted] -c [redacted] [redacted] [redacted] [redacted] --permission-mode acceptEdits [redacted] -- [redacted]");
    }

    #[test]
    fn exported_ledger_drops_marked_env_values_hook_secrets_and_prompt_material() {
        let env = [
            ("OPENAI_API_KEY", "abc-key".into()),
            ("LUNA_MCP_TOKEN", "hub-token".into()),
            (crate::codex::hooks::HOOK_URL_ENV, "http://127.0.0.1/hook/chat/hook-secret".into()),
        ];
        let applied = PropertyScrub::new(&env).settings(&[
            Item::LunaTools.with("abc-key hub-token hook-secret"),
            Item::Constraints.with("prompt text"),
            Item::Editor.with(r"VISUAL=C:\Users\person\hub-token.exe"),
        ]);
        assert_eq!(applied[2].value, "The editor of Settings, as VISUAL");
        assert_eq!(applied[0].value, "Luna server enabled");
        assert_eq!(applied[1].value, REDACTED);
    }

    #[test]
    fn copy_on_select_leaves_the_core_as_what_the_start_put_in_place() {
        let shown = |value: &str| {
            let applied = [Item::CopyOnSelect.with(value)];
            let record = record_launch(Provider::Claude, [""; 0], &applied, "", &PropertyScrub::default());
            (record.applied[0].value.clone(), record.copies_on_select())
        };
        for on in ["on: written into .claude.json", "on: as .claude.json has it already", "-c tui.copy_on_select=\"always\""] {
            assert_eq!(shown(on), ("On".into(), Some(true)), "{on}");
        }
        for off in ["off: written into .claude.json", "off: as .claude.json has it already", "-c tui.copy_on_select=\"never\""] {
            assert_eq!(shown(off), ("Off".into(), Some(false)), "{off}");
        }
        for not in [
            "off: not written, the account has no .claude.json yet",
            "on: not written: /accounts/one/.claude.json: denied",
            "not written: Luna's settings do not read: broken",
        ] {
            assert_eq!(shown(not), ("Not written into the account".into(), None), "{not}");
        }
        assert_eq!(shown("something else"), (REDACTED.into(), None));
        assert_eq!(record_launch(Provider::Codex, [""; 0], &[], "", &PropertyScrub::default()).copies_on_select(), None);
    }

    #[test]
    fn helper_properties_serialize_identifiers_without_credentials() {
        let env = [("CUSTOM_AUTHORIZATION", "secret-model".to_owned())];
        let url = "https://user:credential@server.test/?token=hidden";
        let mut scrub = PropertyScrub::new(&env);
        scrub.catalog.push(CatalogModel { slug: "gpt-safe".into(), id: Some("gpt-safe".into()), efforts: vec!["low".into()] });
        let record = record_launch(
            Provider::Codex,
            ["app-server", "--model", "bare-model-token", "--resume", "safe-179", "--agent", url, "--auth-token=argv-secret"],
            &[
                Item::Model.with("model secret-model of the thread"),
                Item::Model.with("model gpt-safe of the thread"),
                Item::HelperMcpAlone.with(format!("Thread config {{http_headers_helper:{url}}}")),
            ],
            "",
            &scrub,
        );
        assert_eq!(record.applied[0].value, REDACTED);
        assert_eq!(record.applied[1].value, "gpt-safe");
        assert_eq!(record.command, "codex app-server --model [redacted] --resume safe-179 --agent [redacted] [redacted]");
        let wire = serde_json::to_string(&record).unwrap();
        for forbidden in ["bare-model-token", "secret-model", "credential", "argv-secret", "http_headers_helper", "token=hidden"] {
            assert!(!wire.contains(forbidden));
        }
    }

    #[test]
    fn properties_freeze_the_catalog_alias_resolution_with_the_launch() {
        let mut scrub = PropertyScrub::default();
        let args = ["--model", "opus", "--effort", "high"];
        let applied = [Item::Model.with("--model opus"), Item::Effort.with("--effort high")];
        scrub.catalog.push(CatalogModel { slug: "opus".into(), id: Some("claude-opus-5-5".into()), efforts: vec!["high".into()] });
        let launch = record_launch(Provider::Claude, args, &applied, "", &scrub);
        scrub.catalog[0].id = None;
        let unresolved = record_launch(Provider::Claude, args, &applied, "", &scrub);
        assert_eq!(launch.command, "claude --model opus --effort high");
        assert_eq!(launch.resolved_model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(unresolved.model.as_deref(), Some("opus"));
        assert_eq!(unresolved.resolved_model, None);
    }

    #[test]
    fn properties_receipt_serializes_the_exact_validated_skill_identity() {
        use luna_window::dto::LibraryReceiptKind::Skill;
        let receipt = crate::library::receipt(Skill, "Code Review".into(), None);
        let invalid = crate::library::receipt(Skill, "sub/entry".into(), None);
        let applied = [Item::LibrarySkills.with("skill receipt").with_receipt(vec![receipt, invalid])];
        let wire = serde_json::to_value(PropertyScrub::library(&applied)).unwrap();
        assert_eq!(wire[0]["entry"]["skill"], "Code Review");
        assert_eq!(wire[0]["name"], "Code Review");
        assert!(wire[1]["entry"].is_null());
        assert_eq!(wire[1]["name"], REDACTED);
    }
}
