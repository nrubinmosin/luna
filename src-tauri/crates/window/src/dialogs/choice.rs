//! What a new chat can be started with, as plain data and the rules that make
//! it: each CLI's models, levels and modes, in the CLI's own words, and what
//! the CLI's own files set for an account and folder (the core reads that,
//! `claude_defaults` and `codex_defaults`). Luna passes a chat what the
//! person picked and nothing else (docs/adr/0048-chats-run-on-the-clis-own-settings.md),
//! so what the files set is only for show. Nothing of it is drawn here.

use crate::term::paste::Provider;
use serde::Deserialize;
use std::collections::HashMap;

/// Claude Code's standing orchestration, offered beside every model's levels.
pub const ULTRACODE: &str = "ultracode";
/// The levels of a model the list does not know.
pub const EFFORTS: [&str; 6] = ["low", "medium", "high", "xhigh", "max", ULTRACODE];
/// The levels shown for a Codex model the list does not know.
pub const CODEX_EFFORTS: [&str; 6] = ["low", "medium", "high", "xhigh", "max", "ultra"];

/// A setting's values the dialog offers, in the CLI's own words, and what
/// each means.
pub type Values = &'static [(&'static str, &'static str)];

/// Claude Code's `permissions.defaultMode`, which `--permission-mode` takes.
pub const CLAUDE_MODES: Values = &[
    ("default", "asks before edits and commands"),
    ("acceptEdits", "edits files, asks before commands"),
    ("plan", "reads and plans, changes nothing"),
    ("auto", "Claude Code reviews risky actions itself"),
    ("dontAsk", "never asks: what is not allowed already is refused"),
    ("bypassPermissions", "no permission checks"),
];
/// Codex's `approval_policy`, `approvals_reviewer` and `sandbox_mode`.
pub const CODEX_APPROVALS: Values =
    &[("on-request", "asks before anything the sandbox would block"), ("never", "never asks: what the sandbox blocks fails")];
pub const CODEX_REVIEWERS: Values =
    &[("user", "you answer what Codex asks"), ("auto_review", "a reviewer model answers, and the turn goes on")];
pub const CODEX_SANDBOXES: Values = &[
    (READ_ONLY, "commands only read the disk"),
    ("workspace-write", "commands write inside the folder and temp"),
    (FULL_ACCESS, "no sandbox at all"),
];
pub const READ_ONLY: &str = "read-only";
pub const FULL_ACCESS: &str = "danger-full-access";

/// One setting as the core read it, and where it came from.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Setting {
    pub value: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub key: Option<String>,
}

impl Setting {
    /// It has a value: an effort left to the CLI has none.
    fn is_set(&self) -> bool {
        !self.value.is_empty()
    }
}

/// `claude_defaults`' answer: None for what no file sets.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ClaudeDefaults {
    pub model: Option<Setting>,
    pub effort: Option<Setting>,
    pub permission_mode: Option<Setting>,
    /// By full id.
    pub effort_by_model: HashMap<String, Setting>,
    /// A file Luna could not read, so what it sets is not here.
    pub unread: Option<String>,
}

/// `codex_defaults`' answer, the same way.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CodexDefaults {
    pub model: Option<Setting>,
    pub effort: Option<Setting>,
    pub approval: Option<Setting>,
    pub reviewer: Option<Setting>,
    pub sandbox: Option<Setting>,
    pub own_sandbox: crate::dto::CodexOwnSandbox,
    pub unread: Option<String>,
}

impl ClaudeDefaults {
    /// The effort a chat has with none picked: the model's own where one is
    /// picked, else that of the model the files give.
    pub fn effort_on(&self, picked: Option<&str>) -> Option<&Setting> {
        picked.map_or(self.effort.as_ref(), |id| self.effort_by_model.get(id)).filter(|s| s.is_set())
    }
}

impl CodexDefaults {
    /// The same for Codex: a level a file names holds on every model, and
    /// the model's own is in `list`.
    pub fn effort_on(&self, picked: Option<&str>, list: &[CodexModel]) -> Option<Setting> {
        let said = self.effort.clone().filter(Setting::is_set);
        let Some(id) = picked else { return said };
        said.filter(|s| s.source != CODEX_ITSELF).or_else(|| {
            let own = list.iter().find(|m| m.slug == id)?.default_effort.clone()?;
            Some(Setting { value: own, source: CODEX_ITSELF.into(), key: None })
        })
    }
}

/// The source of an effort that is the model's own in Codex's catalog
/// (codex/defaults.rs `OWN`).
const CODEX_ITSELF: &str = "codex";

/// The chat would run in a Codex sandbox, which a Docker environment may not
/// have: one picked, or none picked where Codex's own is one.
pub(super) fn codex_sandbox_blocked(picked: &CodexSettings, own: crate::dto::CodexOwnSandbox) -> bool {
    match picked.sandbox.as_deref() {
        Some(sandbox) => sandbox != FULL_ACCESS,
        None => own == crate::dto::CodexOwnSandbox::Sandboxed,
    }
}

/// One of the models Claude Code lists for an account.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ClaudeModel {
    /// The family's alias, or the full id.
    pub slug: String,
    pub model_id: Option<String>,
    pub display_name: String,
    pub default_effort: Option<String>,
    /// Empty for a model that takes no effort.
    pub efforts: Vec<String>,
    pub effort_hints: HashMap<String, String>,
    /// Listed under "More…" (`MORE`): not a family's main model.
    pub more: bool,
}

impl ClaudeModel {
    /// What `--model` is given: the full id, or the alias where Claude Code
    /// does not say it.
    pub fn id(&self) -> &str {
        self.model_id.as_deref().unwrap_or(&self.slug)
    }

    /// `name`, from a settings file or a pick, is this model.
    pub fn is(&self, name: &str) -> bool {
        self.id() == name || self.slug == name
    }
}

/// One of the models Codex lists for an account.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CodexModel {
    pub slug: String,
    pub display_name: String,
    pub default_effort: Option<String>,
    pub efforts: Vec<String>,
    pub effort_hints: HashMap<String, String>,
}

/// The heading the older Claude models are listed under, after the main ones.
pub const MORE: &str = "More…";
/// What the line that passes no model reads as where no file names one: the
/// CLI's own default, with its name once the CLI has said it.
pub const DEFAULT: &str = "Default";
/// And what a setting reads as where a file did not read, which may set it.
pub const NOT_KNOWN: &str = "not known";

/// One line of a model drop-down: what picking it passes (None: nothing, the
/// CLI goes by its settings), what it reads, and the heading it is listed
/// under, if any.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelEntry {
    pub value: Option<String>,
    pub label: String,
    pub group: Option<&'static str>,
}

/// A model drop-down's lines: first the one that passes nothing, named by
/// the model the files give (`said`) in their own words, or `unset`; then
/// the CLI's list in its order, each passed by its full id; then the picked
/// one the list does not know.
fn model_entries(said: Option<&Setting>, unset: &str, listed: Vec<ModelEntry>, picked: Option<&str>) -> Vec<ModelEntry> {
    let own = said.map_or_else(|| unset.to_owned(), |s| format!("{} · as set", s.value));
    let mut out = vec![ModelEntry { value: None, label: own, group: None }];
    let unlisted = picked.filter(|p| !listed.iter().any(|e| e.value.as_deref() == Some(*p)));
    let at = listed.iter().position(|e| e.group.is_some()).unwrap_or(listed.len());
    let (main, more) = listed.split_at(at);
    out.extend_from_slice(main);
    out.extend(unlisted.map(|p| ModelEntry { value: Some(p.to_owned()), label: p.to_owned(), group: None }));
    out.extend_from_slice(more);
    out
}

/// The Claude models' drop-down: the main models, then the rest under
/// "More…".
pub fn claude_model_entries(list: &[ClaudeModel], picked: Option<&str>, said: Option<&Setting>, unset: &str) -> Vec<ModelEntry> {
    let entry =
        |m: &ClaudeModel| ModelEntry { value: Some(m.id().to_owned()), label: m.display_name.clone(), group: m.more.then_some(MORE) };
    let listed = list.iter().filter(|m| !m.more).chain(list.iter().filter(|m| m.more)).map(entry).collect();
    model_entries(said, unset, listed, picked)
}

pub fn codex_model_entries(list: &[CodexModel], picked: Option<&str>, said: Option<&Setting>, unset: &str) -> Vec<ModelEntry> {
    let entry = |m: &CodexModel| ModelEntry { value: Some(m.slug.clone()), label: m.display_name.clone(), group: None };
    model_entries(said, unset, list.iter().map(entry).collect(), picked)
}

/// Which file a setting came from, as a person reads it.
pub fn source(provider: Provider, source: &str) -> String {
    match (provider, source) {
        (Provider::Claude, "account") => "the account's settings.json",
        (Provider::Claude, "project") => "the project's .claude/settings.json",
        (Provider::Claude, "project-local") => "the project's .claude/settings.local.json",
        (Provider::Claude, "managed") => "the machine-wide managed settings",
        (Provider::Claude, "model") => "the model's own default in Claude Code's catalog",
        (Provider::Codex, "account") => "the account's config.toml",
        (Provider::Codex, "project") => "the project's .codex/config.toml",
        (Provider::Codex, "system") => "the machine-wide config.toml",
        (Provider::Codex, "managed") => "the machine-wide managed config",
        (Provider::Codex, CODEX_ITSELF) => "the model's own default in Codex's catalog",
        (_, other) => other,
    }
    .to_owned()
}

/// Where a setting the files give is from, said under its control. A value
/// the control does not offer is said too, as nothing shows it chosen.
pub fn said_line(provider: Provider, s: &Setting, offered: bool) -> String {
    let from = format!("from {}", source(provider, &s.source));
    match (&s.key, offered) {
        (Some(key), true) => format!("{from}, {key}"),
        (Some(key), false) => format!("{key} = {}, {from}", s.value),
        (None, true) => from,
        (None, false) => format!("{}, {from}", s.value),
    }
}

/// A chat's settings, the Claude Code way: what the person picked, in the
/// words `--model`, `--effort` and `--permission-mode` take. None, and an
/// empty effort, are not picked: the chat starts with no flag for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClaudeSettings {
    pub model: Option<String>,
    pub effort: String,
    pub perm: Option<String>,
}

/// And the Codex way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodexSettings {
    pub model: Option<String>,
    pub effort: String,
    pub approval: Option<String>,
    pub reviewer: Option<String>,
    pub sandbox: Option<String>,
    /// `network.enabled` with the `read-only` sandbox.
    pub network: bool,
}

/// The levels to offer on `model`, what the chat runs on as it is named: what
/// the account's list says of it, with ultracode, none for one that takes no
/// effort. Every level for one it does not know, and for an alias: which
/// model that is, the CLI the chat runs on says, not the list. Only an offer:
/// a level picked is passed as it is, whatever model it is on.
pub fn efforts_for(model: Option<&str>, list: &[ClaudeModel]) -> Vec<String> {
    match model.filter(|m| m.starts_with("claude-")).and_then(|id| list.iter().find(|m| m.id() == id)) {
        None => EFFORTS.iter().map(|e| (*e).to_owned()).collect(),
        Some(m) if m.efforts.is_empty() => Vec::new(),
        Some(m) => m.efforts.iter().cloned().chain(std::iter::once(ULTRACODE.to_owned())).collect(),
    }
}

/// An account's settings of one CLI or the other.
#[derive(Clone, Debug, PartialEq)]
pub enum Settings {
    Claude(ClaudeSettings),
    Codex(CodexSettings),
}

impl Settings {
    /// Nothing picked: the chat runs on what its CLI's files say.
    pub fn none(provider: Provider) -> Settings {
        match provider {
            Provider::Claude => Settings::Claude(ClaudeSettings::default()),
            Provider::Codex => Settings::Codex(CodexSettings::default()),
        }
    }
}

#[cfg(test)]
use crate::state::same_path;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::CodexOwnSandbox;
    use serde_json::json;

    fn model(id: &str, name: &str, efforts: &[&str], more: bool) -> ClaudeModel {
        ClaudeModel {
            slug: if more { id.into() } else { name.split(' ').next().unwrap().to_lowercase() },
            model_id: Some(id.into()),
            display_name: name.into(),
            efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
            more,
            ..ClaudeModel::default()
        }
    }

    fn set(value: &str, source: &str) -> Setting {
        Setting { value: value.into(), source: source.into(), key: None }
    }

    fn lines(e: &[ModelEntry]) -> Vec<(Option<&str>, &str, Option<&str>)> {
        e.iter().map(|e| (e.value.as_deref(), e.label.as_str(), e.group)).collect()
    }

    /// The first line passes nothing and reads as the files have it; the
    /// others pass a full id, the older ones under "More…".
    #[test]
    fn claude_models_are_passed_by_full_id_and_the_files_own_is_first() {
        let list = [
            model("claude-opus-5-6", "Opus 5.6", &["high"], false),
            model("claude-opus-4-7", "Opus 4.7", &[], true),
            model("claude-sonnet-5-6", "Sonnet 5.6", &[], false),
        ];
        let opus = (Some("claude-opus-5-6"), "Opus 5.6", None);
        let sonnet = (Some("claude-sonnet-5-6"), "Sonnet 5.6", None);
        let older = (Some("claude-opus-4-7"), "Opus 4.7", Some(MORE));
        assert_eq!(lines(&claude_model_entries(&list, None, None, DEFAULT)), [(None, "Default", None), opus, sonnet, older]);
        // An alias a file names stays an alias.
        let said = set("opus", "account");
        assert_eq!(lines(&claude_model_entries(&list, None, Some(&said), DEFAULT))[0], (None, "opus · as set", None));
        // One picked that the list does not know keeps a line, outside "More…".
        let e = claude_model_entries(&list, Some("claude-opus-4-1"), Some(&said), DEFAULT);
        assert_eq!(lines(&e)[3..], [(Some("claude-opus-4-1"), "claude-opus-4-1", None), older]);
        // Before the list has come there is no model to name.
        assert_eq!(lines(&claude_model_entries(&[], None, None, DEFAULT)), [(None, "Default", None)]);
    }

    #[test]
    fn codex_models_are_in_codexs_order() {
        let m = |slug: &str| CodexModel { slug: slug.into(), display_name: slug.to_uppercase(), ..CodexModel::default() };
        let list = [m("gpt-6"), m("gpt-6-mini")];
        let listed = [(Some("gpt-6"), "GPT-6", None), (Some("gpt-6-mini"), "GPT-6-MINI", None)];
        let e = codex_model_entries(&list, None, Some(&set("gpt-x", "account")), DEFAULT);
        assert_eq!(lines(&e), [(None, "gpt-x · as set", None), listed[0], listed[1]]);
        let e = codex_model_entries(&list, Some("gpt-y"), None, DEFAULT);
        assert_eq!(lines(&e), [(None, "Default", None), listed[0], listed[1], (Some("gpt-y"), "gpt-y", None)]);
    }

    #[test]
    fn a_full_ids_levels_are_the_lists_and_an_aliass_are_all() {
        let id = "claude-opus-4-7";
        assert_eq!(efforts_for(Some(id), &[model(id, "Opus 4.7", &["low", "high"], true)]), ["low", "high", "ultracode"]);
        assert!(efforts_for(Some(id), &[model(id, "Opus 4.7", &[], true)]).is_empty(), "one that takes none");
        assert_eq!(efforts_for(Some(id), &[]), EFFORTS, "one the list does not know");
        assert_eq!(efforts_for(Some("opus"), &[model(id, "Opus 4.7", &["low"], false)]), EFFORTS);
        assert_eq!(efforts_for(None, &[]), EFFORTS, "none set");
    }

    /// An effort nobody picked is the model's: the one picked here, else the
    /// one the files give; and none where the core names none.
    #[test]
    fn the_effort_shown_is_the_models() {
        let dto: ClaudeDefaults = serde_json::from_value(json!({
            "model": { "value": "claude-opus-4-7", "source": "account" },
            "effort": { "value": "low", "source": "account", "key": "effortLevel" },
            "permissionMode": null,
            "effortByModel": { "claude-opus-4-7": { "value": "low", "source": "account" }, "claude-sonnet-5-6": { "value": "", "source": "cli" } },
        }))
        .unwrap();
        let level = |picked| dto.effort_on(picked).map(|s| s.value.as_str());
        assert_eq!((level(None), level(Some("claude-opus-4-7")), level(Some("claude-sonnet-5-6"))), (Some("low"), Some("low"), None));
        assert_eq!(level(Some("claude-new-1")), None);
        assert_eq!(said_line(Provider::Claude, dto.effort.as_ref().unwrap(), true), "from the account's settings.json, effortLevel");

        let list = [CodexModel { slug: "gpt-6".into(), default_effort: Some("medium".into()), ..CodexModel::default() }];
        let codex =
            |effort: serde_json::Value| CodexDefaults { effort: serde_json::from_value(effort).unwrap(), ..CodexDefaults::default() };
        let own = codex(json!({ "value": "", "source": "codex" }));
        assert_eq!(own.effort_on(None, &list), None);
        assert_eq!(own.effort_on(Some("gpt-6"), &list), Some(set("medium", "codex")));
        assert_eq!(own.effort_on(Some("gpt-x"), &list), None);
        // A level config.toml names holds on whichever model is picked.
        let named = codex(json!({ "value": "high", "source": "account" }));
        assert_eq!(named.effort_on(Some("gpt-6"), &list), Some(set("high", "account")));
    }

    /// A value the dialog has no radio for is shown as the file spells it,
    /// under its own key where that is another.
    #[test]
    fn a_setting_is_said_with_its_file_and_its_own_word() {
        assert_eq!(said_line(Provider::Codex, &set("never", "account"), true), "from the account's config.toml");
        assert_eq!(said_line(Provider::Codex, &set("granular", "project"), false), "granular, from the project's .codex/config.toml");
        let profile = Setting { key: Some("default_permissions".into()), ..set("locked-down", "managed") };
        assert_eq!(said_line(Provider::Codex, &profile, false), "default_permissions = locked-down, from the machine-wide managed config");
        assert_eq!(
            said_line(Provider::Claude, &set("turbo", "project-local"), false),
            "turbo, from the project's .claude/settings.local.json"
        );
    }

    #[test]
    fn a_sandbox_is_blocked_whether_picked_or_codexs_own() {
        let picked = |s: Option<&str>| CodexSettings { sandbox: s.map(str::to_owned), ..CodexSettings::default() };
        for own in [CodexOwnSandbox::Sandboxed, CodexOwnSandbox::Unknown, CodexOwnSandbox::FullAccess] {
            assert!(codex_sandbox_blocked(&picked(Some(READ_ONLY)), own) && codex_sandbox_blocked(&picked(Some("workspace-write")), own));
            assert!(!codex_sandbox_blocked(&picked(Some(FULL_ACCESS)), own));
            assert_eq!(codex_sandbox_blocked(&picked(None), own), own == CodexOwnSandbox::Sandboxed);
        }
    }

    #[test]
    fn paths_compare_by_either_slash_and_case() {
        assert!(!same_path("C:\\repo", "C:\\repo2"));
        if cfg!(windows) {
            assert!(same_path("C:\\Repo\\", "c:/repo"));
        } else {
            assert!(same_path("/home/a/Work/", "/home/a/Work"));
            assert!(!same_path("/home/a/Work", "/home/a/work"), "two folders off Windows");
        }
    }
}
