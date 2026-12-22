//! Where a new Codex chat's model, effort, approval and sandbox come from when
//! nobody has said otherwise: Codex's own `config.toml` layers, its system one
//! first (`config::system_layer`), then the account's, then the project's
//! `.codex/config.toml` layers.
//!
//! The model and its effort are the last layer's that Codex trusts
//! (codex/trust.rs `Decisions`), or where nothing is said what Codex itself
//! would pick (`source: codex`): the first model of its catalog
//! (codex/models.rs) at that model's default level. Where neither says one,
//! Luna passes none and Codex decides: an effort is then empty.
//!
//! Luna leaves Codex-owned settings to the CLI. The Docker preflight also
//! reads these layers to establish whether Codex explicitly selects full access. A
//! chat or helper that names neither uses Codex's own mode if a layer names
//! one. Otherwise a chat gets Luna's auto-review, and a helper Codex's own
//! Auto (`HELPER_APPROVAL`, `HELPER_SANDBOX`). A layer that will not read or
//! parse, or one naming a mode Luna does not know (Codex's retired `untrusted`
//! among them), in any layer Codex might read, trusted or not, makes them
//! `on-request` and `read-only` (`source: closed`), passed explicitly. A
//! session is also not started where the account's own `approval_policy` is
//! `untrusted`, which Codex refuses whatever flag Luna passes
//! (`refuses_untrusted`).
//!
//! One thing is read out of the layers' modes: whether a session on them would
//! run unrestricted (`reach`, agents/authority.rs).

use super::config;
use super::environment::Sandbox;
use super::launch::{AUTO_REVIEW, AUTO_REVIEW_SANDBOX};
use super::models::CodexModel;
use serde::Serialize;

use crate::boundary::{AbsPath, AccountPath, OrEmpty};

/// One resolved value and the file it came from, so the dialog can say why it
/// is showing what it is showing.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub value: String,
    /// `system` | `account` | `project` | `codex` | `closed` | `luna`.
    pub source: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CodexDefaults {
    /// None only when no model list could be had: Codex picks.
    pub model: Option<Setting>,
    /// Empty where neither the files nor a model list say one: Codex picks.
    pub effort: Setting,
    pub approval: Setting,
    pub sandbox: Setting,
    pub own_sandbox: Sandbox,
}

/// Luna's word for an approval or a sandbox it leaves to Codex: "Codex's own,
/// from its config". No flag goes for it, and Luna does not say what it is.
pub(crate) const OWN: &str = "codex";

/// What the approval and the sandbox are where Luna cannot read the files:
/// Codex asks before anything the sandbox would block, and the sandbox writes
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Own,
    Closed,
    AutoReview,
}

impl Mode {
    pub(crate) fn flags(self) -> (&'static str, &'static str) {
        match self {
            Self::Own => (OWN, OWN),
            Self::Closed => (CLOSED_APPROVAL, CLOSED_SANDBOX),
            Self::AutoReview => (AUTO_REVIEW, AUTO_REVIEW_SANDBOX),
        }
    }

    pub(crate) fn source(self) -> &'static str {
        match self {
            Self::Own => "cli",
            Self::Closed => "closed",
            Self::AutoReview => "luna",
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

fn reviewer_known(item: &toml_edit::Item) -> bool {
    // Codex 0.171.0 lists these three spellings in ApprovalsReviewer.
    matches!(item.as_str(), Some("user" | "auto_review" | "guardian_subagent"))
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

/// What the files say: the model and effort of the layers Codex trusts, and
/// whether any layer Codex might read could not be read or names a mode Luna
/// does not know.
#[derive(Default)]
struct Said {
    model: Option<Setting>,
    effort: Option<Setting>,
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
            Mode::AutoReview
        }
    }
}

fn take(source: &str, doc: &toml_edit::DocumentMut, key: &str) -> Option<Setting> {
    config::string_at(doc, key).map(|value| Setting { value, source: source.to_owned() })
}

/// Async and off to a blocking thread: with no catalog on disk the model
/// list comes from the CLI, which takes seconds.
///
/// That CLI runs with `CODEX_HOME` set to the account (`codex_models`), and
/// a folder's `.codex/config.toml` layers are read: both paths are checked
/// (boundary.rs). Either may be empty: no account gives Luna's own defaults
/// without reading or running anything, and no folder leaves the project's
/// files out.
pub async fn codex_defaults(
    account_path: OrEmpty<AccountPath>,
    folder: OrEmpty<AbsPath>,
    trust_folder: Option<luna_window::dto::ProjectTrust>,
) -> CodexDefaults {
    let (account_path, folder) = (account_path.into_string(), folder.into_string());
    crate::runtime::spawn_blocking(move || {
        let models = if account_path.is_empty() { vec![] } else { super::models::models_for(&account_path) };
        if super::environment::needs_preflight() && !account_path.is_empty() {
            let key = trust_folder
                .as_ref()
                .and_then(|grant| super::trust::granted_key(grant, &folder))
                .or_else(|| super::trust::trusted_root_key(&folder));
            let mut defaults = settle(read(&account_path, &folder, key.as_deref()), &models);
            defaults.own_sandbox = configured_sandbox(&account_path, &folder, key.as_deref());
            defaults
        } else {
            resolve(&account_path, &folder, &models)
        }
    })
    .await
    // Nothing read is not nothing said: closed, not Codex's own.
    .unwrap_or_else(|_| settle(Said { closed: true, ..Default::default() }, &[]))
}

fn resolve(account_path: &str, folder: &str, models: &[CodexModel]) -> CodexDefaults {
    settle(read(account_path, folder, None), models)
}

fn settle(said: Said, models: &[CodexModel]) -> CodexDefaults {
    let mode = said.mode();
    let (approval, sandbox) = mode.flags();
    let source = if mode == Mode::Own { OWN } else { mode.source() };
    let model = said
        .model
        .filter(|s| !s.value.trim().is_empty())
        .or_else(|| models.first().map(|m| Setting { value: m.slug.clone(), source: OWN.to_owned() }));
    let own_level = model
        .as_ref()
        .and_then(|m| models.iter().find(|l| l.slug == m.value))
        .and_then(|m| m.default_effort.as_deref())
        .and_then(effort_level);
    let effort = said.effort.and_then(|s| effort_level(&s.value).map(|value| Setting { value, source: s.source }));
    CodexDefaults {
        effort: effort.unwrap_or_else(|| Setting { value: own_level.unwrap_or_default(), source: OWN.to_owned() }),
        model,
        approval: Setting { value: approval.to_owned(), source: source.to_owned() },
        sandbox: Setting { value: sandbox.to_owned(), source: source.to_owned() },
        own_sandbox: Sandbox::Unknown,
    }
}

/// What the layers say for a run of the account in `folder`: a chat's, or a
/// run whose folder Luna explicitly trusts (`trust_key`).
/// Every layer is looked at for what Luna cannot read; the model and effort
/// are taken only from those Codex trusts (codex/trust.rs `Decisions`), as
/// they are passed as flags.
fn read(account_path: &str, folder: &str, trust_key: Option<&str>) -> Said {
    read_with_managed(account_path, folder, trust_key, config::managed_layers())
}

fn read_with_managed(account_path: &str, folder: &str, trust_key: Option<&str>, managed: Vec<std::path::PathBuf>) -> Said {
    let mut out = Said { sandbox: Sandbox::Sandboxed, ..Default::default() };
    if account_path.is_empty() {
        return out;
    }
    let Ok(account_file) = config::account_file(account_path) else { return out };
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
            Err(_) => out.closed = true,
        }
    }
    // Managed layers rank above -c. A managed approval policy alone must
    // keep Luna from supplying a reviewer the administrator did not name.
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
                if trusted == Some(true) && source != "managed" {
                    if let Some(s) = take(source, &doc, "model") {
                        out.model = Some(s);
                    }
                    if let Some(s) = take(source, &doc, "model_reasoning_effort") {
                        out.effort = Some(s);
                    }
                }
            }
            Err(_) => out.closed = true,
        }
    }
    out
}

pub(crate) fn chat_mode(account_path: &str, folder: &str, trust_key: Option<&str>) -> Mode {
    read(account_path, folder, trust_key).mode()
}

/// `chat_mode` for a helper, whose folder is trusted for its run.
pub(crate) fn helper_mode(account_path: &str, folder: &str) -> Mode {
    chat_mode(account_path, folder, Some(&super::trust::override_key(folder)))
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

/// An approval and a sandbox as a chat is started in: what Luna runs as it
/// is, `on-failure` as `on-request`, and a `granular` or `profile` a chat of
/// 0.20's first builds recorded as Codex's own; anything else closed, both
/// together, as a layer Luna cannot read closes both.
pub(crate) fn launch_mode(approval: &str, sandbox: &str) -> (String, String) {
    use super::launch::{AUTO_REVIEW, READ_ONLY_NET};
    let approval = match approval.trim().to_lowercase().as_str() {
        a @ ("on-request" | "never" | AUTO_REVIEW | OWN) => Some(a.to_string()),
        "on-failure" => Some("on-request".to_string()),
        "granular" => Some(OWN.to_string()),
        _ => None,
    };
    let sandbox = match sandbox.trim().to_lowercase().as_str() {
        s @ ("read-only" | READ_ONLY_NET | "workspace-write" | "danger-full-access" | OWN) => Some(s.to_string()),
        "profile" => Some(OWN.to_string()),
        _ => None,
    };
    match approval {
        Some(approval) => (approval, sandbox.unwrap_or_else(|| CLOSED_SANDBOX.to_string())),
        None => (CLOSED_APPROVAL.to_string(), CLOSED_SANDBOX.to_string()),
    }
}

/// What a helper of this account in this folder starts with when its spawn
/// names nothing (its folder trusted for its run), for `luna_account_get` and
/// the spawn — off the model list as far as it is known without asking the
/// CLI.
pub(crate) fn helper_defaults(account_path: &str, folder: &str) -> (serde_json::Value, Mode) {
    let said = read(account_path, folder, Some(&super::trust::override_key(folder)));
    let mode = said.mode();
    let d = settle(said, &super::models::models_known(account_path));
    // Only a chat's default is Luna's auto-review.
    let (approval, sandbox) = match mode {
        Mode::AutoReview => (HELPER_APPROVAL.to_owned(), HELPER_SANDBOX.to_owned()),
        _ => (d.approval.value, d.sandbox.value),
    };
    (
        serde_json::json!({
            "model": d.model.map(|m| m.value).filter(|m| model_id(m)),
            "effort": Some(d.effort.value).filter(|e| !e.is_empty()),
            "effortFrom": d.effort.source,
            "approval": approval,
            "approvalFrom": d.approval.source,
            "sandbox": sandbox,
            "sandboxFrom": d.sandbox.source,
            "modeFrom": mode.source(),
        }),
        mode,
    )
}

/// The most a model id `helper_defaults` passes on may run to: Codex's own and a
/// provider's (`gpt-5.5-codex`, `openai/gpt-oss-120b`, `llama3.1:8b`) are
/// far shorter.
const MODEL_ID_MAX: usize = 256;

/// Whether a `model` a config names reads as a model id, and so goes to an
/// agent as one: a project's config is any folder's file, and its text is not
/// to come back whole.
fn model_id(m: &str) -> bool {
    !m.is_empty() && m.len() <= MODEL_ID_MAX && m.chars().all(|c| c.is_ascii_alphanumeric() || "-._:/@+".contains(c))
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

    fn pair(d: &CodexDefaults) -> (&str, &str, &str, &str) {
        (d.approval.value.as_str(), d.approval.source.as_str(), d.sandbox.value.as_str(), d.sandbox.source.as_str())
    }

    const OWN_PAIR: (&str, &str, &str, &str) = (OWN, OWN, OWN, OWN);
    const CLOSED_PAIR: (&str, &str, &str, &str) = ("on-request", "closed", "read-only", "closed");
    const LUNA_PAIR: (&str, &str, &str, &str) = ("auto-review", "luna", "workspace-write", "luna");

    #[test]
    fn every_managed_layer_can_keep_luna_from_adding_its_reviewer() {
        config::use_empty_machine_layers_for_test();
        let root = root("managed-modes");
        let account = root.join("account");
        let policy = root.join("managed_config.toml");
        let higher = root.join("higher.toml");
        let defaults = || settle(read_with_managed(&account.to_string_lossy(), "", None, vec![policy.clone(), higher.clone()]), &[]);
        write(&policy, "approval_policy = \"on-request\"\n");
        assert_eq!(pair(&defaults()), OWN_PAIR);
        write(&higher, "sandbox_mode = \"unsupported\"\n");
        assert_eq!(pair(&defaults()), CLOSED_PAIR);
        write(&higher, "[broken\n");
        assert_eq!(pair(&defaults()), CLOSED_PAIR);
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
        for approval in [Some(OWN), None, Some("on-request"), Some(AUTO_REVIEW)] {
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

    /// A layer naming a supported mode leaves both settings to Codex.
    #[test]
    fn what_luna_can_read_is_codexs_own_and_claims_no_value() {
        config::use_empty_machine_layers_for_test();
        let root = root("own-modes");
        let account = root.join("account");
        let acc = account.to_string_lossy().into_owned();
        std::fs::create_dir_all(&account).unwrap();
        assert_eq!(pair(&resolve(&acc, "", &[])), LUNA_PAIR, "no file");
        write(&account.join("config.toml"), "model_reasoning_effort = \"High\"\n");
        assert_eq!(pair(&resolve(&acc, "", &[])), LUNA_PAIR, "no mode");
        for config in [
            "approvals_reviewer = \"auto_review\"\n",
            "approvals_reviewer = \"guardian_subagent\"\n",
            "approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n",
            "approval_policy = \"On-Failure\"\nsandbox_mode = \"workspace-write\"\n",
            "approval_policy = { granular = { sandbox_approval = true, rules = false, mcp_elicitations = true } }\n",
            "[approval_policy.granular]\nsandbox_approval = false\nrules = true\nmcp_elicitations = false\n",
            "default_permissions = \":workspace\"\n",
            "default_permissions = \"locked-down\"\n",
        ] {
            write(&account.join("config.toml"), config);
            assert_eq!(pair(&resolve(&acc, "", &[])), OWN_PAIR, "{config}");
        }
        let d = resolve(&acc, "", &[]);
        assert!(d.model.is_none(), "no model list, no model");
        assert_eq!(d.effort, Setting { value: String::new(), source: OWN.into() }, "nor an effort");
        assert_eq!(resolve("", "", &[]).effort, d.effort);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The model `helper_defaults` gives an agent is one that reads as a model id, else
    /// none: a config's text does not come back whole.
    #[test]
    fn helper_defaults_pass_on_a_model_only_as_a_model_id() {
        let root = root("model-id");
        let account = root.join("account");
        let acc = account.to_string_lossy().into_owned();
        let (longest, too_long) = ("m".repeat(MODEL_ID_MAX), "m".repeat(MODEL_ID_MAX + 1));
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

    /// Any unreadable layer or unsupported mode gets F15's closed pair,
    /// even when another layer sets a mode or none has a readable mode.
    #[test]
    fn what_luna_cannot_read_is_closed_both() {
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
            assert_eq!(pair(&resolve(&acc, "", &[])), CLOSED_PAIR, "{config}");
        }
        // A file that cannot be read: here a folder where the file should be.
        let _ = std::fs::remove_file(account.join("config.toml"));
        std::fs::create_dir_all(account.join("config.toml")).unwrap();
        assert_eq!(pair(&resolve(&acc, "", &[])), CLOSED_PAIR);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A project layer counts for closing whether or not Codex trusts it:
    /// the closed fallback does not depend on Luna's reading of trust. The
    /// model comes only from layers Codex trusts, as it is passed.
    #[test]
    fn every_project_layer_counts_for_closing_and_trusted_ones_for_the_model() {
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
        let d = resolve(&acc, &dir, &[]);
        assert_eq!((d.model.as_ref().unwrap().value.as_str(), pair(&d)), ("gpt-acc", OWN_PAIR), "untrusted: the account's model");
        let key = toml_edit::Key::new(repo.to_string_lossy().as_ref());
        write(&account.join("config.toml"), &format!("model = \"gpt-acc\"\n[projects.{key}]\ntrust_level = \"trusted\"\n"));
        let d = resolve(&acc, &dir, &[]);
        assert_eq!((d.model.as_ref().unwrap().value.as_str(), pair(&d)), ("gpt-repo", OWN_PAIR), "the repository trusted");
        // An untrusted folder's layer naming what Luna does not know.
        let other = root.join("other");
        write(&other.join(".codex").join("config.toml"), "sandbox_mode = \"wide-open\"\n");
        assert_eq!(pair(&resolve(&acc, &other.to_string_lossy(), &[])), CLOSED_PAIR);
        write(&other.join(".codex").join("config.toml"), "approval_policy = [never\n");
        assert_eq!(pair(&resolve(&acc, &other.to_string_lossy(), &[])), CLOSED_PAIR);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_chat_starts_in_what_luna_runs_or_closed() {
        for (asked, want) in [
            (("never", "danger-full-access"), ("never", "danger-full-access")),
            (("On-Failure", "workspace-write"), ("on-request", "workspace-write")),
            ((OWN, OWN), (OWN, OWN)),
            (("never", OWN), ("never", OWN)),
            (("granular", "profile"), (OWN, OWN)),
            (("auto-review", "whatever"), ("auto-review", "read-only")),
            // An approval Luna does not know closes the sandbox with it.
            (("untrusted", "read-only-net"), ("on-request", "read-only")),
            (("", ""), ("on-request", "read-only")),
            (("{granular={}}", "danger-full-access"), ("on-request", "read-only")),
        ] {
            let (a, s) = launch_mode(asked.0, asked.1);
            assert_eq!((a.as_str(), s.as_str()), want, "{asked:?}");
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
        }
    }

    #[test]
    fn nothing_said_is_codexs_first_model_at_its_own_level() {
        let list = [model("gpt-6-sol", "low"), model("gpt-6-astra", "medium")];
        let d = resolve("", "", &list);
        let m = d.model.unwrap();
        assert_eq!((m.value.as_str(), m.source.as_str()), ("gpt-6-sol", "codex"));
        assert_eq!((d.effort.value.as_str(), d.effort.source.as_str()), ("low", "codex"));

        let root = root("own");
        write(&root.join("config.toml"), "model = \"gpt-6-astra\"\n");
        let d = resolve(&root.to_string_lossy(), "", &list);
        assert_eq!(d.model.unwrap().source, "account");
        assert_eq!(d.effort.value, "medium", "the named model's own level");
        let _ = std::fs::remove_dir_all(&root);
    }
}
