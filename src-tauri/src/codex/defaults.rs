//! What Codex's own `config.toml` layers say of a session's model, effort,
//! approval and sandbox: its system one first (`config::system_layer`), then
//! the account's, the project's `.codex/config.toml` layers, and the managed
//! ones over them.
//!
//! For a chat that is only for show (`codex_defaults`): each setting as the
//! last layer Codex trusts has it (codex/trust.rs `Decisions`), in Codex's
//! words, or nothing. Luna passes a chat what the person named and leaves the
//! rest to Codex, which reads the same files. The Docker preflight also
//! reads these layers to establish whether Codex explicitly selects full
//! access.
//!
//! A helper that names no mode uses Codex's own where a layer names one
//! (docs/adr/0046-authority-is-one-bit.md). Otherwise it gets Codex's own
//! Auto (`HELPER_APPROVAL`, `HELPER_SANDBOX`). A layer that will not read or
//! parse, or one naming a mode Luna does not know (Codex's retired `untrusted`
//! among them), in any layer Codex might read, trusted or not, makes it
//! `on-request` and `read-only` (`modeFrom: closed`), passed explicitly. A
//! session is also not started where the account's own `approval_policy` is
//! `untrusted`, which Codex refuses whatever flag Luna passes
//! (`refuses_untrusted`).
//!
//! One thing is read out of the layers' modes: whether a session on them would
//! run unrestricted (`reach`, agents/authority.rs).

use super::config;
use super::environment::Sandbox;
use super::launch::{AUTO_REVIEW, READ_ONLY_NET};
use super::models::CodexModel;
use serde::Serialize;

use crate::boundary::{AbsPath, AccountPath, OrEmpty};

/// One resolved value and the file it came from, so the dialog can say why it
/// is showing what it is showing.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub value: String,
    /// `system` | `account` | `project` | `managed`; for an effort also
    /// `codex`, the level of the model's own in Codex's catalog, or none.
    pub source: String,
    /// The key it was read from where that is not the field's plain one: a
    /// sandbox's `default_permissions`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<&'static str>,
}

impl Setting {
    fn new(value: impl Into<String>, source: &str) -> Setting {
        Setting { value: value.into(), source: source.to_owned(), key: None }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CodexDefaults {
    /// This and the modes: None where no layer sets it.
    pub model: Option<Setting>,
    /// Empty where neither the files nor the model's entry say one: Codex picks.
    pub effort: Setting,
    pub approval: Option<Setting>,
    pub reviewer: Option<Setting>,
    pub sandbox: Option<Setting>,
    /// What the layers add to the `workspace-write` sandbox, whichever of
    /// them or whoever picks it.
    pub workspace_write: WorkspaceWrite,
    /// A layer Luna could not read, so what it sets is not here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread: Option<String>,
    pub own_sandbox: Sandbox,
    /// A command rule of a layer Codex goes by lets something go unasked and
    /// outside the sandbox, or may (codex/rules.rs).
    pub allow_rules: bool,
    /// Codex has no decision on the folder. It asks in the chat, and a yes
    /// there brings in the project's config and rules, which are not here.
    pub trust_open: bool,
}

/// `[sandbox_workspace_write]`, as far as it lets a chat's commands go
/// further. Codex holds to it under `--sandbox workspace-write` too, and not
/// under its `:workspace` profile (docs/cli-compatibility.md).
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceWrite {
    /// How many folders `writable_roots` names.
    pub folders: usize,
    /// `network_access`.
    pub network: bool,
}

/// Inside Luna, an approval or a sandbox left to Codex: no flag goes for it.
/// Never shown: a session is said to have none set.
pub(crate) const OWN: &str = "codex";

/// What a helper's approval and sandbox are where Luna cannot read the files,
/// and a chat's saved with a word that is no Codex setting: Codex asks before anything the sandbox would block, and the sandbox writes
/// nothing. Passed explicitly.
pub(crate) const CLOSED_APPROVAL: &str = "on-request";
pub(crate) const CLOSED_SANDBOX: &str = "read-only";

/// What a helper starts in where neither its spawn nor a layer names a mode:
/// Codex's own Auto, its approvals put to a person (`HELPER_REVIEWER`) and so
/// to its caller, all passed explicitly.
pub(crate) const HELPER_APPROVAL: &str = "on-request";
pub(crate) const HELPER_SANDBOX: &str = "workspace-write";
pub(crate) const HELPER_REVIEWER: &str = "user";

/// What a session runs in when nothing holds it: no sandbox is around it.
/// The approval beside it changes little: under `on-request` Codex runs any
/// command it does not take for dangerous without asking there (0.171.0,
/// core/src/exec_policy.rs).
pub(crate) const NEVER: &str = "never";
pub(crate) const FULL_ACCESS: &str = "danger-full-access";

/// What the layers come to for a helper that names no mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// A layer sets one: Codex's own.
    Own,
    /// One will not read, or sets what Luna does not know.
    Closed,
    /// None sets any.
    Unset,
}

impl Mode {
    pub(crate) fn source(self) -> &'static str {
        match self {
            Self::Own => "cli",
            Self::Closed => "closed",
            Self::Unset => "luna",
        }
    }
}

const SANDBOXES: [&str; 3] = ["read-only", "workspace-write", "danger-full-access"];

/// Codex's built-in permission profiles (0.169.0, protocol/src/models.rs
/// `BUILT_IN_PERMISSION_PROFILE_*`); any other name is a profile of the
/// config's own.
const BUILT_IN_PROFILES: [&str; 3] = [":read-only", ":workspace", ":danger-full-access"];

/// The levels are per model and come off the CLI's model list, so any plain
/// word passes.
fn effort_level(raw: &str) -> Option<String> {
    let v = raw.trim().to_lowercase();
    (!v.is_empty() && v.chars().all(|c| c.is_ascii_lowercase())).then_some(v)
}

/// An `approval_policy` Codex 0.169.0 runs: `on-request` (and its alias
/// `on-failure`), `never`, or a `{ granular = … }` table with the fields
/// `GranularApprovalConfig` takes — `sandbox_approval`, `rules` and
/// `mcp_elicitations` required, `skill_approval` and `request_permissions`
/// optional, all booleans. Not `untrusted`, which it refuses.
fn approval_known(item: &toml_edit::Item) -> bool {
    if let Some(s) = item.as_str() {
        return matches!(s.trim().to_lowercase().as_str(), "on-request" | "on-failure" | "never");
    }
    let Some(table) = item.as_table_like() else { return false };
    let Some(granular) = table.get("granular").and_then(|g| g.as_table_like()).filter(|_| table.len() == 1) else { return false };
    let flag = |k: &str, required: bool| match granular.get(k) {
        Some(v) => v.as_bool().is_some(),
        None => !required,
    };
    flag("sandbox_approval", true)
        && flag("rules", true)
        && flag("mcp_elicitations", true)
        && flag("skill_approval", false)
        && flag("request_permissions", false)
}

fn sandbox_known(item: &toml_edit::Item) -> bool {
    item.as_str().is_some_and(|v| SANDBOXES.contains(&v.trim().to_lowercase().as_str()))
}

/// Codex 0.171.0 and 0.179.0 list these three spellings in ApprovalsReviewer,
/// the last an older one for the second.
const REVIEWERS: [&str; 3] = [HELPER_REVIEWER, "auto_review", "guardian_subagent"];

fn reviewer_known(item: &toml_edit::Item) -> bool {
    item.as_str().is_some_and(|v| REVIEWERS.contains(&v))
}

/// A `default_permissions`: a built-in profile Codex has, or a name of the
/// config's own.
fn permissions_known(item: &toml_edit::Item) -> bool {
    item.as_str().map(str::trim).is_some_and(|n| !n.is_empty() && (!n.starts_with(':') || BUILT_IN_PROFILES.contains(&n)))
}

/// Whether a layer names a mode Luna does not know.
fn says_unknown(doc: &toml_edit::DocumentMut) -> bool {
    doc.get("approval_policy").is_some_and(|i| !approval_known(i))
        || doc.get("sandbox_mode").is_some_and(|i| !sandbox_known(i))
        || doc.get("approvals_reviewer").is_some_and(|i| !reviewer_known(i))
        || doc.get("default_permissions").is_some_and(|i| !permissions_known(i))
}

/// How one key bears on whether a session runs unrestricted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bears {
    /// `never`, or `danger-full-access`.
    Open,
    Held,
    /// A file that will not read, or a value Luna does not know.
    Unknown,
}

/// One key as said somewhere: in Codex's words, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Word {
    bears: Bears,
    said: String,
    from: String,
}

/// The most of a config's own word that goes into a message: a project's
/// config is any folder's file.
const WORD_MAX: usize = 64;

impl Word {
    fn named(key: &str, value: &str, from: &str) -> Word {
        let bears = if value == NEVER || value == FULL_ACCESS { Bears::Open } else { Bears::Held };
        Word { bears, said: format!("{key} {value}"), from: from.to_owned() }
    }

    fn unread(file: &std::path::Path) -> Word {
        Word { bears: Bears::Unknown, said: "a config Luna cannot read".into(), from: file.display().to_string() }
    }

    fn of(key: &str, item: &toml_edit::Item, known: bool, file: &std::path::Path) -> Word {
        let from = file.display().to_string();
        let value = item.as_str().map(|v| v.trim().to_lowercase());
        let bears = match value.as_deref() {
            Some(NEVER | FULL_ACCESS | ":danger-full-access") => Bears::Open,
            // A profile of the config's own may allow anything.
            Some(name) if key == "default_permissions" && !BUILT_IN_PROFILES.contains(&name) => Bears::Unknown,
            _ if known => Bears::Held,
            _ => Bears::Unknown,
        };
        let value = value.unwrap_or_else(|| "of a form of its own".into());
        let value: String = value.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(WORD_MAX).collect();
        Word { bears, said: format!("{key} {value}"), from }
    }
}

/// What a session's approval and sandbox may come to, each as every place that
/// may have the last word on it says: more than one where Luna cannot tell
/// which Codex goes by.
#[derive(Debug)]
pub(crate) struct Reach {
    approval: Vec<Word>,
    sandbox: Vec<Word>,
}

impl Reach {
    /// It may run unrestricted: nothing Luna read puts it in a sandbox. The
    /// approval has no say (`FULL_ACCESS`).
    pub(crate) fn may_be_unrestricted(&self) -> bool {
        self.sandbox.iter().any(|w| w.bears != Bears::Held)
    }

    /// It does: whatever has the last word says so.
    pub(crate) fn is_unrestricted(&self) -> bool {
        self.sandbox.iter().all(|w| w.bears == Bears::Open)
    }

    /// The approval and the sandbox in Codex's own words, and where each came
    /// from: the word that bears most on it, where there are several.
    pub(crate) fn words(&self) -> (String, String) {
        let one = |words: &[Word]| {
            let rank = |w: &&Word| match w.bears {
                Bears::Held => 0,
                Bears::Unknown => 1,
                Bears::Open => 2,
            };
            words.iter().max_by_key(rank).cloned().unwrap_or_else(|| Word::named("approval_policy", HELPER_APPROVAL, "Codex's default"))
        };
        let (approval, sandbox) = (one(&self.approval), one(&self.sandbox));
        let from = if approval.from == sandbox.from {
            approval.from
        } else {
            format!("{} from {}; {} from {}", approval.said, approval.from, sandbox.said, sandbox.from)
        };
        (format!("{}, {}", approval.said, sandbox.said), from)
    }
}

/// What a session of this account in this folder may run as, with `approval`
/// and `sandbox` as Luna passes them (None or `OWN`: left to the config).
/// The layers rank as Codex has them: the last it trusts wins, a layer Luna
/// takes for untrusted may be read all the same, what Luna passes beats them,
/// and a managed layer beats that. Of `sandbox_mode` and `default_permissions`
/// in one layer the second wins (0.169.0).
pub(crate) fn reach(account_path: &str, folder: &str, trust_key: Option<&str>, approval: Option<&str>, sandbox: Option<&str>) -> Reach {
    const BY_DEFAULT: &str = "Codex's own default";
    const PASSED: &str = "named in the spawn";
    let mut out = Reach {
        approval: vec![Word::named("approval_policy", "on-request", BY_DEFAULT)],
        sandbox: vec![Word::named("sandbox_mode", "read-only", BY_DEFAULT)],
    };
    let take = |out: &mut Reach, file: &std::path::Path, certain: bool| {
        let (approval, sandbox) = match config::read(file) {
            Ok(doc) => {
                let word = |key: &str, known: fn(&toml_edit::Item) -> bool| doc.get(key).map(|i| Word::of(key, i, known(i), file));
                (
                    word("approval_policy", approval_known),
                    word("default_permissions", permissions_known).or_else(|| word("sandbox_mode", sandbox_known)),
                )
            }
            Err(_) => (Some(Word::unread(file)), Some(Word::unread(file))),
        };
        for (words, said) in [(&mut out.approval, approval), (&mut out.sandbox, sandbox)] {
            let Some(said) = said else { continue };
            if certain && said.bears != Bears::Unknown {
                words.clear();
            }
            words.push(said);
        }
    };
    if !account_path.is_empty() {
        take(&mut out, &config::system_layer(), true);
        match config::account_file(account_path) {
            Ok(file) => take(&mut out, &file, true),
            Err(_) => {
                out.approval.push(Word::unread(std::path::Path::new(account_path)));
                out.sandbox.push(Word::unread(std::path::Path::new(account_path)));
            }
        }
        if !folder.is_empty() {
            match config::project_root_and_layers(account_path, folder) {
                Ok((root, layers)) => {
                    let trust = super::trust::Decisions::of(account_path, folder, trust_key);
                    let root = root.to_string_lossy().into_owned();
                    for file in layers {
                        let trusted = trust.layer_trusted(&config::layer_dir(&file), &root, folder);
                        take(&mut out, &file, trusted);
                    }
                }
                Err(_) => {
                    out.approval.push(Word::unread(std::path::Path::new(folder)));
                    out.sandbox.push(Word::unread(std::path::Path::new(folder)));
                }
            }
        }
    }
    if let Some(approval) = approval.filter(|a| *a != OWN) {
        out.approval = vec![Word::named("approval_policy", approval, PASSED)];
    }
    if let Some(sandbox) = sandbox.filter(|s| *s != OWN) {
        out.sandbox = vec![Word::named("sandbox_mode", sandbox, PASSED)];
    }
    if !account_path.is_empty() {
        for file in config::managed_layers() {
            take(&mut out, &file, true);
        }
    }
    out
}

/// What the files say: the settings of the layers Codex trusts, and whether
/// any layer Codex might read could not be read (`unread`, the first) or
/// names a mode Luna does not know.
#[derive(Default)]
struct Said {
    model: Option<Setting>,
    effort: Option<Setting>,
    approval: Option<Setting>,
    reviewer: Option<Setting>,
    /// `sandbox_mode`, or the `default_permissions` that goes over it.
    sandbox_word: Option<Setting>,
    workspace_write: WorkspaceWrite,
    unread: Option<String>,
    closed: bool,
    mode_set: bool,
    sandbox: Sandbox,
    sandbox_uncertain: bool,
}

impl Said {
    fn mode(&self) -> Mode {
        if self.closed {
            Mode::Closed
        } else if self.mode_set {
            Mode::Own
        } else {
            Mode::Unset
        }
    }

    fn cannot_read(&mut self, file: &std::path::Path) {
        self.closed = true;
        self.unread.get_or_insert_with(|| file.display().to_string());
    }

    /// The modes `doc`, a layer Codex goes by, sets over those before it.
    fn take_modes(&mut self, source: &str, doc: &toml_edit::DocumentMut) {
        let word = |key: &str| doc.get(key).map(|item| Setting::new(mode_word(item), source));
        self.approval = word("approval_policy").or(self.approval.take());
        self.reviewer = word("approvals_reviewer").or(self.reviewer.take());
        let named = word("default_permissions").map(|s| Setting { key: Some("default_permissions"), ..s });
        self.sandbox_word = named.or_else(|| word("sandbox_mode")).or(self.sandbox_word.take());
        // Codex lays the layers' tables over each other key by key.
        let adds = |key: &str| doc.get("sandbox_workspace_write")?.as_table_like()?.get(key);
        if let Some(roots) = adds("writable_roots").and_then(|roots| roots.as_array()) {
            self.workspace_write.folders = roots.len();
        }
        if let Some(network) = adds("network_access").and_then(|on| on.as_bool()) {
            self.workspace_write.network = network;
        }
    }
}

/// A mode as a config has it, for a person and an agent to read: its text, a
/// table by the key it is given under (`granular`).
fn mode_word(item: &toml_edit::Item) -> String {
    let table = || item.as_table_like().and_then(|t| t.iter().next().map(|(key, _)| key.to_owned()));
    let word = item.as_str().map(|v| v.trim().to_owned()).or_else(table).unwrap_or_default();
    let word: String = word.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(WORD_MAX).collect();
    if word.is_empty() {
        "a value of another form".into()
    } else {
        word
    }
}

fn take(source: &str, doc: &toml_edit::DocumentMut, key: &str) -> Option<Setting> {
    config::string_at(doc, key).map(|value| Setting::new(value, source))
}

/// Async and off to a blocking thread: with no catalog on disk the model
/// list comes from the CLI, which takes seconds.
///
/// That CLI runs with `CODEX_HOME` set to the account (`codex_models`), and
/// a folder's `.codex/config.toml` layers are read: both paths are checked
/// (boundary.rs). Either may be empty: no account says nothing without
/// reading or running anything, and no folder leaves the project's files out.
pub async fn codex_defaults(
    account_path: OrEmpty<AccountPath>,
    folder: OrEmpty<AbsPath>,
    trust_folder: Option<luna_window::dto::ProjectTrust>,
) -> CodexDefaults {
    let (account_path, folder) = (account_path.into_string(), folder.into_string());
    crate::runtime::spawn_blocking(move || {
        let models = if account_path.is_empty() { vec![] } else { super::models::models_for(&account_path) };
        for_chat(&account_path, &folder, trust_folder.as_ref(), &models)
    })
    .await
    .unwrap_or_else(|_| settle(Said { closed: true, ..Default::default() }, &[]))
}

/// What a chat started now with `grant`, the project trusted for it in the
/// dialog, would go by: the layers its launch has Codex trust, or that the
/// files do.
fn for_chat(account_path: &str, folder: &str, grant: Option<&luna_window::dto::ProjectTrust>, models: &[CodexModel]) -> CodexDefaults {
    let key = grant.and_then(|grant| super::trust::granted_key(grant, folder)).or_else(|| super::trust::trusted_root_key(folder));
    let mut defaults = settle(read(account_path, folder, key.as_deref()), models);
    if super::environment::needs_preflight() && !account_path.is_empty() {
        defaults.own_sandbox = configured_sandbox(account_path, folder, key.as_deref());
    }
    (defaults.allow_rules, defaults.trust_open) = rules_and_trust(account_path, folder, key.as_deref());
    defaults
}

/// `allow_rules` and `trust_open`. Codex reads the rules beside the config of
/// its system layer and the account's, and of the project layers it trusts,
/// whether or not a config is there (0.180.0, core/src/exec_policy.rs
/// `policy_files`).
fn rules_and_trust(account_path: &str, folder: &str, trust_key: Option<&str>) -> (bool, bool) {
    let Ok(account_file) = config::account_file(account_path) else { return (true, false) };
    let mut files = vec![config::system_layer(), account_file];
    let (mut unknown, mut open) = (false, false);
    if !folder.is_empty() {
        let trust = super::trust::Decisions::of(account_path, folder, trust_key);
        let project = config::project_root_and_layers(account_path, folder);
        unknown = project.is_err();
        let (root, layers) = project.unwrap_or_else(|_| (folder.into(), Vec::new()));
        let root = root.to_string_lossy();
        open = trust.layer_decision(folder, &root, folder).is_none();
        files.extend(layers.into_iter().filter(|file| trust.layer_trusted(&config::layer_dir(file), &root, folder)));
    }
    let allows = |file: &std::path::PathBuf| super::rules::may_allow(&file.with_file_name("rules"));
    (unknown || files.iter().any(allows), open)
}

fn settle(said: Said, models: &[CodexModel]) -> CodexDefaults {
    let model = said.model.filter(|s| !s.value.trim().is_empty());
    let own_level = model
        .as_ref()
        .and_then(|m| models.iter().find(|l| l.slug == m.value))
        .and_then(|m| m.default_effort.as_deref())
        .and_then(effort_level);
    let effort = said.effort.and_then(|s| effort_level(&s.value).map(|value| Setting { value, ..s }));
    CodexDefaults {
        effort: effort.unwrap_or_else(|| Setting::new(own_level.unwrap_or_default(), OWN)),
        model,
        approval: said.approval,
        reviewer: said.reviewer,
        sandbox: said.sandbox_word,
        workspace_write: said.workspace_write,
        unread: said.unread,
        own_sandbox: Sandbox::Unknown,
        allow_rules: true,
        trust_open: false,
    }
}

/// What the layers say for a run of the account in `folder`: a chat's, or a
/// run whose folder Luna explicitly trusts (`trust_key`).
/// Every layer is looked at for what Luna cannot read; the settings are taken
/// only from those Codex trusts (codex/trust.rs `Decisions`).
fn read(account_path: &str, folder: &str, trust_key: Option<&str>) -> Said {
    read_with_managed(account_path, folder, trust_key, config::managed_layers())
}

fn read_with_managed(account_path: &str, folder: &str, trust_key: Option<&str>, managed: Vec<std::path::PathBuf>) -> Said {
    let mut out = Said { sandbox: Sandbox::Sandboxed, ..Default::default() };
    if account_path.is_empty() {
        return out;
    }
    let Ok(account_file) = config::account_file(account_path) else { return out };
    let mut layers_unknown = false;
    let mut files = vec![("system", config::system_layer(), Some(true)), ("account", account_file, Some(true))];
    if !folder.is_empty() {
        match config::project_root_and_layers(account_path, folder) {
            Ok((root, layers)) => {
                let trust = super::trust::Decisions::of(account_path, folder, trust_key);
                let root = root.to_string_lossy().into_owned();
                for file in layers {
                    let dir = config::layer_dir(&file);
                    let trusted = trust.layer_decision(&dir, &root, folder);
                    files.push(("project", file, trusted));
                }
            }
            Err(_) => layers_unknown = true,
        }
    }
    // Managed layers rank above -c. A managed approval policy alone must
    // keep a helper from a reviewer the administrator did not name.
    files.extend(managed.into_iter().map(|path| ("managed", path, Some(true))));
    for (source, file, trusted) in files {
        match config::read(&file) {
            Ok(doc) => {
                out.closed |= says_unknown(&doc);
                out.mode_set |= ["approval_policy", "sandbox_mode", "approvals_reviewer", "default_permissions"]
                    .iter()
                    .any(|key| doc.contains_key(key));
                let sandbox = doc
                    .get("default_permissions")
                    .map(|v| match v.as_str() {
                        Some(":danger-full-access") => Sandbox::FullAccess,
                        Some(":read-only" | ":workspace") => Sandbox::Sandboxed,
                        _ => Sandbox::Unknown,
                    })
                    .or_else(|| {
                        doc.get("sandbox_mode").map(|v| match v.as_str() {
                            Some("danger-full-access") => Sandbox::FullAccess,
                            Some("read-only" | "workspace-write") => Sandbox::Sandboxed,
                            _ => Sandbox::Unknown,
                        })
                    });
                // A higher layer can switch selectors. In one layer the
                // named permission profile wins (Codex 0.179).
                if let Some(sandbox) = sandbox {
                    if trusted == Some(true) {
                        out.sandbox = sandbox;
                    } else if trusted.is_none() {
                        // The TUI may ask to trust this project before opening.
                        out.sandbox_uncertain = true;
                    }
                }
                if trusted != Some(false) {
                    out.sandbox_uncertain |= doc.get("profile").is_some()
                        || doc.get("config_server").is_some()
                        || doc.get("cli_auth_credentials_store").is_some_and(|v| v.as_str() != Some("file"));
                }
                // Codex also turns the legacy managed sandbox mode into
                // a requirement, even if a named profile wins selection.
                if source == "managed"
                    && doc.get("sandbox_mode").is_some_and(|v| matches!(v.as_str(), Some("read-only" | "workspace-write")))
                {
                    out.sandbox = Sandbox::Sandboxed;
                }
                if trusted == Some(true) {
                    out.take_modes(source, &doc);
                    if let Some(s) = take(source, &doc, "model") {
                        out.model = Some(s);
                    }
                    if let Some(s) = take(source, &doc, "model_reasoning_effort") {
                        out.effort = Some(s);
                    }
                }
            }
            // Codex passes over one of a project it does not trust, whatever
            // is in it: nothing a chat goes by is missing.
            Err(_) if trusted == Some(false) => out.closed = true,
            Err(_) => out.cannot_read(&file),
        }
    }
    // Which layers the project has is in the files above: the one that would
    // not read is the one to name, else the folder.
    if layers_unknown {
        out.cannot_read(std::path::Path::new(folder));
    }
    out
}

/// What the layers come to for a helper, whose folder is trusted for its run.
pub(crate) fn helper_mode(account_path: &str, folder: &str) -> Mode {
    read(account_path, folder, Some(&super::trust::override_key(folder))).mode()
}

/// Codex defaults to a sandbox where its readable layers select no mode.
/// A layer Luna cannot resolve leaves the decision to Codex.
pub(super) fn configured_sandbox(account: &str, folder: &str, trust_key: Option<&str>) -> Sandbox {
    let canonical;
    let folder = if cfg!(target_os = "linux") && !folder.is_empty() {
        let Ok(path) = std::fs::canonicalize(folder) else { return Sandbox::Unknown };
        canonical = path;
        let Some(folder) = canonical.to_str() else { return Sandbox::Unknown };
        folder
    } else {
        folder
    };
    let said = read(account, folder, trust_key);
    if said.closed || said.sandbox_uncertain || !config::cloud_config_is_absent(std::path::Path::new(account)) {
        return Sandbox::Unknown;
    }
    config::sandbox_requirement().unwrap_or(said.sandbox)
}

/// Keep the prompt unless Luna names `never` and admin policy cannot
/// replace or restrict it.
pub(crate) fn prompt_for_spawn(approval: Option<&str>, account: &str, folder: &str) -> bool {
    approval != Some("never") || !config::approval_is_unmanaged(account, folder)
}

/// A chat is not started where Codex 0.169.0 would refuse it: its effective
/// `approval_policy` is `untrusted`, refused whatever `-a` Luna passes
/// (core/src/config/mod.rs `UnsupportedUntrustedApprovalPolicyError`). Said
/// here, naming the file, rather than as a session that ends at once. Only
/// where Luna is sure: the last word on the approval among the system's, the
/// account's and the project layers Codex trusts is `untrusted`, and no layer
/// Luna takes for untrusted, or cannot read, names one, which Codex might
/// read all the same. Unsure, it starts, and Codex decides.
pub(crate) fn refuses_untrusted(account_path: &str, folder: &str, trust_key: Option<&str>) -> Result<(), String> {
    let Ok(account_file) = config::account_file(account_path) else { return Ok(()) };
    let mut files = vec![(config::system_layer(), true), (account_file, true)];
    if !folder.is_empty() {
        let Ok((root, layers)) = config::project_root_and_layers(account_path, folder) else { return Ok(()) };
        let trust = super::trust::Decisions::of(account_path, folder, trust_key);
        let root = root.to_string_lossy().into_owned();
        files.extend(layers.into_iter().map(|f| {
            let trusted = trust.layer_trusted(&config::layer_dir(&f), &root, folder);
            (f, trusted)
        }));
    }
    let mut last: Option<(bool, String)> = None;
    for (file, trusted) in files {
        let Ok(doc) = config::read(&file) else { return Ok(()) };
        let Some(item) = doc.get("approval_policy") else { continue };
        if !trusted {
            // A layer Luna takes for untrusted that names an approval: Codex
            // may read it, and then its word goes.
            return Ok(());
        }
        let untrusted = item.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case("untrusted"));
        last = Some((untrusted, file.to_string_lossy().into_owned()));
    }
    match last {
        Some((true, file)) => Err(format!(
            "{file} sets approval_policy = \"untrusted\", which Codex no longer supports: it refuses to start with \
             \"approval_policy = \\\"untrusted\\\" is no longer supported; remove this setting\". Remove the key there, or \
             set on-request or never"
        )),
        _ => Ok(()),
    }
}

/// A chat's modes as it is started with them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChatModes {
    /// `OWN`: none passed.
    pub(crate) approval: String,
    pub(crate) reviewer: Option<String>,
    /// `OWN`: none passed. `READ_ONLY_NET` for `read-only` with its network on.
    pub(crate) sandbox: String,
}

/// The modes a chat was asked for, in Codex's words, as Luna passes them:
/// empty is none set. A window from before Luna used those words alone may
/// still ask for its own: `auto-review` for what `--approve-for-me` stands for
/// (whatever sandbox was saved beside it, as that never applied),
/// `read-only-net` for `read-only` with the network on, and `codex`, or a
/// `granular` or `profile` a chat of 0.20's first builds recorded, for none.
/// An approval or a sandbox that is neither is closed, both together.
pub(crate) fn chat_modes(approval: &str, reviewer: Option<&str>, sandbox: &str, network: bool) -> ChatModes {
    let word = |v: &str| v.trim().to_lowercase();
    let approval = match word(approval).as_str() {
        AUTO_REVIEW => {
            return ChatModes { approval: "on-request".into(), reviewer: Some("auto_review".into()), sandbox: "workspace-write".into() }
        }
        a @ ("on-request" | "never") => Some(a.to_owned()),
        "on-failure" => Some("on-request".to_owned()),
        "" | OWN | "granular" => Some(OWN.to_owned()),
        _ => None,
    };
    let sandbox = match word(sandbox).as_str() {
        "read-only" if network => Some(READ_ONLY_NET.to_owned()),
        s @ ("read-only" | READ_ONLY_NET | "workspace-write" | FULL_ACCESS) => Some(s.to_owned()),
        "" | OWN | "profile" => Some(OWN.to_owned()),
        _ => None,
    };
    let reviewer = reviewer.map(word).filter(|r| !r.is_empty());
    let reviewer = reviewer.map(|r| if REVIEWERS.contains(&r.as_str()) { r } else { HELPER_REVIEWER.to_owned() });
    match approval {
        Some(approval) => ChatModes { approval, reviewer, sandbox: sandbox.unwrap_or_else(|| CLOSED_SANDBOX.to_owned()) },
        None => ChatModes { approval: CLOSED_APPROVAL.to_owned(), reviewer, sandbox: CLOSED_SANDBOX.to_owned() },
    }
}

/// The settings a session was recorded with, as they are shown and kept: in
/// Codex's keys and values, null for one left to its config.
pub(crate) fn mode_settings(approval: Option<&str>, reviewer: Option<&str>, sandbox: &str) -> serde_json::Value {
    let set = |v: &str| Some(v.to_owned()).filter(|v| v != OWN);
    let network = sandbox == READ_ONLY_NET;
    let mut settings = serde_json::json!({
        "approval": approval.and_then(set),
        "approvalsReviewer": reviewer,
        "sandbox": if network { Some("read-only".to_owned()) } else { set(sandbox) },
    });
    if network {
        settings["networkEnabled"] = true.into();
    }
    settings
}

/// Settings recorded in Luna's own words by a core from before `mode_settings`,
/// in Codex's: what each session runs with stays as it was. Anything else is
/// left alone.
pub(crate) fn carry_mode_settings(settings: &mut serde_json::Value) {
    let word = |key: &str| settings[key].as_str().map(str::to_owned);
    let (approval, sandbox) = (word("approval"), word("sandbox"));
    let is = |v: &Option<String>, words: &[&str]| v.as_deref().is_some_and(|v| words.contains(&v));
    if !is(&approval, &[AUTO_REVIEW, OWN]) && !is(&sandbox, &[READ_ONLY_NET, OWN]) {
        return;
    }
    let modes =
        chat_modes(approval.as_deref().unwrap_or(OWN), settings["approvalsReviewer"].as_str(), sandbox.as_deref().unwrap_or(OWN), false);
    let serde_json::Value::Object(carried) = mode_settings(Some(&modes.approval), modes.reviewer.as_deref(), &modes.sandbox) else {
        return;
    };
    if let Some(settings) = settings.as_object_mut() {
        settings.extend(carried);
    }
}

/// What a helper of this account in this folder starts with when its spawn
/// names nothing (its folder trusted for its run), for `luna_account_get` and
/// the spawn: the config's settings, null for one it does not set, or what
/// Luna passes where it sets no mode or will not read (`modeFrom`). Off the
/// model list as far as it is known without asking the CLI.
pub(crate) fn helper_defaults(account_path: &str, folder: &str) -> (serde_json::Value, Mode) {
    let said = read(account_path, folder, Some(&super::trust::override_key(folder)));
    let mode = said.mode();
    let d = settle(said, &super::models::models_known(account_path));
    let mut defaults = match mode {
        Mode::Unset => mode_settings(Some(HELPER_APPROVAL), Some(HELPER_REVIEWER), HELPER_SANDBOX),
        Mode::Closed => mode_settings(Some(CLOSED_APPROVAL), None, CLOSED_SANDBOX),
        Mode::Own => {
            let profile = d.sandbox.as_ref().is_some_and(|s| s.key.is_some());
            let sandbox = d.sandbox.map(|s| s.value);
            let mut own = serde_json::json!({
                "approval": d.approval.map(|s| s.value),
                "approvalsReviewer": d.reviewer.map(|s| s.value),
                "sandbox": sandbox.clone().filter(|_| !profile),
            });
            if profile {
                own["defaultPermissions"] = serde_json::json!(sandbox);
            }
            own
        }
    };
    defaults["model"] = serde_json::json!(d.model.map(|m| m.value).filter(|m| crate::agents::spawn::model_id(m)));
    defaults["effort"] = serde_json::json!(Some(d.effort.value).filter(|e| !e.is_empty()));
    defaults["effortFrom"] = serde_json::json!(d.effort.source);
    defaults["modeFrom"] = mode.source().into();
    (defaults, mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_access_follows_permission_profiles_and_trusted_project_precedence() {
        config::use_empty_machine_layers_for_test();
        let root = std::env::temp_dir().join(format!("luna-defaults-guest-{}", std::process::id()));
        let account = root.join("account");
        let project = root.join("project");
        std::fs::create_dir_all(&account).unwrap();
        std::fs::create_dir_all(project.join(".codex")).unwrap();
        let account_file = account.join("config.toml");
        let project_file = project.join(".codex/config.toml");
        let managed = root.join("managed.toml");
        let (account, folder) = (account.to_str().unwrap(), project.to_str().unwrap());
        let trust = super::super::trust::override_key(folder);
        let full = "sandbox_mode = \"danger-full-access\"\n";
        let sandboxed = "sandbox_mode = \"workspace-write\"\n";
        let full_profile = "default_permissions = \":danger-full-access\"\n";
        let sandboxed_profile = "default_permissions = \":read-only\"\n";
        let selects = || configured_sandbox(account, folder, Some(&trust));
        for (base, project_config, expected) in [
            (full, "", Sandbox::FullAccess),
            (sandboxed, "", Sandbox::Sandboxed),
            (full, sandboxed_profile, Sandbox::Sandboxed),
            (sandboxed, full_profile, Sandbox::FullAccess),
            (full_profile, sandboxed, Sandbox::Sandboxed),
            (sandboxed_profile, full, Sandbox::FullAccess),
        ] {
            std::fs::write(&account_file, base).unwrap();
            std::fs::write(&project_file, project_config).unwrap();
            assert_eq!(selects(), expected, "account {base:?}, project {project_config:?}");
        }
        std::fs::write(&project_file, "").unwrap();
        std::fs::write(&account_file, format!("{full}{sandboxed_profile}")).unwrap();
        assert_eq!(selects(), Sandbox::Sandboxed);
        std::fs::write(&account_file, format!("{sandboxed}{full_profile}")).unwrap();
        assert_eq!(selects(), Sandbox::FullAccess);

        let untrusted = format!("{full}\n[projects.{}]\ntrust_level = \"untrusted\"\n", toml_edit::Value::from(trust.as_str()));
        std::fs::write(&account_file, untrusted).unwrap();
        std::fs::write(&project_file, sandboxed_profile).unwrap();
        assert_eq!(
            configured_sandbox(account, folder, None),
            Sandbox::FullAccess,
            "an explicitly untrusted project cannot select the sandbox"
        );
        assert_eq!(selects(), Sandbox::Sandboxed, "a launch trust override includes the project");
        std::fs::write(&account_file, full).unwrap();
        assert_eq!(configured_sandbox(account, folder, None), Sandbox::Unknown, "Codex could ask to trust this project");

        config::MANAGED_FOR_TEST.with(|layer| *layer.borrow_mut() = Some(managed.clone()));
        std::fs::write(&managed, full_profile).unwrap();
        assert_eq!(selects(), Sandbox::FullAccess);
        std::fs::write(&managed, sandboxed).unwrap();
        assert_eq!(selects(), Sandbox::Sandboxed);
        std::fs::write(&managed, format!("{sandboxed}{full_profile}")).unwrap();
        assert_eq!(selects(), Sandbox::Sandboxed, "a legacy managed mode also constrains the profile");
        config::MANAGED_FOR_TEST.with(|layer| *layer.borrow_mut() = None);

        std::fs::write(&project_file, "").unwrap();
        for uncertain in ["sandbox_mode = [broken", "default_permissions = \"custom\"", "profile = \"legacy\""] {
            std::fs::write(&account_file, format!("{full}{uncertain}\n")).unwrap();
            assert_eq!(selects(), Sandbox::Unknown, "{uncertain}");
        }
        std::fs::write(&account_file, full).unwrap();
        std::fs::write(root.join("account/cloud-config-bundle-cache.json"), "{}").unwrap();
        assert_eq!(selects(), Sandbox::Unknown);
        let _ = std::fs::remove_dir_all(root);
    }
    use std::path::Path;

    fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    fn root(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("luna-codex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    /// What is shown of the modes: each with where it is from, or not set.
    fn shown(d: &CodexDefaults) -> [Option<(&str, &str)>; 3] {
        [&d.approval, &d.reviewer, &d.sandbox].map(|s| s.as_ref().map(|s| (s.value.as_str(), s.source.as_str())))
    }

    #[test]
    fn every_managed_layer_can_keep_luna_from_adding_its_reviewer() {
        config::use_empty_machine_layers_for_test();
        let root = root("managed-modes");
        let account = root.join("account");
        let policy = root.join("managed_config.toml");
        let higher = root.join("higher.toml");
        let said = || read_with_managed(&account.to_string_lossy(), "", None, vec![policy.clone(), higher.clone()]);
        write(&policy, "approval_policy = \"on-request\"\n");
        assert_eq!(said().mode(), Mode::Own);
        assert_eq!(shown(&settle(said(), &[])), [Some(("on-request", "managed")), None, None]);
        write(&higher, "sandbox_mode = \"unsupported\"\n");
        assert_eq!(said().mode(), Mode::Closed);
        write(&higher, "[broken\n");
        assert_eq!(said().mode(), Mode::Closed);
        assert_eq!(settle(said(), &[]).unread, Some(higher.display().to_string()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn managed_layers_set_the_model_and_the_effort_over_every_other() {
        config::use_empty_machine_layers_for_test();
        let root = root("managed-model");
        let account = root.join("account");
        let acc = account.to_string_lossy().into_owned();
        let policy = root.join("managed_config.toml");
        write(&account.join("config.toml"), "model = \"gpt-a\"\nmodel_reasoning_effort = \"low\"\n");
        write(&policy, "model = \"gpt-b\"\nmodel_reasoning_effort = \"high\"\n");
        config::MANAGED_FOR_TEST.with(|file| file.replace(Some(policy.clone())));
        let d = for_chat(&acc, "", None, &[]);
        assert_eq!((d.model, d.effort), (Some(Setting::new("gpt-b", "managed")), Setting::new("high", "managed")));
        let (helper, _) = helper_defaults(&acc, "");
        assert_eq!((&helper["model"], &helper["effort"]), (&"gpt-b".into(), &"high".into()));
        write(&policy, "model = [broken\n");
        // With a folder too: the file that would not read is the one named.
        for folder in ["", root.to_str().unwrap()] {
            let d = for_chat(&acc, folder, None, &[]);
            assert_eq!(d.unread, Some(policy.display().to_string()), "said, not passed over");
            assert_eq!(d.model, Some(Setting::new("gpt-a", "account")));
        }
        config::MANAGED_FOR_TEST.with(|file| file.replace(None));
        let _ = std::fs::remove_dir_all(root);
    }

    /// What widens the `workspace-write` sandbox is told whatever mode is set,
    /// each key as the highest layer Codex trusts has it.
    #[test]
    fn what_the_layers_add_to_workspace_write_is_told() {
        config::use_empty_machine_layers_for_test();
        let root = root("workspace-write");
        let (account, project) = (root.join("account"), root.join("project"));
        let (acc, folder) = (account.to_string_lossy().into_owned(), project.to_string_lossy().into_owned());
        let adds = |trust: Option<&str>| settle(read(&acc, &folder, trust), &[]).workspace_write;
        write(&account.join("config.toml"), "model = \"gpt-a\"\n");
        assert_eq!(adds(None), WorkspaceWrite::default());
        write(
            &account.join("config.toml"),
            "[sandbox_workspace_write]\nwritable_roots = [\"/work/cache\", \"/work/out\"]\nnetwork_access = true\n",
        );
        write(&project.join(".codex").join("config.toml"), "sandbox_workspace_write = { writable_roots = [\"/work/one\"] }\n");
        let trust = super::super::trust::override_key(&folder);
        assert_eq!(adds(None), WorkspaceWrite { folders: 2, network: true }, "Codex does not trust the project");
        assert_eq!(adds(Some(&trust)), WorkspaceWrite { folders: 1, network: true });
        let _ = std::fs::remove_dir_all(root);
    }

    /// The account's rules hold for every chat, a project's only where Codex
    /// trusts it, with or without a config beside them. That Codex has yet to
    /// ask about the folder is told.
    #[test]
    fn rules_that_allow_and_a_folder_not_decided_on_are_told() {
        config::use_empty_machine_layers_for_test();
        let root = root("command-rules");
        let (account, project) = (root.join("account"), root.join("project"));
        let (acc, folder) = (account.to_string_lossy().into_owned(), project.to_string_lossy().into_owned());
        let config = |text: &str| write(&account.join("config.toml"), text);
        let told = |folder: &str, grant: Option<&luna_window::dto::ProjectTrust>| {
            let d = for_chat(&acc, folder, grant, &[]);
            (d.allow_rules, d.trust_open)
        };
        config("model = \"gpt-a\"\n");
        assert_eq!(told("", None), (false, false), "no folder chosen");
        std::fs::create_dir_all(&project).unwrap();
        assert_eq!(told(&folder, None), (false, true));
        write(&project.join(".codex").join("rules").join("shop.rules"), "prefix_rule(pattern=[\"make\"])\n");
        assert_eq!(told(&folder, None), (false, true), "not in force yet");
        let grant = super::super::trust::project_trust(&folder).unwrap();
        assert_eq!(told(&folder, Some(&grant)), (true, false));
        let saved = |level: &str| config(&format!("[projects.'{folder}']\ntrust_level = \"{level}\"\n"));
        saved("untrusted");
        assert_eq!(told(&folder, None), (false, false), "decided: Codex leaves the project out");
        saved("trusted");
        assert_eq!(told(&folder, None), (true, false));
        let rules = account.join("rules").join("default.rules");
        write(&rules, "prefix_rule(pattern=[\"rm\"], decision=\"forbidden\")\n");
        assert_eq!(told("", None), (false, false));
        write(&rules, "prefix_rule(pattern=[\"git\", \"push\"], decision=\"allow\")\n");
        assert_eq!(told("", None), (true, false));
        // The markers do not read, so neither do the project's layers.
        std::fs::remove_file(&rules).unwrap();
        config("project_root_markers = 1\n");
        assert_eq!(told(&folder, None), (true, true));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A tick in New chat brings the project's layer into force, Docker or
    /// not, and what it sets is said to be the project's.
    #[test]
    fn a_project_trusted_for_the_chat_is_read_and_named() {
        config::use_empty_machine_layers_for_test();
        let root = root("chat-grant");
        let (account, project) = (root.join("account"), root.join("project"));
        let (acc, folder) = (account.to_string_lossy().into_owned(), project.to_string_lossy().into_owned());
        write(&account.join("config.toml"), "approval_policy = \"on-request\"\nmodel = \"gpt-a\"\n");
        let layer = project.join(".codex").join("config.toml");
        write(&layer, "approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\nmodel = \"gpt-b\"\n");
        let grant = super::super::trust::project_trust(&folder).unwrap();
        let without = for_chat(&acc, &folder, None, &[]);
        assert_eq!(shown(&without), [Some(("on-request", "account")), None, None]);
        assert_eq!(without.model, Some(Setting::new("gpt-a", "account")));
        let with = for_chat(&acc, &folder, Some(&grant), &[]);
        assert_eq!(shown(&with), [Some(("never", "project")), None, Some(("danger-full-access", "project"))]);
        assert_eq!(with.model, Some(Setting::new("gpt-b", "project")));
        let other =
            luna_window::dto::ProjectTrust { key: grant.key.clone(), canonical_path: "elsewhere".into(), file_id: grant.file_id.clone() };
        assert_eq!(shown(&for_chat(&acc, &folder, Some(&other), &[])), shown(&without), "a grant for another place brings nothing in");
        // Broken, it is named where Codex would go by it, and only there.
        write(&layer, "approval_policy = [never\n");
        assert_eq!(for_chat(&acc, &folder, Some(&grant), &[]).unread, Some(layer.display().to_string()));
        let no = format!("[projects.{}]\ntrust_level = \"untrusted\"\n", toml_edit::Value::from(grant.key.as_str()));
        write(&account.join("config.toml"), &no);
        assert_eq!(for_chat(&acc, &folder, None, &[]).unread, None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn spawn_asks_unless_the_approval_policy_is_known_to_be_never() {
        config::use_empty_machine_layers_for_test();
        let root = root("spawn-approval");
        let account = root.join("account");
        let acc = account.to_str().unwrap();
        write(&account.join("config.toml"), "approval_policy = \"never\"\n");
        let project = root.join("project");
        write(&project.join(".codex/config.toml"), "approval_policy = \"on-request\"\n");
        let folder = project.to_str().unwrap();
        for approval in [Some(OWN), None, Some("on-request")] {
            assert!(prompt_for_spawn(approval, acc, folder));
        }
        assert_eq!(prompt_for_spawn(Some("never"), acc, folder), cfg!(target_os = "macos"));
        let managed = root.join("managed_config.toml");
        config::MANAGED_FOR_TEST.with(|file| file.replace(Some(managed.clone())));
        for body in [
            "approval_policy = \"on-request\"\n",
            "allowed_approval_policies = [\"never\"]\n",
            "approvals_reviewer = \"auto_review\"\n",
            "allowed_approvals_reviewers = [\"auto_review\"]\n",
            "[not toml",
        ] {
            write(&managed, body);
            assert!(prompt_for_spawn(Some("never"), acc, folder), "{body}");
        }
        config::MANAGED_FOR_TEST.with(|file| file.replace(None));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Each setting is shown in the config's own word with its file, and only
    /// what is set; a helper that names nothing goes by them.
    #[test]
    fn what_the_config_sets_is_shown_as_it_is_written() {
        config::use_empty_machine_layers_for_test();
        let root = root("own-modes");
        let account = root.join("account");
        let acc = account.to_string_lossy().into_owned();
        std::fs::create_dir_all(&account).unwrap();
        let nothing = [None, None, None];
        assert_eq!((shown(&for_chat(&acc, "", None, &[])), helper_mode(&acc, "")), (nothing, Mode::Unset), "no file");
        write(&account.join("config.toml"), "model_reasoning_effort = \"High\"\n");
        assert_eq!((shown(&for_chat(&acc, "", None, &[])), helper_mode(&acc, "")), (nothing, Mode::Unset), "no mode");
        for (config, want) in [
            ("approvals_reviewer = \"auto_review\"\n", [None, Some("auto_review"), None]),
            ("approvals_reviewer = \"guardian_subagent\"\n", [None, Some("guardian_subagent"), None]),
            ("approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n", [Some("never"), None, Some("danger-full-access")]),
            ("approval_policy = \"On-Failure\"\n", [Some("On-Failure"), None, None]),
            (
                "approval_policy = { granular = { sandbox_approval = true, rules = false, mcp_elicitations = true } }\n",
                [Some("granular"), None, None],
            ),
            (
                "[approval_policy.granular]\nsandbox_approval = false\nrules = true\nmcp_elicitations = false\n",
                [Some("granular"), None, None],
            ),
            ("sandbox_mode = \"read-only\"\ndefault_permissions = \"locked-down\"\n", [None, None, Some("locked-down")]),
        ] {
            write(&account.join("config.toml"), config);
            let d = for_chat(&acc, "", None, &[]);
            assert_eq!(shown(&d), want.map(|w| w.map(|w| (w, "account"))), "{config}");
            assert_eq!(d.sandbox.as_ref().and_then(|s| s.key), config.contains("default_permissions").then_some("default_permissions"));
            assert_eq!((d.unread, helper_mode(&acc, "")), (None, Mode::Own), "{config}");
        }
        let d = for_chat(&acc, "", None, &[]);
        assert!(d.model.is_none(), "no model set");
        assert_eq!(d.effort, Setting::new("", OWN), "nor an effort");
        assert_eq!(for_chat("", "", None, &[]).effort, d.effort);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What an agent is told a helper that names nothing gets: the config's
    /// settings in Codex's keys, null for one not set, or Luna's.
    #[test]
    fn helper_defaults_are_the_configs_settings_or_lunas() {
        config::use_empty_machine_layers_for_test();
        let root = root("helper-defaults");
        let account = root.join("account");
        let acc = account.to_string_lossy().into_owned();
        let null = serde_json::Value::Null;
        for (config, from, [approval, reviewer, sandbox, profile]) in [
            ("", "luna", [Some("on-request"), Some("user"), Some("workspace-write"), None]),
            ("sandbox_mode = \"read-only\"\n", "cli", [None, None, Some("read-only"), None]),
            ("default_permissions = \":workspace\"\n", "cli", [None, None, None, Some(":workspace")]),
            ("approval_policy = \"sometimes\"\n", "closed", [Some("on-request"), None, Some("read-only"), None]),
        ] {
            write(&account.join("config.toml"), config);
            let (d, _) = helper_defaults(&acc, "");
            assert_eq!(d["modeFrom"], from, "{config}");
            for (key, want) in
                [("approval", approval), ("approvalsReviewer", reviewer), ("sandbox", sandbox), ("defaultPermissions", profile)]
            {
                assert_eq!(d[key], want.map_or(null.clone(), Into::into), "{config} {key}");
            }
            assert_eq!((&d["model"], &d["effort"]), (&null, &null), "nothing of Luna's own");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The model `helper_defaults` gives an agent is one that reads as a model id, else
    /// none: a config's text does not come back whole.
    #[test]
    fn helper_defaults_pass_on_a_model_only_as_a_model_id() {
        let root = root("model-id");
        let account = root.join("account");
        let acc = account.to_string_lossy().into_owned();
        let (longest, too_long) = ("m".repeat(256), "m".repeat(257));
        // As the config spells them: TOML basic strings, escapes and all.
        let said = |toml: &str| {
            write(&account.join("config.toml"), &format!("model = \"{toml}\"\n"));
            helper_defaults(&acc, "").0["model"].clone()
        };
        for id in ["gpt-5.5-codex", "openai/gpt-oss-120b", "llama3.1:8b", longest.as_str()] {
            assert_eq!(said(id), id, "{id}");
        }
        for bad in [too_long.as_str(), "two words", r"line\nbreak", r#"quote\"d"#, "{not:json}", r"été"] {
            assert!(said(bad).is_null(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Any unreadable layer or unsupported mode closes a helper that names
    /// none, even when another layer sets a mode or none has a readable mode.
    /// A chat's defaults say which file it was, and make up no value.
    #[test]
    fn what_luna_cannot_read_closes_a_helper_and_is_said_to_a_chat() {
        let root = root("closed-modes");
        let account = root.join("account");
        let acc = account.to_string_lossy().into_owned();
        for config in [
            "approval_policy = \"untrusted\"\n",
            "approval_policy = \"sometimes\"\n",
            "approval_policy = 3\n",
            "approvals_reviewer = \"unknown-reviewer\"\ndefault_permissions = \":workspace\"\n",
            "approval_policy = { granular = { sandbox_approval = true } }\n",
            "approval_policy = { other = true }\n",
            "sandbox_mode = \"read-only-net\"\n",
            "sandbox_mode = \"everything\"\n",
            "default_permissions = \":everything\"\n",
            "default_permissions = 3\n",
            "approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n[broken\n",
        ] {
            write(&account.join("config.toml"), config);
            assert_eq!(helper_mode(&acc, ""), Mode::Closed, "{config}");
            let d = for_chat(&acc, "", None, &[]);
            let broken = config.contains("[broken");
            assert_eq!(d.unread.is_some(), broken, "{config}");
            assert_eq!(shown(&d) == [None, None, None], broken, "{config}: {:?}", shown(&d));
        }
        write(&account.join("config.toml"), "sandbox_mode = \"everything\"\napproval_policy = 3\n");
        let d = for_chat(&acc, "", None, &[]);
        assert_eq!(shown(&d), [Some(("a value of another form", "account")), None, Some(("everything", "account"))]);
        // A file that cannot be read: here a folder where the file should be.
        let _ = std::fs::remove_file(account.join("config.toml"));
        std::fs::create_dir_all(account.join("config.toml")).unwrap();
        assert_eq!(helper_mode(&acc, ""), Mode::Closed);
        assert!(for_chat(&acc, "", None, &[]).unread.is_some_and(|f| f.ends_with("config.toml")));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A project layer counts for closing whether or not Codex trusts it:
    /// the closed fallback does not depend on Luna's reading of trust. What
    /// is shown comes only from layers Codex trusts.
    #[test]
    fn every_project_layer_counts_for_closing_and_trusted_ones_for_what_is_shown() {
        config::use_empty_machine_layers_for_test();
        let root = root("layers");
        let (account, repo) = (root.join("account"), root.join("repo"));
        let sub = repo.join("app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        write(&account.join("config.toml"), "model = \"gpt-acc\"\n");
        write(&repo.join(".codex").join("config.toml"), "model = \"gpt-repo\"\n");
        write(&sub.join(".codex").join("config.toml"), "sandbox_mode = \"workspace-write\"\n");
        let (acc, dir) = (account.to_string_lossy().into_owned(), sub.to_string_lossy().into_owned());
        let d = for_chat(&acc, &dir, None, &[]);
        assert_eq!((d.model.as_ref().unwrap().value.as_str(), shown(&d)), ("gpt-acc", [None, None, None]), "untrusted: the account's");
        assert_eq!(read(&acc, &dir, None).mode(), Mode::Own);
        let key = toml_edit::Key::new(repo.to_string_lossy().as_ref());
        write(&account.join("config.toml"), &format!("model = \"gpt-acc\"\n[projects.{key}]\ntrust_level = \"trusted\"\n"));
        let d = for_chat(&acc, &dir, None, &[]);
        let sandbox = [None, None, Some(("workspace-write", "project"))];
        assert_eq!((d.model.as_ref().unwrap().value.as_str(), shown(&d)), ("gpt-repo", sandbox), "the repository trusted");
        // An untrusted folder's layer naming what Luna does not know.
        let other = root.join("other");
        write(&other.join(".codex").join("config.toml"), "sandbox_mode = \"wide-open\"\n");
        assert_eq!(read(&acc, &other.to_string_lossy(), None).mode(), Mode::Closed);
        write(&other.join(".codex").join("config.toml"), "approval_policy = [never\n");
        assert_eq!(read(&acc, &other.to_string_lossy(), None).mode(), Mode::Closed);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_chat_starts_in_what_was_named_or_closed() {
        let auto_review = ("on-request", Some("auto_review"), "workspace-write");
        for (approval, reviewer, sandbox, network, want) in [
            ("", None, "", false, (OWN, None, OWN)),
            ("never", None, "danger-full-access", false, ("never", None, "danger-full-access")),
            ("never", None, "", false, ("never", None, OWN)),
            ("", Some("auto_review"), "", false, (OWN, Some("auto_review"), OWN)),
            ("", Some("guardian_subagent"), "", false, (OWN, Some("guardian_subagent"), OWN)),
            ("", Some(" "), "read-only", false, (OWN, None, "read-only")),
            // A reviewer Luna does not know is the person.
            ("on-request", Some("anyone"), "workspace-write", false, ("on-request", Some("user"), "workspace-write")),
            ("", None, "read-only", true, (OWN, None, READ_ONLY_NET)),
            // The network goes with `read-only` alone.
            ("", None, "workspace-write", true, (OWN, None, "workspace-write")),
            ("", None, "", true, (OWN, None, OWN)),
            // As windows and chats from before said them.
            (OWN, None, OWN, false, (OWN, None, OWN)),
            ("On-Failure", None, "workspace-write", false, ("on-request", None, "workspace-write")),
            ("granular", None, "profile", false, (OWN, None, OWN)),
            ("on-request", None, READ_ONLY_NET, false, ("on-request", None, READ_ONLY_NET)),
            ("auto-review", None, "danger-full-access", false, auto_review),
            ("auto-review", Some("user"), OWN, false, auto_review),
            // An approval Luna does not know closes the sandbox with it.
            ("untrusted", None, READ_ONLY_NET, false, ("on-request", None, "read-only")),
            ("{granular={}}", None, "danger-full-access", false, ("on-request", None, "read-only")),
            ("never", None, "everything", false, ("never", None, "read-only")),
        ] {
            let got = chat_modes(approval, reviewer, sandbox, network);
            assert_eq!((got.approval.as_str(), got.reviewer.as_deref(), got.sandbox.as_str()), want, "{approval} {reviewer:?} {sandbox}");
        }
    }

    /// Recorded settings in Luna's own words come out in Codex's, what each
    /// runs with as it was; anything else is left as it is.
    #[test]
    fn recorded_settings_are_carried_to_codexs_words() {
        use serde_json::json;
        let same = json!({ "approval": "never", "sandbox": "workspace-write", "effort": "low", "modeFrom": "closed" });
        let claude = json!({ "permissionMode": "auto", "model": "opus" });
        for (old, want) in [
            (
                json!({ "approval": "auto-review", "sandbox": "danger-full-access", "effort": "low", "modeFrom": "luna" }),
                json!({ "approval": "on-request", "approvalsReviewer": "auto_review", "sandbox": "workspace-write", "effort": "low", "modeFrom": "luna" }),
            ),
            (
                json!({ "approval": "on-request", "sandbox": "read-only-net" }),
                json!({ "approval": "on-request", "approvalsReviewer": null, "sandbox": "read-only", "networkEnabled": true }),
            ),
            (
                json!({ "approval": "codex", "sandbox": "codex", "modeFrom": "cli" }),
                json!({ "approval": null, "approvalsReviewer": null, "sandbox": null, "modeFrom": "cli" }),
            ),
            (same.clone(), same),
            (claude.clone(), claude),
        ] {
            let mut settings = old;
            carry_mode_settings(&mut settings);
            assert_eq!(settings, want);
            carry_mode_settings(&mut settings);
            assert_eq!(settings, want, "once is enough");
        }
        // What is recorded reads back as what was passed.
        for (approval, reviewer, sandbox) in
            [(OWN, None, OWN), ("on-request", Some("user"), READ_ONLY_NET), ("never", None, "danger-full-access")]
        {
            let s = mode_settings(Some(approval), reviewer, sandbox);
            let word = |key: &str| s[key].as_str().unwrap_or_default().to_owned();
            let back = chat_modes(&word("approval"), s["approvalsReviewer"].as_str(), &word("sandbox"), s["networkEnabled"] == true);
            assert_eq!(back, ChatModes { approval: approval.into(), reviewer: reviewer.map(str::to_owned), sandbox: sandbox.into() });
        }
    }

    /// `untrusted` refuses a chat only where Luna is sure Codex reads it as
    /// the last word: the account's, with no project layer naming another;
    /// a project layer that may go over it, read or not, lets Codex decide.
    #[test]
    fn an_untrusted_approval_is_refused_only_where_codex_surely_reads_it() {
        config::use_empty_machine_layers_for_test();
        let root = root("untrusted");
        let (account, repo) = (root.join("account"), root.join("repo"));
        let sub = repo.join("app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        let (acc, dir) = (account.to_string_lossy().into_owned(), sub.to_string_lossy().into_owned());
        write(&account.join("config.toml"), "approval_policy = \"untrusted\"\n");
        let e = refuses_untrusted(&acc, "", None).unwrap_err();
        assert!(e.contains("approval_policy = \"untrusted\"") && e.contains("no longer supported") && e.contains("config.toml"), "{e}");
        assert!(refuses_untrusted(&acc, &dir, None).is_err(), "no project layer names one");
        // The repository's layer names another, untrusted by Luna's reading:
        // Codex may read it, so the chat starts.
        write(&repo.join(".codex").join("config.toml"), "approval_policy = \"on-request\"\n");
        assert_eq!(refuses_untrusted(&acc, &dir, None), Ok(()));
        // Trusted, by the repository: it goes over the account's.
        assert_eq!(refuses_untrusted(&acc, &dir, Some(&super::super::trust::override_key(&dir))), Ok(()));
        // The repository's own `untrusted`, trusted, over an account saying never.
        write(&account.join("config.toml"), "approval_policy = \"never\"\n");
        write(&repo.join(".codex").join("config.toml"), "approval_policy = \"untrusted\"\n");
        assert!(refuses_untrusted(&acc, &dir, Some(&super::super::trust::override_key(&dir))).is_err());
        // Only the folder trusted, not the root: Codex skips the root's layer.
        let key = toml_edit::Key::new(dir.as_str());
        write(&account.join("config.toml"), &format!("approval_policy = \"never\"\n[projects.{key}]\ntrust_level = \"trusted\"\n"));
        assert_eq!(refuses_untrusted(&acc, &dir, None), Ok(()));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn model(slug: &str, level: &str) -> CodexModel {
        CodexModel {
            slug: slug.into(),
            display_name: slug.into(),
            default_effort: Some(level.into()),
            efforts: vec![],
            effort_hints: Default::default(),
            upgrade: None,
        }
    }

    /// Luna names no model where the config names none: which one Codex runs
    /// is Codex's to say.
    #[test]
    fn no_model_set_is_no_model_and_a_set_one_has_its_own_level() {
        let list = [model("gpt-6-sol", "low"), model("gpt-6-astra", "medium")];
        let d = for_chat("", "", None, &list);
        assert_eq!((d.model, d.effort), (None, Setting::new("", OWN)));

        let root = root("own");
        write(&root.join("config.toml"), "model = \"gpt-6-astra\"\n");
        let d = for_chat(&root.to_string_lossy(), "", None, &list);
        assert_eq!(d.model.unwrap().source, "account");
        assert_eq!(d.effort.value, "medium", "the named model's own level");
        let _ = std::fs::remove_dir_all(&root);
    }
}
