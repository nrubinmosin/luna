//! What Claude Code's own settings files say of a session's model, effort and
//! permission mode, read in the CLI's own precedence order.
//!
//! For a chat that is only for show (`claude_defaults`): each as the highest
//! file has it, in the file's words, or nothing. Luna passes a chat what the
//! person named and leaves the rest to Claude Code, which reads the same
//! files. A helper that names no mode uses the files' own (`helper_mode`,
//! docs/adr/0046-authority-is-one-bit.md), and Luna's Auto where none names
//! one.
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

/// One value and the file it came from, so the dialog can say why it is
/// showing what it is showing.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub value: String,
    /// `account` | `project` | `project-local` | `managed`; for an effort
    /// also `model`, the model's own default in its catalog, or `cli`,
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
    /// This and the mode: None where no file sets it.
    pub model: Option<Setting>,
    /// The effort of `model`.
    pub effort: Setting,
    pub permission_mode: Option<Setting>,
    /// Some file lets a tool go unasked, whatever the mode asks before
    /// (`lets_go`).
    pub allow_rules: bool,
    /// A file Luna could not read, so what it sets is not here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread: Option<String>,
    /// The effort each of the account's models starts on, by full id: what
    /// the dialog shows when another model is picked.
    pub effort_by_model: BTreeMap<String, Setting>,
}

/// What a helper runs in where no file names a mode (ADR-0046).
pub(crate) const LUNA_MODE: &str = "auto";

/// The levels a settings file may name (2.1.322's schema: `effortLevel` is one
/// of these or nothing; `max` and `ultracode` are a session's only).
const SETTINGS_EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];
/// The modes Claude Code takes (2.1.322's list), each read as itself.
/// `defaultMode: auto` starts Claude Code in its own review (2.1.323).
const PERMISSION_MODES: [&str; 6] = ["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"];
/// The mode Claude Code asks for nothing in.
pub(crate) const UNRESTRICTED_MODE: &str = "bypassPermissions";
/// Claude Code's own review, `defaultMode: auto`.
const AUTO_MODE: &str = "auto";
/// The mode Claude Code asks in, Manual on its screen.
const DEFAULT_MODE: &str = "default";
/// Claude Code's other name for `default` (docs/cli-compatibility.md).
const MANUAL_MODE: &str = "manual";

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

fn effort_level(raw: &str) -> Option<String> {
    SETTINGS_EFFORTS.iter().find(|e| **e == raw).map(|e| (*e).to_owned())
}

/// A setting's text as a person and an agent are shown it: a project's file
/// is any folder's, so its word does not come through whole.
fn word(raw: &str) -> String {
    raw.trim().chars().filter(|c| c.is_ascii_graphic()).take(WORD_MAX).collect()
}

/// What a file's `permissions.defaultMode` says, in its own word. Err: it is
/// no text, or text that is no plain word.
fn read_mode(source: &str, cfg: &Value) -> Result<Option<Setting>, ()> {
    let Some(raw) = cfg.pointer("/permissions/defaultMode") else { return Ok(None) };
    let mode = raw.as_str().filter(|raw| word(raw) == *raw).ok_or(())?;
    Ok(Some(Setting::new(mode, source)))
}

/// Whether a file has something go without being asked for: a rule under
/// `permissions.allow`, which Claude Code takes together from all its files,
/// or `sandbox.autoAllowBashIfSandboxed`, off where no file turns it on
/// (2.1.357).
fn lets_go(cfg: &Value) -> bool {
    cfg.pointer("/permissions/allow").and_then(Value::as_array).is_some_and(|rules| !rules.is_empty())
        || cfg.pointer("/sandbox/autoAllowBashIfSandboxed") == Some(&Value::Bool(true))
}

/// Whether it is a mode Luna knows Claude Code to take.
fn is_mode(word: &str) -> bool {
    word == MANUAL_MODE || PERMISSION_MODES.contains(&word)
}

/// Claude Code also takes a `defaultMode` outside `permissions`, in the
/// account's and the managed files, but only one that says `default`, and only
/// where no other word is in force (2.1.354, docs/cli-compatibility.md).
fn read_outer_default(source: &str, cfg: &Value) -> Option<Setting> {
    let mode = cfg.get("defaultMode")?.as_str()?;
    (matches!(source, "account" | "managed") && [DEFAULT_MODE, MANUAL_MODE].contains(&mode)).then(|| Setting::new(mode, source))
}

/// No effort of Luna's to pass: Claude Code picks the level.
fn own_effort() -> Setting {
    Setting::new("", "cli")
}

/// A Claude Code settings file's object (an account's, a project's or the
/// managed one), read as a plain file within `boundary::SETTINGS_MAX`: one
/// missing, unreadable, too large, not JSON or not an object says nothing.
pub(crate) fn read_settings(path: &Path) -> Option<Value> {
    read_settings_checked(path).ok().flatten()
}

pub(super) fn read_settings_checked(path: &Path) -> Result<Option<Value>, ()> {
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

    /// `over` merged into this one, key by key: the managed files are one
    /// layer to Claude Code.
    fn merge(&mut self, over: EffortFile) {
        self.top = over.top.or(self.top.take());
        self.by_model.retain(|(name, _, _)| !over.by_model.iter().any(|(n, _, _)| n == name));
        self.by_model.extend(over.by_model);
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

/// What the files come to for a permission mode.
#[derive(Debug, Default, PartialEq)]
struct Modes {
    /// The mode Claude Code goes by (`in_force`), and its file. A word that is
    /// no mode is not here: Claude Code drops it, and the file below goes
    /// (2.1.354, docs/cli-compatibility.md).
    said: Option<(Setting, PathBuf)>,
    /// The word in its place that is no mode Luna knows. A Claude Code that
    /// knows it goes by it.
    unknown: Option<(Setting, PathBuf)>,
    /// The first file that will not read.
    unread: Option<PathBuf>,
    /// The first whose mode is no word (`read_mode`).
    odd: Option<PathBuf>,
}

impl Modes {
    /// What the mode is, is Claude Code's to say.
    fn unsure(&self) -> bool {
        self.unread.is_some() || self.odd.is_some() || self.unknown.is_some()
    }

    /// The same for whether a session left to it runs unrestricted. A file
    /// that will not read leaves the whole unknown: Claude Code may read what
    /// Luna could not.
    fn configured(self) -> Configured {
        if let Some(file) = self.unread {
            return Configured::Unknown("settings Luna cannot read".into(), file);
        }
        if let Some(file) = self.odd {
            return Configured::Unknown("a permissions.defaultMode that is no mode's name".into(), file);
        }
        if let Some((s, file)) = self.unknown {
            return Configured::Unknown(format!("permissionMode {}, which Luna does not know", s.value), file);
        }
        self.said.map_or(Configured::Unset, |(s, file)| Configured::Mode(s.value, file))
    }
}

/// Which of the files' words, lowest first, Claude Code goes by: the highest
/// file's. But `auto` and `bypassPermissions` it takes from the account's and
/// the managed settings alone. Where the word that would win is one of them
/// in the project's own files, it goes by the account's, past any other word
/// of the project's; and an `auto` it ignores over the account's
/// `bypassPermissions` leaves it with neither. The project being trusted or
/// not makes no difference (2.1.354, docs/cli-compatibility.md). None: no
/// word is in force, and Claude Code starts as with none set, never
/// unrestricted.
fn in_force(mut said: Vec<(Setting, PathBuf)>) -> Option<(Setting, PathBuf)> {
    let won = said.pop()?;
    let of_project = matches!(won.0.source.as_str(), "project" | "project-local");
    if !of_project || ![AUTO_MODE, UNRESTRICTED_MODE].contains(&won.0.value.as_str()) {
        return Some(won);
    }
    let account = said.into_iter().find(|(s, _)| s.source == "account")?;
    (won.0.value != AUTO_MODE || account.0.value != UNRESTRICTED_MODE).then_some(account)
}

fn read_layers(account_path: &str, folder: &str, managed: &Path, mut read: impl FnMut(&'static str, &Value)) -> Modes {
    let mut modes = Modes::default();
    let (mut said, mut outer) = (Vec::new(), None);
    let cannot_read = |modes: &mut Modes, path: &Path| {
        modes.unread.get_or_insert_with(|| path.to_owned());
    };
    let dropins_dir = managed.join("managed-settings.d");
    let dropins = managed_dropins(&dropins_dir).unwrap_or_else(|()| {
        cannot_read(&mut modes, &dropins_dir);
        Vec::new()
    });
    for (source, path) in layer_files(account_path, folder, managed, dropins) {
        match read_settings_checked(&path) {
            Ok(Some(cfg)) => {
                read(source, &cfg);
                if let Some(mode) = read_outer_default(source, &cfg) {
                    outer = Some((mode, path.clone()));
                }
                match read_mode(source, &cfg) {
                    Ok(Some(mode)) => said.push((mode, path)),
                    Ok(None) => {}
                    Err(()) => {
                        modes.odd.get_or_insert(path);
                    }
                }
            }
            Ok(None) => {}
            Err(()) => cannot_read(&mut modes, &path),
        }
    }
    let known = said.iter().filter(|(s, _)| is_mode(&s.value)).cloned().collect();
    modes.said = in_force(known).or(outer);
    modes.unknown = in_force(said).filter(|(s, _)| !is_mode(&s.value));
    modes
}

/// The settings files, lowest precedence first: every one that has something
/// to say overwrites what the one before it said (a mode: `in_force`). The
/// account folder is the CLI's user scope (it is the CLAUDE_CONFIG_DIR its
/// sessions run with), then the project's own two files, then the managed one
/// and its drop-ins.
fn layer_files(account_path: &str, folder: &str, managed: &Path, dropins: Vec<PathBuf>) -> Vec<(&'static str, PathBuf)> {
    let mut files = Vec::new();
    if !account_path.is_empty() {
        files.push(("account", Path::new(account_path).join("settings.json")));
    }
    if !folder.is_empty() {
        let dot = Path::new(folder).join(".claude");
        files.push(("project", dot.join("settings.json")));
        files.push(("project-local", dot.join("settings.local.json")));
    }
    files.push(("managed", managed.join("managed-settings.json")));
    files.extend(dropins.into_iter().map(|file| ("managed", file)));
    files
}

/// Every settings file Claude Code reads, lowest first; None where Luna cannot
/// read one of them, which may say anything.
pub(crate) fn settings_of(account_path: &str, folder: &str, managed: &Path) -> Option<Vec<Value>> {
    let mut files = Vec::new();
    let modes = read_layers(account_path, folder, managed, |_, cfg| files.push(cfg.clone()));
    modes.unread.is_none().then_some(files)
}

/// The mode of a helper whose spawn names none.
pub(crate) struct HelperMode {
    /// `OWN_MODE` where the files name one, or one will not read.
    pub(crate) value: String,
    /// It is the files', so no flag goes for it.
    pub(crate) own: bool,
}

pub(crate) fn helper_mode(account_path: &str, folder: &str) -> HelperMode {
    of_helper(&read_layers(account_path, folder, &managed_dir(), |_, _| {}))
}

fn of_helper(modes: &Modes) -> HelperMode {
    let own = modes.unsure() || modes.said.is_some();
    HelperMode { value: if own { OWN_MODE } else { LUNA_MODE }.to_owned(), own }
}

/// The mode Claude Code takes from the settings files, for whether a session
/// left to them runs unrestricted (agents/authority.rs).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Configured {
    /// No file names one that Claude Code goes by.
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

/// The most of a settings file's own word that is shown.
const WORD_MAX: usize = 64;

pub(crate) fn configured_mode(account_path: &str, folder: &str) -> Configured {
    configured_mode_under(account_path, folder, &managed_dir())
}

/// `configured_mode`, the machine's managed files under `managed`.
fn configured_mode_under(account_path: &str, folder: &str, managed: &Path) -> Configured {
    read_layers(account_path, folder, managed, |_, _| {}).configured()
}

#[cfg(test)]
pub(crate) fn managed_mode_for_test() -> bool {
    helper_mode("", "").own
}

fn resolve(account_path: &str, folder: &str) -> (Defaults, Efforts) {
    resolve_under(account_path, folder, &managed_dir())
}

/// `resolve`, the machine's managed files under `managed`.
fn resolve_under(account_path: &str, folder: &str, managed: &Path) -> (Defaults, Efforts) {
    // Read off disk only: the CLI is not asked for its list here.
    let (listed, catalog) = if account_path.is_empty() {
        Default::default()
    } else {
        (crate::claude::models::models_known(account_path), crate::claude::models::catalog_models(account_path))
    };
    let mut model = None;
    let mut effort_files: Vec<EffortFile> = Vec::new();
    let mut allow_rules = false;
    let modes = read_layers(account_path, folder, managed, |source, cfg| {
        allow_rules |= lets_go(cfg);
        if let Some(s) = take(source, cfg.get("model")) {
            model = Some(s);
        }
        let effort = EffortFile::read(source, cfg);
        match effort_files.last_mut() {
            Some(last) if last.source == "managed" && source == "managed" => last.merge(effort),
            _ => effort_files.push(effort),
        }
    });
    let efforts = Efforts { files: effort_files, pinned: if account_path.is_empty() { Vec::new() } else { pinned(account_path) }, catalog };
    let defaults = Defaults {
        effort: model.as_ref().map_or_else(own_effort, |m| efforts.of(&m.value)),
        effort_by_model: listed.iter().map(|m| (m.id().to_owned(), efforts.of(m.id()))).collect(),
        model,
        permission_mode: modes.said.map(|(mode, _)| mode),
        allow_rules,
        unread: modes.unread.map(|file| file.display().to_string()),
    };
    (defaults, efforts)
}

pub fn claude_defaults(account_path: String, folder: String) -> Defaults {
    resolve(&account_path, &folder).0
}

/// What a helper that names nothing runs on, for `luna_account_get`: the
/// files' settings, null for one they do not set, and the mode Luna passes
/// where they name none (`modeFrom`). `effortByModel` is the effort a helper
/// gets on each model it may ask for; one left out there is the CLI's to
/// pick.
pub fn flags(account_path: &str, folder: &str) -> Value {
    let d = claude_defaults(account_path.to_owned(), folder.to_owned());
    let helper = helper_mode(account_path, folder);
    let by_model: serde_json::Map<String, Value> =
        d.effort_by_model.into_iter().filter(|(_, s)| !s.value.is_empty()).map(|(m, s)| (m, Value::String(s.value))).collect();
    // With a file unread, the mode the others name may not be the one.
    let mode = if helper.own { d.permission_mode.map(|m| m.value).filter(|_| d.unread.is_none()) } else { Some(helper.value) };
    serde_json::json!({
        "model": d.model.map(|m| m.value).filter(|m| crate::agents::spawn::model_id(m)),
        "effort": Some(d.effort.value).filter(|e| !e.is_empty()),
        "effortByModel": by_model,
        "permissionMode": mode,
        "modeFrom": if helper.own { "cli" } else { "luna" },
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
        if !managed_mode_for_test() {
            assert_eq!(d.model, Some(Setting::new("sonnet", "project")), "the file's own word");
        }
        // Untouched by the project file, so the account still answers for them.
        assert_eq!(d.effort_by_model["claude-opus-4-7"], Setting::new("xhigh", "account"));
        assert_eq!(d.permission_mode, Some(Setting::new("bypassPermissions", "account")));
        // An alias's level is the CLI's; the account's top level is no newer model's.
        assert_eq!(d.effort, own_effort());
        assert_eq!(d.effort_by_model["claude-opus-5-5"], Setting::new("medium", "model"));
        assert_eq!(d.unread, None);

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
        if !managed_mode_for_test() {
            assert_eq!(d.model, Some(Setting::new("opus", "account")));
        }
        assert!(d.unread.is_some_and(|f| f.ends_with("settings.json")), "and Luna says which it could not read");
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

    /// A rule in any of the files counts, a lower one's too: Claude Code
    /// takes them together.
    #[test]
    fn a_rule_that_lets_something_go_unasked_is_told() {
        let root = std::env::temp_dir().join(format!("luna-defaults-allow-{}", std::process::id()));
        let (account, folder, managed) = (root.join("account"), root.join("project"), root.join("managed"));
        let told = |of_account: &str, of_project: &str| {
            write(&account.join("settings.json"), of_account);
            write(&folder.join(".claude").join("settings.json"), of_project);
            resolve_under(account.to_str().unwrap(), folder.to_str().unwrap(), &managed).0.allow_rules
        };
        let rule = r#"{ "permissions": { "allow": ["Bash(npm test:*)"] } }"#;
        assert!(told(rule, "{}") && told("{}", rule));
        assert!(told(r#"{ "sandbox": { "autoAllowBashIfSandboxed": true } }"#, "{}"));
        assert!(!told(r#"{ "permissions": { "allow": [], "deny": ["Read(.env)"], "defaultMode": "default" } }"#, "{}"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What the files name is shown as it is written, a mode or a model Luna
    /// has never heard of too; only an effort no file may name says nothing.
    #[test]
    fn values_come_out_in_the_files_own_words_or_not_at_all() {
        if managed_mode_for_test() {
            return;
        }
        let root = std::env::temp_dir().join(format!("luna-defaults-words-{}", std::process::id()));
        let account = root.join("account");
        let path = account.to_string_lossy().into_owned();
        let file = account.join("settings.json");
        write(
            &file,
            r#"{ "model": "claude-Sonnet-5-5[1m]", "effortLevel": "turbo",
                 "modelSettings": { "sonnet": { "effortLevel": "High" } },
                 "permissions": { "defaultMode": "Turbo" } }"#,
        );
        let d = claude_defaults(path.clone(), String::new());
        assert_eq!(d.model, Some(Setting::new("claude-Sonnet-5-5[1m]", "account")));
        assert_eq!(d.effort, own_effort());
        assert_eq!(d.permission_mode, None, "Claude Code drops it");
        assert!(helper_mode(&path, "").own, "what it means is Claude Code's to say");
        for mode in PERMISSION_MODES.into_iter().chain([MANUAL_MODE]) {
            write(&file, &serde_json::json!({ "permissions": { "defaultMode": mode } }).to_string());
            assert_eq!(claude_defaults(path.clone(), String::new()).permission_mode, Some(Setting::new(mode, "account")));
            let f = flags(&path, "");
            assert_eq!((f["permissionMode"].as_str(), f["modeFrom"].as_str()), (Some(mode), Some("cli")));
        }
        // Control characters, spaces and length are not passed along.
        write(
            &file,
            &serde_json::json!({ "model": "-x y", "permissions": { "defaultMode": format!("a\u{1b} b{}", "c".repeat(99)) } }).to_string(),
        );
        assert_eq!(claude_defaults(path.clone(), String::new()).permission_mode, None);
        let f = flags(&path, "");
        assert_eq!((&f["model"], &f["permissionMode"]), (&Value::Null, &Value::Null), "no model's name, no mode's");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Nothing set is said as nothing; only a helper gets Luna's Auto then.
    #[test]
    fn a_missing_mode_is_not_set_and_a_helpers_is_auto() {
        if managed_mode_for_test() {
            return;
        }
        for (account, body) in [(None, ""), (Some("luna-defaults-unset"), r#"{ "permissions": {} }"#)] {
            let root = std::env::temp_dir().join(format!("{}-{}", account.unwrap_or("luna-defaults-none"), std::process::id()));
            if account.is_some() {
                write(&root.join("settings.json"), body);
            }
            let path = account.map(|_| root.to_string_lossy().into_owned()).unwrap_or_default();
            let d = claude_defaults(path.clone(), String::new());
            assert_eq!((d.model, d.permission_mode, d.unread), (None, None, None));
            assert_eq!(d.effort, own_effort());
            let mode = helper_mode(&path, "");
            assert_eq!((mode.value.as_str(), mode.own), (LUNA_MODE, false));
            let f = flags(&path, "");
            assert_eq!((f["permissionMode"].as_str(), f["modeFrom"].as_str()), (Some(LUNA_MODE), Some("luna")));
            assert_eq!(f["model"], Value::Null);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_managed_dropin_can_set_the_mode_and_unreadable_layers_leave_it_to_claude() {
        let root = std::env::temp_dir().join(format!("luna-claude-managed-mode-{}", std::process::id()));
        let managed = root.join("policy");
        let account = root.join("account");
        let account_file = account.join("settings.json");
        let dropins = managed.join("managed-settings.d");
        let modes = || read_layers(&account.to_string_lossy(), "", &managed, |_, _| {});
        assert_eq!(modes(), Modes::default());
        assert!(!of_helper(&modes()).own);
        write(&managed.join("managed-settings.json"), r#"{ "permissions": { "defaultMode": "acceptEdits" } }"#);
        write(&dropins.join("10-early.json"), r#"{ "permissions": { "defaultMode": "auto" } }"#);
        write(&dropins.join("20-late.json"), r#"{ "permissions": { "defaultMode": "plan" } }"#);
        write(&dropins.join(".ignored.json"), "not json");
        let plan = || Some((Setting::new("plan", "managed"), dropins.join("20-late.json")));
        assert_eq!(modes(), Modes { said: plan(), ..Default::default() });
        write(&account_file, "{broken");
        assert_eq!(modes(), Modes { said: plan(), unread: Some(account_file.clone()), ..Default::default() });
        for odd in ["false", r#"" bypassPermissions""#, r#""auto\u0000""#, r#""""#] {
            write(&account_file, &format!(r#"{{ "permissions": {{ "defaultMode": {odd} }} }}"#));
            let said = if odd == r#""""# { None } else { Some(account_file.clone()) };
            assert_eq!(modes(), Modes { said: plan(), odd: said, ..Default::default() }, "{odd}");
        }
        std::fs::remove_file(account_file).unwrap();
        let invalid = dropins.join("30-invalid.json");
        write(&invalid, "{broken");
        assert_eq!(modes(), Modes { said: plan(), unread: Some(invalid), ..Default::default() });
        let left = of_helper(&modes());
        assert_eq!((left.value.as_str(), left.own), (OWN_MODE, true));
        // Unread alone, with no mode said, is Claude Code's too: not Auto.
        assert!(of_helper(&Modes { unread: Some("x".into()), ..Default::default() }).own);
        let _ = std::fs::remove_dir_all(root);
    }

    /// What Claude Code 2.1.354 was seen to start in for each set of files
    /// (docs/cli-compatibility.md): the same answer to the dialog, a helper
    /// and whether a session left to the files runs unrestricted. A folder's
    /// own files never make it that.
    #[test]
    fn a_projects_own_auto_or_bypass_is_not_in_force() {
        const BYPASS: &str = UNRESTRICTED_MODE;
        let root = tempfile::tempdir().unwrap();
        let (account, folder, managed) = (root.path().join("account"), root.path().join("project"), root.path().join("policy"));
        let files = [
            account.join("settings.json"),
            folder.join(".claude/settings.json"),
            folder.join(".claude/settings.local.json"),
            managed.join("managed-settings.json"),
        ];
        let (a, f) = (account.to_string_lossy().into_owned(), folder.to_string_lossy().into_owned());
        for (said, want) in [
            // The highest file's word goes, whoever's it is.
            (["acceptEdits", "plan", "", ""], Some(("plan", 1))),
            (["acceptEdits", "plan", "dontAsk", ""], Some(("dontAsk", 2))),
            ([BYPASS, "plan", "", ""], Some(("plan", 1))),
            ([BYPASS, "", "", ""], Some((BYPASS, 0))),
            (["auto", "", "", ""], Some(("auto", 0))),
            // The project's own, ignored: nothing, or the account's.
            (["", "auto", "", ""], None),
            (["", BYPASS, "", ""], None),
            (["", "", "auto", ""], None),
            (["", "", BYPASS, ""], None),
            (["plan", BYPASS, "", ""], Some(("plan", 0))),
            (["plan", "", "auto", ""], Some(("plan", 0))),
            (["auto", BYPASS, "", ""], Some(("auto", 0))),
            ([BYPASS, BYPASS, "", ""], Some((BYPASS, 0))),
            ([BYPASS, "", BYPASS, ""], Some((BYPASS, 0))),
            // An ignored `auto` over the account's bypass leaves neither.
            ([BYPASS, "auto", "", ""], None),
            ([BYPASS, "", "auto", ""], None),
            ([BYPASS, "plan", "auto", ""], None),
            // Under the word it ignores, the project's other one goes too.
            (["acceptEdits", "plan", "auto", ""], Some(("acceptEdits", 0))),
            (["", "plan", BYPASS, ""], None),
            // Over it, the project's own word goes.
            (["", BYPASS, "plan", ""], Some(("plan", 2))),
            ([BYPASS, "auto", "plan", ""], Some(("plan", 2))),
            // An administrator's file is not the project's.
            (["plan", BYPASS, "", BYPASS], Some((BYPASS, 3))),
            ([BYPASS, "auto", "", "auto"], Some(("auto", 3))),
        ] {
            for (file, mode) in files.iter().zip(said) {
                let body = if mode.is_empty() { "{}".into() } else { format!(r#"{{ "permissions": {{ "defaultMode": "{mode}" }} }}"#) };
                write(file, &body);
            }
            let shown = resolve_under(&a, &f, &managed).0.permission_mode;
            assert_eq!(shown.as_ref().map(|s| s.value.as_str()), want.map(|(mode, _)| mode), "{said:?}");
            let configured = configured_mode_under(&a, &f, &managed);
            let expected = want.map_or(Configured::Unset, |(mode, of)| Configured::Mode(mode.into(), files[of].clone()));
            assert_eq!(configured, expected, "{said:?}");
            let open = want.is_some_and(|(mode, _)| mode == BYPASS);
            assert_eq!((configured.is_unrestricted(), configured.may_be_unrestricted()), (open, open), "{said:?}");
            // None in force: Luna's Auto, passed, not one left to the files.
            let helper = of_helper(&read_layers(&a, &f, &managed, |_, _| {}));
            assert_eq!(helper.own, want.is_some(), "{said:?}");
            assert_eq!(helper.value, if want.is_some() { OWN_MODE } else { LUNA_MODE }, "{said:?}");
        }
        // `default` outside `permissions`: the account's, under any word in force.
        let outer = |file: &Path, mode: &str| write(file, &format!(r#"{{ "defaultMode": "{mode}" }}"#));
        for (at, mode, project, want) in [
            (0, "default", "", Some("default")),
            (0, "manual", "", Some("manual")),
            (0, "default", BYPASS, Some("default")),
            (0, "default", "auto", Some("default")),
            (0, "default", "plan", Some("plan")),
            (0, BYPASS, "", None),
            (0, "auto", "", None),
            (0, "plan", "", None),
            (1, "default", "", None),
            (3, "default", "", Some("default")),
        ] {
            for file in &files {
                write(file, "{}");
            }
            if !project.is_empty() {
                write(&files[1], &format!(r#"{{ "permissions": {{ "defaultMode": "{project}" }} }}"#));
            }
            outer(&files[at], mode);
            let shown = resolve_under(&a, &f, &managed).0.permission_mode;
            assert_eq!(shown.as_ref().map(|s| s.value.as_str()), want, "{mode} outside in {at}, {project} in the project");
            assert!(!configured_mode_under(&a, &f, &managed).may_be_unrestricted(), "{mode} outside in {at}");
        }
        // A word Luna does not know may come to anything.
        for (at, others) in [(1, [BYPASS, "", "auto"]), (0, ["yolo", "auto", ""])] {
            let mut said = others;
            said[at] = "yolo";
            for (file, mode) in files.iter().zip(said) {
                write(file, &format!(r#"{{ "permissions": {{ "defaultMode": "{mode}" }} }}"#));
            }
            write(&files[3], "{}");
            assert!(!configured_mode_under(&a, &f, &managed).is_unrestricted(), "{said:?}");
        }
    }

    /// Claude Code drops a word that is no mode, and the file below goes:
    /// that is what is shown. Whether a session is unrestricted stays open,
    /// as a version that knows the word would go by it.
    #[test]
    fn a_word_that_is_no_mode_is_dropped_and_the_file_below_shown() {
        const BYPASS: &str = r#""bypassPermissions""#;
        let root = tempfile::tempdir().unwrap();
        let (account, folder, managed) = (root.path().join("account"), root.path().join("project"), root.path().join("policy"));
        let files = [account.join("settings.json"), folder.join(".claude/settings.json"), folder.join(".claude/settings.local.json")];
        let (a, f) = (account.to_string_lossy().into_owned(), folder.to_string_lossy().into_owned());
        for no_mode in [r#""yolo""#, r#""Plan""#, r#"" acceptEdits""#, "\"\"", "7"] {
            for (said, want) in [
                ([BYPASS, no_mode, ""], Some(("bypassPermissions", "account"))),
                ([r#""plan""#, no_mode, ""], Some(("plan", "account"))),
                ([r#""acceptEdits""#, r#""plan""#, no_mode], Some(("plan", "project"))),
                (["", r#""auto""#, no_mode], None),
                ([no_mode, "", ""], None),
            ] {
                for (file, mode) in files.iter().zip(said) {
                    let body = if mode.is_empty() { "{}".into() } else { format!(r#"{{ "permissions": {{ "defaultMode": {mode} }} }}"#) };
                    write(file, &body);
                }
                let shown = resolve_under(&a, &f, &managed).0.permission_mode;
                assert_eq!(shown, want.map(|(mode, source)| Setting::new(mode, source)), "{said:?}");
                let configured = configured_mode_under(&a, &f, &managed);
                assert!(matches!(configured, Configured::Unknown(..)), "{said:?}: {configured:?}");
                assert!(!configured.is_unrestricted() && configured.may_be_unrestricted(), "{said:?}");
                assert!(of_helper(&read_layers(&a, &f, &managed, |_, _| {})).own, "{said:?}: left to Claude Code");
            }
        }
    }

    /// Model and effort come from the managed files as the mode does, all of
    /// them one layer; one that will not read is said, whatever the rest say.
    #[test]
    fn managed_dropins_set_the_model_and_the_effort_too() {
        let root = tempfile::tempdir().unwrap();
        let (account, managed) = (root.path().join("account"), root.path().join("policy"));
        let dropins = managed.join("managed-settings.d");
        let shown = || resolve_under(&account.to_string_lossy(), "", &managed);
        write(
            &account.join("settings.json"),
            r#"{ "model": "claude-opus-5-5", "modelSettings": { "claude-opus-5-5": { "effortLevel": "low" } } }"#,
        );
        assert_eq!(shown().0.model, Some(Setting::new("claude-opus-5-5", "account")));
        write(
            &managed.join("managed-settings.json"),
            r#"{ "model": "claude-sonnet-5-5", "modelSettings": { "claude-sonnet-5-5": { "effortLevel": "high" }, "claude-opus-5-5": { "effortLevel": "high" } } }"#,
        );
        write(
            &dropins.join("10.json"),
            r#"{ "model": "claude-opus-5-5", "modelSettings": { "claude-opus-5-5": { "effortLevel": "xhigh" } } }"#,
        );
        write(&dropins.join("20.json"), r#"{ "effortLevel": "medium" }"#);
        let (d, efforts) = shown();
        assert_eq!(d.model, Some(Setting::new("claude-opus-5-5", "managed")));
        assert_eq!((d.effort.value.as_str(), d.effort.source.as_str()), ("xhigh", "managed"), "the later file's own word for the model");
        assert_eq!(efforts.of("claude-sonnet-5-5").value, "high", "beside the first file's for another");
        assert_eq!(efforts.of("claude-mythos-6"), Setting::new("medium", "managed"));
        assert_eq!(d.unread, None);
        let broken = dropins.join("30.json");
        write(&broken, "{broken");
        let (d, _) = shown();
        assert_eq!(d.unread, Some(broken.display().to_string()));
        assert_eq!(d.model, Some(Setting::new("claude-opus-5-5", "managed")));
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
