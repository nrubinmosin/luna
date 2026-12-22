//! Where a new chat's model, effort and permission mode come from when nobody
//! has said otherwise: Claude Code's own settings files, read in the CLI's own
//! precedence order.
//!
//! The new-chat dialog shows the resolved values. A call that leaves its
//! permission mode to these files passes no flag for a configured or
//! unreadable mode, and passes Luna's Auto when none is configured.
//!
//! Effort is the CLI's per model (2.1.322, `effort_for` below): `/effort`
//! writes `modelSettings.<model>.effortLevel`, and the account's top-level
//! `effortLevel` speaks only for older models. So it is resolved for each of
//! the account's models, and only for one named by its full id: what the files
//! name, else the model's own default in the catalog, else nothing. For an
//! alias it is always nothing, and no `--effort` goes: which model `opus` is,
//! and so whose level it takes, is the running CLI's to say, and it reads the
//! same files. An update between here and the launch then changes nothing.

pub(crate) use luna_window::dto::CLAUDE_OWN_MODE as OWN_MODE;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One resolved value and the file it came from, so the dialog can say why it
/// is showing what it is showing.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub value: String,
    /// `account` | `project` | `project-local` | `managed` | `stock` | `luna`; for an
    /// effort also `model`, the model's own default in its catalog, or `cli`,
    /// with an empty value: Luna passes none.
    pub source: String,
    /// The key it was read from where that is not the field's plain one: an
    /// effort's `modelSettings.<model>.effortLevel`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl Setting {
    fn new(value: impl Into<String>, source: &str) -> Setting {
        Setting { value: value.into(), source: source.to_owned(), key: None }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Defaults {
    pub model: Setting,
    /// The effort of `model`.
    pub effort: Setting,
    pub permission_mode: Setting,
    /// The effort each of the account's models starts on, by slug: what the
    /// dialog moves to when another model is picked.
    pub effort_by_model: BTreeMap<String, Setting>,
}

/// What a chat starts with when no file says anything Luna can use.
const STOCK_MODEL: &str = "opus";
pub(crate) const LUNA_MODE: &str = "auto";

/// The levels a settings file may name (2.1.322's schema: `effortLevel` is one
/// of these or nothing; `max` and `ultracode` are a session's only).
const SETTINGS_EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];
/// The modes Claude Code takes (2.1.322's list), each read as itself.
/// `defaultMode: auto` starts Claude Code in its own review (2.1.323).
const PERMISSION_MODES: [&str; 6] = ["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"];
/// The mode Claude Code asks for nothing in.
pub(crate) const UNRESTRICTED_MODE: &str = "bypassPermissions";
/// Claude Code's other name for `default` (docs/cli-compatibility.md).
const MANUAL_MODE: &str = "manual";
/// The displayed mode when a file names a mode Luna does not recognize.
const UNKNOWN_PERMISSION_MODE: &str = "default";

/// The models the account's top-level `effortLevel` still speaks for, by their
/// canonical names (2.1.322's list; any other model it reads as named by none).
const LEGACY_MODELS: [&str; 19] = [
    "claude-3-5-haiku",
    "claude-3-5-sonnet",
    "claude-3-7-sonnet",
    "claude-haiku-4-5",
    "claude-sonnet-4-0",
    "claude-sonnet-4-5",
    "claude-sonnet-4-6",
    "claude-sonnet-5",
    "claude-opus-4-0",
    "claude-opus-4-1",
    "claude-opus-4-5",
    "claude-opus-4-6",
    "claude-opus-4-7",
    "claude-opus-4-8",
    "claude-opus-5",
    "claude-fable-5",
    "claude-fable-5-1",
    "claude-mythos-5",
    "claude-mythos-5-1",
];

/// `model` as one of the account's models (claude/models.rs): a slug or full
/// id it lists is that model, by the slug Luna passes on. Otherwise an alias
/// (`opus`), a compound one (`opusplan`) or an id the list does not carry
/// (`claude-sonnet-5[1m]`) names its family plainly enough to match on.
fn model_in(models: &[crate::claude::models::ClaudeModel], raw: &str) -> Option<String> {
    let listed =
        models.iter().find(|m| m.slug.eq_ignore_ascii_case(raw) || m.model_id.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(raw)));
    if let Some(m) = listed {
        return Some(m.slug.clone());
    }
    let v = raw.to_lowercase();
    let families = models.iter().map(|m| m.slug.as_str()).filter(|s| !s.contains('-'));
    families.chain(crate::claude::models::ALIASES).find(|a| v.contains(*a)).map(str::to_owned)
}

fn effort_level(raw: &str) -> Option<String> {
    SETTINGS_EFFORTS.iter().find(|e| **e == raw).map(|e| (*e).to_owned())
}

/// A file's mode as one Claude Code takes; any other said is `default`, so
/// it is never stock (Some for anything said).
fn permission_mode(raw: &str) -> &'static str {
    PERMISSION_MODES.iter().find(|m| **m == raw).copied().unwrap_or(UNKNOWN_PERMISSION_MODE)
}

fn read_mode(source: &str, cfg: &Value) -> Result<Option<Setting>, ()> {
    cfg.pointer("/permissions/defaultMode")
        .map(|raw| raw.as_str().map(|mode| Setting::new(permission_mode(mode.trim()), source)).ok_or(()))
        .transpose()
}

/// No effort of Luna's to pass: Claude Code picks the level.
fn own_effort() -> Setting {
    Setting::new("", "cli")
}

fn luna_mode() -> Setting {
    Setting::new(LUNA_MODE, "luna")
}

impl Setting {
    pub(crate) fn mode_source(&self) -> &'static str {
        if self.source == "luna" {
            "luna"
        } else {
            "cli"
        }
    }
}

/// The value the files settled on, in the spelling Luna passes on, or the
/// stock one when they said nothing usable.
fn settle(said: Option<Setting>, usable: impl Fn(&str) -> Option<String>, stock: &str) -> Setting {
    said.and_then(|s| usable(&s.value).map(|value| Setting { value, ..s })).unwrap_or_else(|| Setting::new(stock, "stock"))
}

/// A Claude Code settings file's object (an account's, a project's or the
/// managed one), read as a plain file within `boundary::SETTINGS_MAX`: one
/// missing, unreadable, too large, not JSON or not an object says nothing.
pub(crate) fn read_settings(path: &Path) -> Option<Value> {
    read_settings_checked(path).ok().flatten()
}

fn read_settings_checked(path: &Path) -> Result<Option<Value>, ()> {
    let Some(raw) = crate::boundary::read_settings_file(path, crate::boundary::SETTINGS_MAX).map_err(|_| ())? else {
        return absent(path);
    };
    let value: Value = serde_json::from_slice(&raw).map_err(|_| ())?;
    value.is_object().then_some(Some(value)).ok_or(())
}

fn absent<T>(path: &Path) -> Result<Option<T>, ()> {
    // An existing but unreadable target (such as a broken link) says nothing
    // about whether the CLI has a permission mode.
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => Err(()),
    }
}

/// The folder of the machine-wide files an administrator can put down, as
/// Claude Code 2.1.318 has it: fixed paths, no environment involved. Highest
/// precedence in the CLI, so its file is read last below.
pub(crate) fn managed_dir() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        r"C:\Program Files\ClaudeCode"
    } else if cfg!(target_os = "macos") {
        "/Library/Application Support/ClaudeCode"
    } else {
        "/etc/claude-code"
    })
}

fn take(source: &str, raw: Option<&Value>) -> Option<Setting> {
    let value = raw?.as_str()?.trim();
    if value.is_empty() {
        return None;
    }
    Some(Setting::new(value, source))
}

/// A model's name as the CLI keys its settings by (2.1.322 `Ej`): an alias or
/// slug the account lists stands for its full id, and the dated, `[1m]`,
/// Bedrock and Vertex spellings of an id are that id.
pub(crate) fn canonical(models: &[crate::claude::models::ClaudeModel], raw: &str) -> String {
    let v = raw.trim().to_lowercase();
    let mut v =
        models.iter().find(|m| m.slug.eq_ignore_ascii_case(&v)).and_then(|m| m.model_id.as_deref()).map_or(v.clone(), str::to_lowercase);
    for window in ["[1m]", "[2m]"] {
        if let Some(cut) = v.strip_suffix(window) {
            v = cut.to_owned();
        }
    }
    if let Some(at) = v.rfind('/') {
        v = v[at + 1..].to_owned();
    }
    if let Some(at) = v.find("anthropic.").filter(|_| v.contains("anthropic.claude-")) {
        v = v[at + "anthropic.".len()..].to_owned();
    }
    if let Some(at) = v.find('@') {
        v.truncate(at);
    }
    if let Some(at) = v.rfind("-v").filter(|at| v.len() > at + 2 && v[at + 2..].chars().all(|c| c.is_ascii_digit() || c == ':')) {
        v.truncate(at);
    }
    if let Some(at) = v.rfind('-').filter(|at| v.len() - at == 9 && v[at + 1..].chars().all(|c| c.is_ascii_digit())) {
        v.truncate(at);
    }
    v
}

/// Whether the account's top-level `effortLevel` speaks for a model: one of the
/// CLI's older models, or a name it cannot read as `claude-<family>-<version>`.
fn legacy_model(canonical: &str) -> bool {
    let mut parts = canonical.split('-');
    let standard =
        parts.next() == Some("claude") && parts.next().is_some_and(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_lowercase())) && {
            let rest: Vec<&str> = parts.collect();
            !rest.is_empty() && rest.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        };
    LEGACY_MODELS.contains(&canonical) || !standard
}

/// The models whose launch effort the CLI holds against the account's
/// top-level `effortLevel`, on an account first started before it noted its
/// first version (2.1.322 `He`): its `.claude.json` has no `firstStartVersion`.
fn pinned(account_path: &str) -> Vec<&'static str> {
    // The CLI's own state, not a settings file, read whole as the CLI's
    // other state files are: it grows with the account's projects, past
    // what a settings file is held to (`boundary::SETTINGS_MAX`).
    let raw = std::fs::read_to_string(Path::new(account_path).join(".claude.json")).ok();
    let Some(cfg) = raw.and_then(|r| serde_json::from_str::<Value>(&r).ok()).filter(Value::is_object) else { return Vec::new() };
    if cfg.get("firstStartVersion").is_some() {
        return Vec::new();
    }
    let unpinned = |key: &str| cfg.get(key).and_then(Value::as_bool) == Some(true);
    [
        ("unpinOpus47LaunchEffort", "claude-opus-4-7"),
        ("unpinOpus48LaunchEffort", "claude-opus-4-8"),
        ("unpinFable5LaunchEffort", "claude-fable-5"),
    ]
    .into_iter()
    .filter(|(key, _)| !unpinned(key))
    .map(|(_, model)| model)
    .collect()
}

/// One settings file's say on effort.
struct EffortFile {
    source: &'static str,
    /// Its top-level `effortLevel`, where it names a level.
    top: Option<String>,
    /// Its `modelSettings`: canonical name, the key as written, the level.
    by_model: Vec<(String, String, String)>,
}

impl EffortFile {
    fn read(source: &'static str, cfg: &Value) -> EffortFile {
        let top = cfg.get("effortLevel").and_then(Value::as_str).and_then(effort_level);
        let mut by_model: Vec<(String, String, String)> = Vec::new();
        for (key, entry) in cfg.get("modelSettings").and_then(Value::as_object).into_iter().flatten() {
            let Some(level) = entry.get("effortLevel").and_then(Value::as_str).and_then(effort_level) else { continue };
            let name = canonical(&[], key);
            // Two spellings of one model: the canonical one wins, else the first.
            match by_model.iter_mut().find(|(n, _, _)| *n == name) {
                Some(slot) if *key == name => *slot = (name, key.clone(), level),
                Some(_) => {}
                None => by_model.push((name, key.clone(), level)),
            }
        }
        EffortFile { source, top, by_model }
    }
}

/// The effort the settings files give a model, as Claude Code 2.1.322 resolves
/// it (`FZe`, `Yko`): from the highest file down, the first that names one for
/// the model in `modelSettings`, or names a top-level `effortLevel` and is not
/// the account's own; else the account's top-level one, for an older model
/// only and not one whose launch effort is held (`pinned`). A key that is an
/// alias of the model's family (`modelSettings.opus`) may or may not mean it,
/// which is the CLI's to say (`own_effort`). None: nothing does, and the model
/// runs at its own default.
fn effort_for(files: &[EffortFile], pinned: &[&str], name: &str) -> Option<Setting> {
    for f in files.iter().rev() {
        if let Some((_, key, level)) = f.by_model.iter().find(|(n, _, _)| n == name) {
            return Some(Setting { key: Some(format!("modelSettings.{key}.effortLevel")), ..Setting::new(level.clone(), f.source) });
        }
        if f.by_model.iter().any(|(n, _, _)| alias_of_family(n, name)) {
            return Some(own_effort());
        }
        if let (Some(level), false) = (&f.top, f.source == "account") {
            return Some(Setting::new(level.clone(), f.source));
        }
    }
    let account = files.iter().find(|f| f.source == "account")?;
    let level = account.top.as_ref().filter(|_| legacy_model(name) && !pinned.contains(&name))?;
    Some(Setting::new(level.clone(), "account"))
}

/// A canonical name that is a model's full id, not an alias, bare (`opus`) or
/// compound (`opusplan`), nor a name of a provider's or a gateway's own.
fn full_id(canonical: &str) -> bool {
    canonical.starts_with("claude-")
}

/// Whether the key `key` is an alias of the family of the full id `name`.
fn alias_of_family(key: &str, name: &str) -> bool {
    !full_id(key) && name.split('-').skip(1).any(|part| part.bytes().all(|b| b.is_ascii_lowercase()) && key.contains(part))
}

/// What the files say of effort, and the account's catalog for the defaults.
struct Efforts {
    files: Vec<EffortFile>,
    pinned: Vec<&'static str>,
    catalog: Vec<crate::claude::models::ClaudeModel>,
}

impl Efforts {
    /// The effort a chat on `model`, as `--model` is given it, starts on: for
    /// a full id what the files give it, else its default in the catalog; else
    /// the CLI's to pick.
    fn of(&self, model: &str) -> Setting {
        let name = canonical(&[], model);
        if !full_id(&name) {
            return own_effort();
        }
        effort_for(&self.files, &self.pinned, &name).unwrap_or_else(|| {
            let listed = self.catalog.iter().find(|m| m.model_id.as_deref().is_some_and(|id| canonical(&[], id) == name));
            listed.and_then(|m| m.default_effort.as_deref()).map_or_else(own_effort, |level| Setting::new(level, "model"))
        })
    }
}

/// The managed base file is followed by its nonhidden JSON drop-ins in
/// filename order (Claude Code 2.1.330). An unreadable directory leaves the
/// permission choice to Claude just like an unreadable file.
fn managed_dropins(dir: &Path) -> Result<Vec<PathBuf>, ()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return absent(dir).map(Option::unwrap_or_default),
        Err(_) => return Err(()),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| ())?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || !name.ends_with(".json") {
            continue;
        }
        let kind = entry.file_type().map_err(|_| ())?;
        if kind.is_file() || kind.is_symlink() {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

fn read_layers(account_path: &str, folder: &str, managed: &Path, mut read: impl FnMut(&'static str, &Value)) -> Setting {
    let dropins = managed_dropins(&managed.join("managed-settings.d"));
    let mut unsure = dropins.is_err();
    let mut mode = None;
    for (source, path, other_defaults) in layer_files(account_path, folder, managed, dropins.unwrap_or_default()) {
        match read_settings_checked(&path) {
            Ok(Some(cfg)) => {
                match read_mode(source, &cfg) {
                    Ok(Some(value)) => mode = Some(value),
                    Ok(None) => {}
                    Err(()) => unsure = true,
                }
                if other_defaults {
                    read(source, &cfg);
                }
            }
            Ok(None) => {}
            Err(()) => unsure = true,
        }
    }
    if unsure {
        Setting::new(OWN_MODE, "cli")
    } else {
        mode.unwrap_or_else(luna_mode)
    }
}

/// The settings files that may name a mode, lowest precedence first: every one
/// that has something to say overwrites what the one before it said. The
/// account folder is the CLI's user scope (it is the CLAUDE_CONFIG_DIR its
/// sessions run with), then the project's own two files, then the managed one
/// and its drop-ins, read for permission mode only (the `false`).
fn layer_files(account_path: &str, folder: &str, managed: &Path, dropins: Vec<PathBuf>) -> Vec<(&'static str, PathBuf, bool)> {
    let mut files = Vec::new();
    if !account_path.is_empty() {
        files.push(("account", Path::new(account_path).join("settings.json"), true));
    }
    if !folder.is_empty() {
        let dot = Path::new(folder).join(".claude");
        files.push(("project", dot.join("settings.json"), true));
        files.push(("project-local", dot.join("settings.local.json"), true));
    }
    files.push(("managed", managed.join("managed-settings.json"), true));
    files.extend(dropins.into_iter().map(|file| ("managed", file, false)));
    files
}

pub(crate) fn chat_mode(account_path: &str, folder: &str) -> Setting {
    read_layers(account_path, folder, &managed_dir(), |_, _| {})
}

/// The mode the settings files name, for whether a session left to them runs
/// unrestricted (agents/authority.rs).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Configured {
    /// No file names one.
    Unset,
    /// The mode in the file's own word, which Claude Code takes, and the file.
    Mode(String, PathBuf),
    /// A file that will not read, or names a mode Luna does not know: what it
    /// says of it, and the file.
    Unknown(String, PathBuf),
}

impl Configured {
    /// Nothing read rules out that it is `bypassPermissions`.
    pub(crate) fn may_be_unrestricted(&self) -> bool {
        match self {
            Configured::Unset => false,
            Configured::Mode(mode, _) => mode == UNRESTRICTED_MODE,
            Configured::Unknown(..) => true,
        }
    }

    pub(crate) fn is_unrestricted(&self) -> bool {
        matches!(self, Configured::Mode(mode, _) if mode == UNRESTRICTED_MODE)
    }
}

/// The most of a settings file's own word that goes into a message.
const MODE_WORD_MAX: usize = 64;

pub(crate) fn configured_mode(account_path: &str, folder: &str) -> Configured {
    configured_mode_under(account_path, folder, &managed_dir())
}

/// `configured_mode`, the machine's managed files under `managed`. A file
/// that will not read leaves the whole unknown, as in `read_layers`: Claude
/// Code may read what Luna could not.
fn configured_mode_under(account_path: &str, folder: &str, managed: &Path) -> Configured {
    let dropins = managed.join("managed-settings.d");
    let Ok(more) = managed_dropins(&dropins) else {
        return Configured::Unknown("managed settings Luna cannot read".into(), dropins);
    };
    let mut said = Configured::Unset;
    for (_, path, _) in layer_files(account_path, folder, managed, more) {
        let cfg = match read_settings_checked(&path) {
            Ok(Some(cfg)) => cfg,
            Ok(None) => continue,
            Err(()) => return Configured::Unknown("settings Luna cannot read".into(), path),
        };
        let Some(raw) = cfg.pointer("/permissions/defaultMode") else { continue };
        let Some(raw) = raw.as_str() else { return Configured::Unknown("a permissions.defaultMode that is no text".into(), path) };
        let mode = raw.trim();
        said = if mode == MANUAL_MODE || PERMISSION_MODES.contains(&mode) {
            Configured::Mode(mode.to_owned(), path)
        } else {
            let word: String = mode.chars().filter(|c| c.is_ascii_graphic()).take(MODE_WORD_MAX).collect();
            Configured::Unknown(format!("permissionMode {word}, which Luna does not know"), path)
        };
    }
    said
}

#[cfg(test)]
pub(crate) fn managed_mode_for_test() -> bool {
    chat_mode("", "").source != "luna"
}

fn resolve(account_path: &str, folder: &str) -> (Defaults, Efforts) {
    // What the files name is held to the account's list; read off disk only,
    // the CLI is not asked for it here.
    let (listed, catalog) = if account_path.is_empty() {
        Default::default()
    } else {
        (crate::claude::models::models_known(account_path), crate::claude::models::catalog_models(account_path))
    };
    let mut model = None;
    let mut effort_files = Vec::new();
    let mode = read_layers(account_path, folder, &managed_dir(), |source, cfg| {
        if let Some(s) = take(source, cfg.get("model")) {
            model = Some(s);
        }
        effort_files.push(EffortFile::read(source, cfg));
    });
    let efforts = Efforts { files: effort_files, pinned: if account_path.is_empty() { Vec::new() } else { pinned(account_path) }, catalog };
    let model = settle(model, |raw| model_in(&listed, raw), STOCK_MODEL);
    let defaults = Defaults {
        effort: efforts.of(&model.value),
        effort_by_model: listed.iter().map(|m| (m.slug.clone(), efforts.of(&m.slug))).collect(),
        model,
        permission_mode: mode,
    };
    (defaults, efforts)
}

pub fn claude_defaults(account_path: String, folder: String) -> Defaults {
    resolve(&account_path, &folder).0
}

/// The same as the flags a helper would be spawned with, for `luna_account_get`:
/// `effortByModel` is the effort it gets on each model it may ask for; null,
/// or a model left out there, is the CLI's to pick, an alias's always.
pub fn flags(account_path: &str, folder: &str) -> Value {
    let d = claude_defaults(account_path.to_owned(), folder.to_owned());
    let by_model: serde_json::Map<String, Value> =
        d.effort_by_model.into_iter().filter(|(_, s)| !s.value.is_empty()).map(|(m, s)| (m, Value::String(s.value))).collect();
    serde_json::json!({
        "model": d.model.value,
        "effort": Some(d.effort.value).filter(|e| !e.is_empty()),
        "effortByModel": by_model,
        "permissionMode": d.permission_mode.value,
        "modeFrom": d.permission_mode.mode_source(),
    })
}

/// The effort a helper on `model` starts on when its spawn names none, empty
/// where the CLI is to pick.
pub fn effort_of(account_path: &str, folder: &str, model: &str) -> String {
    resolve(account_path, folder).1.of(model).value
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::claude::models::ClaudeModel;

    fn write(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    #[test]
    fn project_settings_win_over_the_account() {
        let root = std::env::temp_dir().join(format!("luna-defaults-{}", std::process::id()));
        let account = root.join("account");
        let folder = root.join("project");
        write(
            &account.join("settings.json"),
            r#"{ "model": "opus", "effortLevel": "xhigh",
                 "permissions": { "defaultMode": "bypassPermissions" } }"#,
        );
        write(&folder.join(".claude").join("settings.json"), r#"{ "model": "sonnet" }"#);

        let catalog = account.join("cache").join("model-catalog").join("org-user-cc.json");
        write(&catalog, include_str!("testdata/model-catalog-2.1.322.json"));
        let d = claude_defaults(account.to_string_lossy().into_owned(), folder.to_string_lossy().into_owned());
        assert_eq!(d.model.value, "sonnet");
        assert_eq!(d.model.source, "project");
        // Untouched by the project file, so the account still answers for them.
        assert_eq!(d.effort_by_model["claude-opus-4-7"], Setting::new("xhigh", "account"));
        assert_eq!(d.permission_mode.source, "account");
        // The main models go by alias: their level is the CLI's.
        assert_eq!((&d.effort, &d.effort_by_model["opus"]), (&own_effort(), &own_effort()));

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A project's settings file past the cap is read as one that does not
    /// parse: it says nothing, and the account's file still answers. On Unix
    /// a FIFO in the project's local file's place, with no writer, does not
    /// hold the dialog's defaults up.
    #[test]
    fn a_project_settings_file_too_large_or_no_file_says_nothing() {
        let root = std::env::temp_dir().join(format!("luna-defaults-bounded-{}", std::process::id()));
        let (account, folder) = (root.join("account"), root.join("project"));
        write(&account.join("settings.json"), r#"{ "model": "opus" }"#);
        write(&folder.join(".claude").join("settings.json"), &oversized(r#"{ "model": "sonnet", "pad": "#));
        #[cfg(unix)]
        mkfifo(&folder.join(".claude").join("settings.local.json"));
        let (a, f) = (account.to_string_lossy().into_owned(), folder.to_string_lossy().into_owned());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(claude_defaults(a, f));
        });
        let d = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("answered without waiting on a FIFO");
        if d.model.source != "managed" {
            assert_eq!((d.model.value.as_str(), d.model.source.as_str()), ("opus", "account"));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `head` and then a JSON string past `boundary::SETTINGS_MAX`, closing
    /// the object: a file valid but for its size.
    pub(crate) fn oversized(head: &str) -> String {
        format!(r#"{head}"{}" }}"#, " ".repeat(crate::boundary::SETTINGS_MAX as usize))
    }

    /// A FIFO at `path`, with no writer.
    #[cfg(unix)]
    pub(crate) fn mkfifo(path: &Path) {
        let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }

    #[test]
    fn values_come_out_settled_or_stock() {
        let root = std::env::temp_dir().join(format!("luna-defaults-settled-{}", std::process::id()));
        let account = root.join("account");
        write(
            &account.join("settings.json"),
            r#"{ "model": "claude-Sonnet-5-5[1m]", "effortLevel": "turbo",
                 "modelSettings": { "sonnet": { "effortLevel": "High" } },
                 "permissions": { "defaultMode": "Turbo" } }"#,
        );
        let d = claude_defaults(account.to_string_lossy().into_owned(), String::new());
        // A managed file on the machine may have its own say over any of them.
        if d.model.source != "managed" {
            assert_eq!((d.model.value.as_str(), d.model.source.as_str()), ("sonnet", "account"), "a full id names its alias");
        }
        // Neither is one the CLI takes: nothing was said, and Luna adds none.
        if d.effort.source != "managed" {
            assert_eq!(d.effort, own_effort());
        }
        // A mode Luna does not know is the least, not the stock bypass.
        if !matches!(d.permission_mode.source.as_str(), "managed" | "cli") {
            assert_eq!((d.permission_mode.value.as_str(), d.permission_mode.source.as_str()), ("default", "account"));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The CLI's modes are read as written. Without a mode, Luna supplies Auto.
    #[test]
    fn a_settings_file_mode_is_displayed_and_missing_mode_uses_auto() {
        for mode in PERMISSION_MODES {
            assert_eq!(permission_mode(mode), mode);
        }
        for other in ["manual", "BypassPermissions", "yolo"] {
            assert_eq!(permission_mode(other), "default", "{other}");
        }
        let root = std::env::temp_dir().join(format!("luna-defaults-dontask-{}", std::process::id()));
        let account = root.join("account");
        write(&account.join("settings.json"), r#"{ "permissions": { "defaultMode": "dontAsk" } }"#);
        let d = claude_defaults(account.to_string_lossy().into_owned(), String::new());
        if !matches!(d.permission_mode.source.as_str(), "managed" | "cli") {
            assert_eq!((d.permission_mode.value.as_str(), d.permission_mode.source.as_str()), ("dontAsk", "account"));
            assert_eq!(flags(&account.to_string_lossy(), "")["permissionMode"], "dontAsk");
        }
        write(&account.join("settings.json"), r#"{ "permissions": {} }"#);
        let d = claude_defaults(account.to_string_lossy().into_owned(), String::new());
        if !matches!(d.permission_mode.source.as_str(), "managed" | "cli") {
            assert_eq!(d.permission_mode, luna_mode());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Auto can come from settings or Luna, which determines whether to pass it.
    #[test]
    fn a_settings_files_auto_mode_is_read_as_auto() {
        let root = std::env::temp_dir().join(format!("luna-defaults-auto-{}", std::process::id()));
        let account = root.join("account");
        write(&account.join("settings.json"), r#"{ "permissions": { "defaultMode": "auto" } }"#);
        let d = claude_defaults(account.to_string_lossy().into_owned(), String::new());
        if !matches!(d.permission_mode.source.as_str(), "managed" | "cli") {
            assert_eq!((d.permission_mode.value.as_str(), d.permission_mode.source.as_str()), ("auto", "account"));
        }
        assert_eq!(permission_mode("auto"), "auto");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn no_account_and_no_folder_reads_neither() {
        // The machine-wide file is still consulted — it is the one scope that
        // does not depend on either argument — so this asserts on the source
        // rather than on emptiness, which would fail on a managed machine.
        let d = claude_defaults(String::new(), String::new());
        assert!(d.model.source == "managed" || d.model.source == "stock", "{}", d.model.source);
        assert_eq!(d.effort, own_effort());
        assert!(matches!(d.permission_mode.source.as_str(), "managed" | "cli") || d.permission_mode == luna_mode());
    }

    #[test]
    fn a_managed_dropin_can_set_the_mode_and_unreadable_layers_leave_it_to_claude() {
        let root = std::env::temp_dir().join(format!("luna-claude-managed-mode-{}", std::process::id()));
        let managed = root.join("policy");
        let account = root.join("account");
        let account_file = account.join("settings.json");
        let dropins = managed.join("managed-settings.d");
        let mode = || read_layers(&account.to_string_lossy(), "", &managed, |_, _| {});
        assert_eq!(mode(), luna_mode());
        write(&managed.join("managed-settings.json"), r#"{ "permissions": { "defaultMode": "acceptEdits" } }"#);
        write(&dropins.join("10-early.json"), r#"{ "permissions": { "defaultMode": "auto" } }"#);
        write(&dropins.join("20-late.json"), r#"{ "permissions": { "defaultMode": "plan" } }"#);
        write(&dropins.join(".ignored.json"), "not json");
        assert_eq!(mode(), Setting::new("plan", "managed"));
        write(&account_file, "{broken");
        assert_eq!(mode(), Setting::new(OWN_MODE, "cli"));
        write(&account_file, r#"{ "permissions": { "defaultMode": false } }"#);
        assert_eq!(mode(), Setting::new(OWN_MODE, "cli"));
        std::fs::remove_file(account_file).unwrap();
        write(&dropins.join("30-invalid.json"), "{broken");
        assert_eq!(mode(), Setting::new(OWN_MODE, "cli"));
        let _ = std::fs::remove_dir_all(root);
    }

    fn model(slug: &str, id: Option<&str>, default_effort: Option<&str>) -> ClaudeModel {
        ClaudeModel {
            slug: slug.into(),
            model_id: id.map(str::to_owned),
            display_name: slug.into(),
            default_effort: default_effort.map(str::to_owned),
            efforts: SETTINGS_EFFORTS.iter().map(|e| (*e).to_owned()).collect(),
            effort_hints: Default::default(),
            more: false,
        }
    }

    fn efforts(files: &[(&'static str, &str)], pinned: Vec<&'static str>) -> Efforts {
        let catalog = vec![
            model("opus", Some("claude-opus-5-5"), Some("medium")),
            model("sonnet", Some("claude-sonnet-5-5"), Some("high")),
            model("claude-opus-4-7", Some("claude-opus-4-7"), Some("max")),
            model("claude-sonnet-4-6", Some("claude-sonnet-4-6"), Some("high")),
        ];
        let files = files.iter().map(|(source, body)| EffortFile::read(source, &serde_json::from_str(body).unwrap())).collect();
        Efforts { files, pinned, catalog }
    }

    /// Whatever the files and the catalog say of it: the CLI that runs says
    /// which model it is, and reads the same files.
    #[test]
    fn an_alias_is_given_no_effort() {
        let named = r#"{ "effortLevel": "low", "modelSettings": { "claude-opus-5-5": { "effortLevel": "xhigh" }, "opus": { "effortLevel": "high" } } }"#;
        for files in [vec![], vec![("account", named)], vec![("project", named)]] {
            for alias in ["opus", "Opus", "opus[1m]", "opusplan", "sonnet", "my-proxy-model"] {
                assert_eq!(efforts(&files, vec![]).of(alias), own_effort(), "{alias}");
            }
        }
    }

    /// As /effort left it on an account (2.1.322): the level under
    /// `modelSettings` for the model it was set on, the old top-level one
    /// beside it. That speaks for older models only; a current one nothing
    /// names runs at its own default.
    #[test]
    fn effort_is_the_clis_per_model_and_the_accounts_top_level_is_for_older_models() {
        let e = efforts(
            &[("account", r#"{ "effortLevel": "medium", "modelSettings": { "claude-opus-5-5": { "effortLevel": "high" } } }"#)],
            vec![],
        );
        let opus = e.of("claude-opus-5-5");
        assert_eq!((opus.value.as_str(), opus.source.as_str()), ("high", "account"));
        assert_eq!(opus.key.as_deref(), Some("modelSettings.claude-opus-5-5.effortLevel"));
        assert_eq!(e.of("claude-opus-5-5-20261001[1m]"), opus, "its dated and [1m] spellings are the model");
        assert_eq!(e.of("claude-sonnet-5-5"), Setting::new("high", "model"), "not an older model: its catalog's default");
        assert_eq!(e.of("claude-sonnet-4-6"), Setting::new("medium", "account"), "an older model: the account's top level");
        assert_eq!(e.of("claude-opus-4-7"), Setting::new("medium", "account"));
        // Held at its launch effort on an account older than `firstStartVersion`.
        let held = efforts(&[("account", r#"{ "effortLevel": "medium" }"#)], vec!["claude-opus-4-7"]);
        assert_eq!(held.of("claude-opus-4-7"), Setting::new("max", "model"), "the catalog's word as it is");
        // Nothing anywhere and not in the catalog: the CLI's to pick.
        assert_eq!(efforts(&[], vec![]).of("claude-mythos-6"), own_effort());
    }

    /// From the highest file down, the first with a word for the model: its own
    /// level, or a top-level one of a file that is not the account's.
    #[test]
    fn a_higher_files_top_level_effort_beats_a_lower_files_per_model_one() {
        let (opus, sonnet) = ("claude-opus-5-5", "claude-sonnet-5-5");
        let e = efforts(
            &[
                ("account", r#"{ "modelSettings": { "claude-opus-5-5": { "effortLevel": "low" }, "sonnet": { "effortLevel": "low" } } }"#),
                ("project", r#"{ "effortLevel": "medium" }"#),
                ("project-local", r#"{ "modelSettings": { "claude-sonnet-5-5": { "effortLevel": "xhigh" } } }"#),
            ],
            vec![],
        );
        assert_eq!(e.of(opus), Setting::new("medium", "project"));
        assert_eq!(e.of(sonnet).value, "xhigh");
        assert_eq!(e.of(sonnet).source, "project-local");
        // A project's top level speaks for every model, the newer ones too.
        assert_eq!(e.of("claude-mythos-6"), Setting::new("medium", "project"));
        // `max` is a session's only: a file naming it says nothing.
        let max = efforts(
            &[("managed", r#"{ "effortLevel": "max", "modelSettings": { "claude-opus-5-5": { "effortLevel": "max" } } }"#)],
            vec![],
        );
        assert_eq!(max.of(opus), Setting::new("medium", "model"));
    }

    /// A level keyed by an alias is the family's current model's, whichever
    /// that is to the CLI: not passed to a full id, nor passed over.
    #[test]
    fn a_level_keyed_by_an_alias_leaves_the_familys_models_to_the_cli() {
        let e = efforts(&[("account", r#"{ "modelSettings": { "opus": { "effortLevel": "xhigh" } } }"#)], vec![]);
        assert_eq!(e.of("claude-opus-5-5"), own_effort());
        assert_eq!(e.of("claude-sonnet-5-5"), Setting::new("high", "model"), "another family's is not touched");
    }

    #[test]
    fn two_spellings_of_one_model_in_a_file_keep_the_canonical_one() {
        let e = efforts(
            &[(
                "account",
                r#"{ "modelSettings": { "opus": { "effortLevel": "low" }, "claude-opus-5-5": { "effortLevel": "xhigh" }, "Claude-Opus-5-5[1m]": { "effortLevel": "medium" } } }"#,
            )],
            vec![],
        );
        assert_eq!(e.of("claude-opus-5-5").value, "xhigh");
    }

    #[test]
    fn names_read_as_the_cli_keys_them() {
        let models = vec![model("opus", Some("claude-opus-5-5"), None)];
        for raw in [
            "opus",
            "claude-opus-5-5",
            "claude-opus-5-5-20261001",
            "claude-opus-5-5[1m]",
            "us.anthropic.claude-opus-5-5-v1:0",
            "claude-opus-5-5@20261001",
        ] {
            assert_eq!(canonical(&models, raw), "claude-opus-5-5", "{raw}");
        }
        assert!(legacy_model("claude-opus-4-7") && legacy_model("my-proxy-model") && !legacy_model("claude-opus-5-5"));
    }

    #[test]
    fn an_account_older_than_its_first_start_version_holds_launch_efforts() {
        let root = std::env::temp_dir().join(format!("luna-defaults-pinned-{}", std::process::id()));
        write(&root.join(".claude.json"), r#"{ "unpinOpus48LaunchEffort": true }"#);
        assert_eq!(pinned(&root.to_string_lossy()), vec!["claude-opus-4-7", "claude-fable-5"]);
        write(&root.join(".claude.json"), r#"{ "firstStartVersion": "2.1.322" }"#);
        assert!(pinned(&root.to_string_lossy()).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
