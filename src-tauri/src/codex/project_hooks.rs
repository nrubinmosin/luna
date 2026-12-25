//! Per-process trust for project hook declarations. Codex still discovers and
//! runs the hooks. Luna contributes only the keys and hashes it observed.

use super::{config, hooks, trust};
use luna_window::dto::ProjectTrust;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use toml_edit::{InlineTable, Item};

const OUTSIDE: &str = "folder outside codexTrustedRoots";
const SOURCE_OUTSIDE: &str = ".codex directory outside codexTrustedRoots";
const UNTRUSTED: &str = "project layer not trusted by Codex";
const BUDGET: &str = "hook launch state exceeds 8192 bytes";
const LISTED: &str = "a group or hook is written as a list, which Luna does not read";
const INCOMPLETE: &str = "not granted at session start (launch state limit reached)";

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum SkippedHook {
    Hook { event: &'static str, command: String, reason: Cow<'static, str> },
    Diagnostic { reason: String },
}

/// A hook of the Library ticked for the session's account that does not run in
/// it as things stand, with either CLI.
#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct SkippedShared {
    /// None: none could be checked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hook: Option<String>,
    /// Luna's own words alone, since agents read them.
    pub(crate) reason: &'static str,
    /// The rest of it, with paths, for the window and the log.
    #[serde(skip)]
    pub(crate) detail: Option<String>,
}

/// What a session's CLI does not run of its hooks, as a helper's spawn and
/// `luna_session_get` say it.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Skipped {
    #[serde(rename = "skippedProjectHooks", skip_serializing_if = "Vec::is_empty")]
    pub(crate) project: Vec<SkippedHook>,
    #[serde(rename = "skippedLibraryHooks", skip_serializing_if = "Vec::is_empty")]
    pub(crate) library: Vec<SkippedShared>,
}

/// The approval can be kept independently of the launch arguments. The
/// directory must still be eligible each time a process uses the snapshot.
#[derive(Clone, Default, Deserialize, Serialize)]
pub(crate) struct GrantSet {
    /// Effective directory for the current launch only.
    #[serde(skip)]
    cwd: Option<PathBuf>,
    entries: BTreeMap<String, String>,
    /// Only a chat that asked Codex to create its worktree can resume
    /// outside the roots on the strength of the original project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    isolated_main: Option<ProjectTrust>,
    // A helper rechecks its pin even on the first turn. Remember why a
    // declaration was omitted without ever putting it in the grant table.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    over_budget: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    budget_truncated: bool,
}

impl GrantSet {
    pub(crate) fn launch_state(&self) -> InlineTable {
        let mut state = InlineTable::new();
        for (key, hash) in &self.entries {
            hooks::trust(&mut state, key, hash.clone());
        }
        state
    }

    pub(crate) fn launch_cwd(&self) -> Option<&str> {
        if self.entries.is_empty() {
            return None;
        }
        self.cwd.as_deref()?.to_str()
    }

    /// Takes in one hook, or says that there is no room for it.
    pub(crate) fn grant(&mut self, key: String, hash: String) -> Result<(), &'static str> {
        add_entry(self, key, hash).then_some(()).ok_or(BUDGET)
    }
}

#[derive(Default)]
pub(crate) struct ProjectHooks {
    pub(crate) grants: GrantSet,
    pub(crate) skipped: Vec<SkippedHook>,
    /// The event and command of each grant, by its key.
    granted: BTreeMap<String, (&'static str, String)>,
    withheld: BTreeSet<Cow<'static, str>>,
}

impl ProjectHooks {
    /// The table for one process: the Library's hooks (`library`), which the
    /// person chose for every session of the account, and the project's as far
    /// as there is room. What is pinned stays as it was planned without them.
    pub(crate) fn launch_state(&mut self, library: &GrantSet) -> InlineTable {
        let mut all = GrantSet { entries: library.entries.clone(), ..GrantSet::default() };
        for (key, hash) in &self.grants.entries {
            if add_entry(&mut all, key.clone(), hash.clone()) {
                continue;
            }
            crate::log::info("codex", "a project hook is not granted: the Library's hooks leave no room for it");
            if let Some((event, command)) = self.granted.remove(key).filter(|_| self.skipped.len() < 64) {
                self.skipped.push(SkippedHook::Hook { event, command, reason: BUDGET.into() });
            }
        }
        all.launch_state()
    }

    fn diagnostic(&mut self, reason: impl std::fmt::Display) {
        if self.skipped.len() < 64 {
            self.skipped.push(SkippedHook::Diagnostic { reason: format!("hooks not inspected: {reason}") });
        }
    }
}

pub(crate) fn for_run(account: &str, cwd: &str, trust_key: Option<&str>, report_skipped: bool) -> ProjectHooks {
    plan(account, cwd, trust_key, report_skipped, None, None)
}

pub(crate) fn for_pinned_run(account: &str, cwd: &str, trust_key: Option<&str>, pinned: &GrantSet) -> ProjectHooks {
    plan(account, cwd, trust_key, true, Some(pinned), None)
}

fn plan(
    account: &str,
    cwd: &str,
    trust_key: Option<&str>,
    report_skipped: bool,
    pinned: Option<&GrantSet>,
    resume_main: Option<&ProjectTrust>,
) -> ProjectHooks {
    let Ok(settings) = crate::settings::get_checked() else {
        let mut result = ProjectHooks::default();
        if report_skipped {
            result.diagnostic("Luna settings could not be read");
        }
        return result;
    };
    let policy = Policy { roots: &settings.codex_trusted_roots, refresh: settings.trust_codex_hooks };
    let result = for_roots(account, cwd, trust_key, policy, report_skipped, pinned, resume_main);
    for reason in &result.withheld {
        crate::log::info("codex", &format!("project hook grants withheld in {cwd}: {reason}"));
    }
    result
}

/// Codex 0.177.4 keys a new worktree's hooks by the main checkout.
/// Plan only from that checkout, never from a guessed destination.
pub(crate) fn for_chat(
    account: &str,
    cwd: &str,
    trust_key: Option<&str>,
    new_worktree: bool,
    resume_cwd: Option<Option<&str>>,
    pinned: Option<&GrantSet>,
) -> ProjectHooks {
    if let Some(reason) = chat_refusal(cwd, new_worktree, resume_cwd) {
        if pinned.is_some_and(|pin| !pin.entries.is_empty()) {
            crate::log::info("codex", &format!("project hook grants withheld in {cwd}: {reason}"));
        }
        return ProjectHooks::default();
    }
    let resume_main = resume_cwd.and(pinned).and_then(|pin| pin.isolated_main.as_ref());
    let mut result = plan(account, cwd, trust_key, pinned.is_some(), pinned, resume_main);
    if new_worktree {
        // An initially empty checkout can gain its first hook before resume.
        if let Some(folder) = result.grants.cwd.as_deref().and_then(Path::to_str) {
            result.grants.isolated_main = trust::project_trust(folder);
        }
        crate::log::info("codex", &format!("new_worktree in {cwd}: project hook grants = {}", result.grants.entries.len()));
    }
    result
}

fn chat_refusal(cwd: &str, new_worktree: bool, resume_cwd: Option<Option<&str>>) -> Option<&'static str> {
    // This checks the launch shape. for_roots rechecks paths through held directory handles.
    if new_worktree
        && !trust::checkout_of(cwd).is_some_and(|root| {
            std::fs::symlink_metadata(Path::new(&root).join(".git")).is_ok_and(|m| m.is_dir() && !crate::boundary::is_link(&m))
        })
    {
        return Some("new_worktree requires a main checkout");
    }
    resume_cwd
        .is_some_and(|saved| saved.is_none_or(|saved| !crate::checkout::same_plain_place(Path::new(saved), Path::new(cwd))))
        .then_some("unknown or changed resume folder")
}

fn within(dirs: &[crate::held::Dir], roots: &[crate::held::Dir]) -> bool {
    roots.iter().any(|root| dirs.iter().any(|dir| dir.same_directory(root)))
}

struct Policy<'a> {
    roots: &'a [String],
    refresh: bool,
}

fn for_roots(
    account: &str,
    cwd: &str,
    trust_key: Option<&str>,
    policy: Policy<'_>,
    report_skipped: bool,
    pinned: Option<&GrantSet>,
    resume_main: Option<&ProjectTrust>,
) -> ProjectHooks {
    let mut result = ProjectHooks::default();
    let mut checked_roots = Vec::new();
    for root in policy.roots {
        match crate::checkout::hook_dirs(Path::new(root)) {
            Ok(mut dirs) => checked_roots.extend(dirs.pop()),
            Err(reason) if report_skipped => result.diagnostic(format_args!("a configured trusted root was refused ({reason})")),
            Err(_) => {}
        }
    }
    let asked = Path::new(cwd);
    let dirs = match crate::checkout::hook_dirs(asked) {
        Ok(dirs) => dirs,
        Err(reason) => {
            if report_skipped {
                result.diagnostic(format_args!("working directory: {reason}"));
            }
            return result;
        }
    };
    let cwd_inside = within(&dirs, &checked_roots);
    let Some(effective) = crate::checkout::hook_path(asked, dirs.last().unwrap()) else {
        if report_skipped {
            result.diagnostic("the working directory could not be resolved to its effective path");
        }
        return result;
    };
    result.grants.cwd = Some(effective.clone());
    let cwd = effective.to_str().expect("checked Unicode path");
    let Ok((root, layers)) = config::project_root_and_dirs(account, cwd) else {
        if report_skipped {
            result.diagnostic("Codex project layer settings could not be read");
        }
        return result;
    };
    let saved = match config::read(&Path::new(account).join("config.toml")) {
        Ok(saved) => saved,
        Err(_) => {
            if report_skipped {
                result.diagnostic("the account's hook state could not be read");
            }
            return result;
        }
    };
    let account_trust = trust::Decisions::saved(&saved);
    let decisions = account_trust.clone().for_launch(cwd, trust_key);
    let root_text = root.to_string_lossy();
    let account_cwd = policy.refresh && account_trust.layer_trusted(cwd, &root_text, cwd);
    let pinned = pinned.filter(|_| !policy.refresh);
    let saved_state = saved.get("hooks").and_then(|h| h.get("state")).and_then(Item::as_table_like);
    let linked =
        trust::checkout_of(cwd).and_then(|checkout| crate::checkout::registered_repo_of_linked(&checkout).map(|repo| (checkout, repo)));
    let isolated = resume_main.zip(linked.as_ref()).is_some_and(|(main, (checkout, repo))| {
        checkout == cwd
            && crate::checkout::codex_shaped(cwd)
            && effective.ancestors().nth(3).is_some_and(|home| crate::checkout::same_plain_place(home, Path::new(account)))
            && crate::checkout::hook_dirs(Path::new(repo)).is_ok_and(|dirs| within(&dirs, &checked_roots))
            && trust::granted_key(main, repo).is_some()
    });
    let account_dir = crate::held::Dir::open_followed(Path::new(account)).ok();
    for dir in layers {
        let dir_text = dir.to_str().expect("checked Unicode path");
        // A linked worktree needs its own .codex directory for Codex to
        // discover the corresponding declarations in the main checkout.
        let mut inspect = |path: &Path| match hook_directory(path, &checked_roots) {
            Ok(layer) => layer.filter(|source| !account_dir.as_ref().is_some_and(|account| account.same_directory(&source.dir))),
            Err(reason) => {
                if report_skipped {
                    result.diagnostic(reason);
                }
                None
            }
        };
        let Some(local) = inspect(dir) else { continue };
        let redirected = linked.as_ref().and_then(|(checkout, repo)| {
            let main = Path::new(repo);
            let source = main.join(dir.strip_prefix(checkout).ok()?);
            let project = root.strip_prefix(checkout).map_or_else(|_| main.to_owned(), |rel| main.join(rel));
            Some((source, project))
        });
        let (source_dir, source_root, declaration) = match &redirected {
            None => (dir, root.as_path(), local),
            Some((main, main_root)) => {
                let Some(layer) = inspect(main) else { continue };
                (main.as_path(), main_root.as_path(), layer)
            }
        };
        let HookDirectory { dir: dot_codex, source, inside } = declaration;
        // The account and Settings are independent ways to qualify. The
        // effective decision after launch overrides still gates both.
        let account_grant = account_cwd && account_trust.layer_trusted(&source_dir.to_string_lossy(), &source_root.to_string_lossy(), cwd);
        let eligible_folder = cwd_inside || (isolated && redirected.is_some());
        let loaded = decisions.layer_trusted(dir_text, &root_text, cwd);
        let refusal = if !account_grant && !eligible_folder {
            Some(OUTSIDE)
        } else if !account_grant && !inside {
            Some(SOURCE_OUTSIDE)
        } else {
            (!loaded).then_some(UNTRUSTED)
        };
        for name in ["hooks.json", "config.toml"] {
            let events = match read_events(&dot_codex, name) {
                Ok(events) => events,
                Err(reason) => {
                    if report_skipped {
                        result.diagnostic(format_args!("{name}: {reason}"));
                    }
                    continue;
                }
            };
            let path = source.join(name);
            let Some(path) = path.to_str() else { continue };
            for ((event, label, matcher_applies, context_applies), groups) in events {
                for (g, group) in groups.into_iter().enumerate() {
                    let matcher = group.matcher.filter(|_| matcher_applies);
                    for (h, handler) in group.hooks.into_iter().enumerate() {
                        let unsure = unsure(group.unknown.keys().next(), &handler);
                        let (command, normalized) = match handler.normalize(event, context_applies) {
                            Ok(hook) => hook,
                            Err(reason) => {
                                if report_skipped {
                                    result.diagnostic(format_args!("{name} {event} handler {}.{}: {reason}", g + 1, h + 1));
                                }
                                continue;
                            }
                        };
                        let key = format!("{path}:{label}:{g}:{h}");
                        let hash = declaration_hash(label, matcher.as_deref(), normalized);
                        let saved = saved_state.and_then(|state| state.get(&key));
                        if saved.and_then(|s| s.get("enabled")).and_then(Item::as_bool) == Some(false) {
                            continue;
                        }
                        if loaded && saved.and_then(|s| s.get("trusted_hash")).and_then(Item::as_str) == Some(hash.as_str()) {
                            continue;
                        }
                        let pin = || pinned.and_then(|pin| pin.refusal(&key, &hash)).map(Cow::from);
                        let reason = match refusal.map(Cow::from).or(unsure.map(Cow::from)).or_else(pin) {
                            Some(reason) => reason,
                            None if add_entry(&mut result.grants, key.clone(), hash) => {
                                result.granted.insert(key, (event, shown(command)));
                                continue;
                            }
                            None => BUDGET.into(),
                        };
                        // A reason can hold a name from the project's file.
                        if result.withheld.len() < 64 {
                            result.withheld.insert(reason.clone());
                        }
                        if report_skipped && result.skipped.len() < 64 {
                            result.skipped.push(SkippedHook::Hook { event, command: shown(command), reason });
                        }
                    }
                }
            }
        }
    }
    result
}

fn shown(command: String) -> String {
    match command.char_indices().nth(512) {
        Some((end, _)) => format!("{}…", &command[..end]),
        None => command,
    }
}

struct HookDirectory {
    dir: crate::held::Dir,
    source: PathBuf,
    inside: bool,
}

fn hook_directory(dir: &Path, roots: &[crate::held::Dir]) -> Result<Option<HookDirectory>, &'static str> {
    let dirs = crate::checkout::hook_dirs(dir)?;
    let parent = dirs.last().unwrap();
    let hooks = match parent.comparison_child(".codex") {
        Ok(hooks) => hooks,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("the .codex directory is linked, inaccessible or not a directory"),
    };
    let source = crate::checkout::hook_path(dir, parent).ok_or("the .codex source path could not be resolved")?.join(".codex");
    Ok(Some(HookDirectory { dir: hooks, source, inside: within(&dirs, roots) }))
}

fn add_entry(grants: &mut GrantSet, key: String, hash: String) -> bool {
    grants.entries.insert(key.clone(), hash);
    // Leave room for the other Windows arguments, including status hooks.
    if grants.launch_state().to_string().len() <= 8192 {
        return true;
    }
    let hash = grants.entries.remove(&key).unwrap();
    if grants.over_budget.len() < 64 {
        grants.over_budget.insert(hooks::identity_hash(json!([key, hash])));
    } else {
        grants.budget_truncated = true;
    }
    false
}

impl GrantSet {
    fn refusal(&self, key: &str, hash: &str) -> Option<&'static str> {
        match self.entries.get(key) {
            None if !self.over_budget.is_empty() && self.over_budget.contains(&hooks::identity_hash(json!([key, hash]))) => Some(BUDGET),
            None if self.budget_truncated => Some(INCOMPLETE),
            None => Some("added after the session started"),
            Some(saved) if saved != hash => Some("changed since the session started"),
            _ => None,
        }
    }
}

type Event = (&'static str, &'static str, bool, bool);
type Events = Vec<(Event, Vec<Group>)>;

#[derive(Default)]
struct HookEvents(Events);

impl<'de> Deserialize<'de> for HookEvents {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EventsVisitor;
        impl<'de> serde::de::Visitor<'de> for EventsVisitor {
            type Value = HookEvents;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a table of hook events")
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut groups = BTreeMap::new();
                while let Some(name) = map.next_key::<String>()? {
                    if let Some(index) = EVENTS.iter().position(|event| event.0 == name) {
                        if groups.insert(index, map.next_value::<Vec<Group>>()?).is_some() {
                            return Err(serde::de::Error::duplicate_field(EVENTS[index].0));
                        }
                    } else {
                        map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(HookEvents(groups.into_iter().map(|(index, groups)| (EVENTS[index], groups)).collect()))
            }
        }
        deserializer.deserialize_map(EventsVisitor)
    }
}

/// The events of a `hooks.json`. Codex deserializes all known ones as one
/// object before discovering any handler.
fn json_events(text: &str) -> serde_json::Result<Events> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        #[serde(rename = "description")]
        _description: Option<String>,
        #[serde(default)]
        hooks: HookEvents,
    }
    serde_json::from_str::<File>(text).map(|file| file.hooks.0)
}

/// The known field that a file has twice, where that is the error.
fn twice(error: &serde_json::Error) -> Option<String> {
    let text = error.to_string();
    let (field, _) = text.strip_prefix("duplicate field `")?.split_once('`')?;
    Some(format!("`{field}` is there twice"))
}

/// A group or a handler as a list of its fields' values. Codex takes one, and
/// Luna reads only those with names.
fn any_listed(events: &Value) -> bool {
    let mut groups = EVENTS.iter().filter_map(|event| events[event.0].as_array()).flatten();
    groups.any(|group| group.is_array() || group["hooks"].as_array().is_some_and(|handlers| handlers.iter().any(Value::is_array)))
}

/// What in a file's events Codex does not take, and so loads none of them.
/// Nothing is said of a group or handler that is a list.
fn fault(events: &Value) -> Option<String> {
    let named = |groups: &Value| {
        let mut groups = groups.clone();
        if let Some(groups) = groups.as_array_mut() {
            groups.retain(|group| !group.is_array());
            for handlers in groups.iter_mut().filter_map(|group| group.get_mut("hooks")?.as_array_mut()) {
                handlers.retain(|handler| !handler.is_array());
            }
        }
        groups
    };
    EVENTS.iter().find_map(|(event, ..)| {
        let groups = named(events.get(event)?);
        let error = Vec::<Group>::deserialize(&groups).err()?;
        let mut all = groups.as_array().into_iter().flatten();
        Some(match all.find_map(wrong_field) {
            Some(field) => format!("`{field}` under `{event}` has a value Codex does not take"),
            None => match twice(&error) {
                Some(twice) => format!("under `{event}`, {twice}"),
                None => format!("something under `{event}` is not in a form Codex knows"),
            },
        })
    })
}

/// The first known field of a group whose value is of another type than Codex
/// takes, found by reading each by itself in a hook that has nothing else.
fn wrong_field(group: &Value) -> Option<String> {
    let odd = |field: &str| group.get(field).is_some_and(|value| Group::deserialize(&json!({field: value})).is_err());
    if odd("matcher") {
        return Some("matcher".into());
    }
    group["hooks"].as_array().into_iter().flatten().filter_map(Value::as_object).find_map(|handler| {
        let kind = handler.get("type")?;
        let least = json!({"type": kind, "command": "a", "server": "a", "tool": "a"});
        if Handler::deserialize(&least).is_err() {
            return Some("type".into());
        }
        let wrong = |field: &String, value: &Value| {
            let mut one = least.clone();
            one[field] = value.clone();
            Handler::deserialize(&one).is_err()
        };
        handler.iter().find(|(field, value)| wrong(field, value)).map(|(field, _)| field.clone())
    })
}

/// What makes Codex load none of the hooks of one of an account's files, named
/// by where it is. `json` is the text of a `hooks.json`, `hooks` its events or
/// those of `config.toml`.
pub(crate) fn not_loaded(json: Option<&str>, hooks: &Value) -> Option<String> {
    let top = json.map(|text| serde_json::from_str::<Value>(text).unwrap_or_default());
    let there = top.as_ref().map_or(!hooks.is_null(), |top| top.get("hooks").is_some());
    if there && !hooks.is_object() {
        return Some("`hooks` is not a table of events".into());
    }
    if let Some(fault) = fault(hooks) {
        return Some(fault);
    }
    let (text, top) = (json?, top?);
    if let Some(key) = top.as_object().and_then(|top| top.keys().find(|k| !matches!(k.as_str(), "description" | "hooks"))) {
        return Some(format!("it has `{key}` at the top, where Codex takes only `description` and `hooks`"));
    }
    match json_events(text) {
        Err(error) => twice(&error).or_else(|| (!any_listed(hooks)).then(|| "Codex cannot read it".into())),
        Ok(_) => None,
    }
}

/// Whether Codex loads the hooks of `name` in an account's folder.
pub(crate) fn loads(account: &crate::held::Dir, name: &str) -> bool {
    read_events(account, name).is_ok()
}

fn read_events(dir: &crate::held::Dir, name: &str) -> Result<Events, Cow<'static, str>> {
    let mut text = String::new();
    let cap = crate::boundary::SETTINGS_MAX;
    let Some(file) = dir.open_file(name).map_err(|_| "the file is linked, inaccessible or not a plain file")? else { return Ok(vec![]) };
    if file.take(cap + 1).read_to_string(&mut text).map_err(|_| "the file could not be read as UTF-8")? as u64 > cap {
        return Err("the file is over the inspection size limit".into());
    }
    if name == "hooks.json" {
        return json_events(&text).map_err(|error| {
            let hooks =
                serde_json::from_str::<Value>(&text).ok().and_then(|mut file| Some(file.get_mut("hooks")?.take())).unwrap_or_default();
            let why = twice(&error).or_else(|| fault(&hooks)).map(Cow::from).or_else(|| any_listed(&hooks).then_some(LISTED.into()));
            why.unwrap_or("invalid hooks JSON, an unknown top-level field or a malformed event".into())
        });
    }
    let doc = text.parse::<toml_edit::DocumentMut>().map_err(|_| "invalid project TOML")?;
    let Some(hooks) = doc.get("hooks") else { return Ok(vec![]) };
    let table = hooks.as_table_like().ok_or("the hooks value is not a table")?;
    let events: serde_json::Map<String, Value> =
        EVENTS.into_iter().filter_map(|(event, ..)| Some((event.to_owned(), toml_json(table.get(event)?)))).collect();
    let events = Value::Object(events);
    HookEvents::deserialize(&events).map(|events| events.0).map_err(|_| {
        let why = fault(&events).map(Cow::from).or_else(|| any_listed(&events).then_some(LISTED.into()));
        why.unwrap_or("a malformed event invalidates the whole hook file".into())
    })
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
        // Codex reads its config through `toml::Value`, which gives a date to a
        // field of text as its text (toml 0.9.11).
        toml_edit::Value::Datetime(value) => json!(value.value().to_string()),
    }
}

// Event name, Codex's trust label, and whether the runtime uses the
// declaration's matcher and additional-context limit.
const EVENTS: [Event; 14] = [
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

fn declaration_hash(label: &str, matcher: Option<&str>, normalized: Value) -> String {
    let mut identity = json!({"event_name": label, "hooks": [normalized]});
    if let Some(matcher) = matcher {
        identity["matcher"] = json!(matcher);
    }
    hooks::identity_hash(identity)
}

/// The label Codex keys the state of an event's hooks by.
pub(crate) fn event_label(event: &str) -> Option<&'static str> {
    EVENTS.into_iter().find(|e| e.0 == event).map(|e| e.1)
}

/// Whether Codex goes by the matcher of a hook of this event. None: it has no
/// such event.
pub(crate) fn matcher_applies(event: &str) -> Option<bool> {
    EVENTS.into_iter().find(|e| e.0 == event).map(|e| e.2)
}

/// The hash Codex would trust `handler` by, for the window's list of an
/// account's own hooks. None where Codex would not run it, and None within
/// where that hash says nothing of an approval (`Handler::unsure`).
pub(crate) fn trust_identity(event: &str, matcher: Option<&str>, handler: &Value) -> Option<Option<String>> {
    let (event, label, matcher_applies, context_applies) = EVENTS.into_iter().find(|e| e.0 == event)?;
    let handler = Handler::deserialize(handler).ok()?;
    let sure = handler.unsure().is_none();
    let (_, normalized) = handler.normalize(event, context_applies).ok()?;
    Some(sure.then(|| declaration_hash(label, matcher.filter(|_| matcher_applies), normalized)))
}

/// Whether one of a group's hooks is one that no grant is given for, whatever
/// the saved approval: the list then has it wait for a review.
pub(crate) fn is_unsure(group: &Value, handler: usize) -> bool {
    let of_group = || group.as_object()?.keys().find(|key| !matches!(key.as_str(), "matcher" | "hooks"));
    Handler::deserialize(&group["hooks"][handler]).is_ok_and(|handler| unsure(of_group(), &handler).is_some())
}

/// Why the hash of `Handler::normalize` is not one to approve a hook by, with
/// the field of its group that Luna does not know.
fn unsure(of_group: Option<&String>, handler: &Handler) -> Option<String> {
    handler.unsure().or_else(|| of_group.map(|field| unknown_reason(field)))
}

/// The `hooks` table of a Codex config as JSON.
pub(crate) fn toml_hooks(text: &str) -> Value {
    text.parse::<toml_edit::DocumentMut>().ok().and_then(|doc| doc.get("hooks").map(toml_json)).unwrap_or_default()
}

#[derive(Deserialize)]
struct Group {
    matcher: Option<String>,
    #[serde(default)]
    hooks: Vec<Handler>,
    #[serde(flatten)]
    unknown: Unknown,
}

/// The fields of a declaration that are not among those Codex 0.180.0 reads.
type Unknown = BTreeMap<String, serde::de::IgnoredAny>;

/// Codex passes over a field it does not know and leaves it out of the hash, so
/// an approval would say nothing of it. The project's file has the name: it is
/// cut, with nothing left in it that a terminal or a log would act on.
fn unknown_reason(field: &str) -> String {
    let field: String = field.chars().take(64).flat_map(char::escape_debug).collect();
    format!("Luna does not know its field `{field}`; review it in Codex")
}

/// `value` as Codex hashes it in a tool's input: a number is a table of its
/// text, which is how serde_json hands one over with `arbitrary_precision`.
fn hashed(value: Value) -> Value {
    match value {
        Value::Number(n) => json!({"$serde_json::private::Number": n.to_string()}),
        Value::Array(values) => values.into_iter().map(hashed).collect(),
        Value::Object(values) => values.into_iter().map(|(key, value)| (key, hashed(value))).collect(),
        other => other,
    }
}

/// A number that Luna has as a float. Codex hashes the digits as a hooks.json
/// spells them, such as 1.50, and those are gone by then.
fn respelled(value: &Value) -> Option<&'static str> {
    match value {
        Value::Number(n) => n.as_f64().filter(|_| n.is_f64()).map(|n| match n {
            0.0 if n.is_sign_negative() => "a negative zero",
            _ if n.abs() >= 2f64.powi(63) => "a number beyond 64 bits",
            _ => "a fraction or an exponent",
        }),
        Value::Array(values) => values.iter().find_map(respelled),
        Value::Object(values) => values.values().find_map(respelled),
        _ => None,
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum OnFailure {
    Continue,
    Block,
}

/// What both kinds of handler that Codex runs have, as its hash takes them in:
/// a default that is written out counts for `onFailure` alone.
struct Shared {
    status_message: Option<String>,
    on_failure: Option<OnFailure>,
    include_workspace_roots: bool,
    additional_context_limit: Option<usize>,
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
        on_failure: Option<OnFailure>,
        #[serde(default)]
        include_workspace_roots: bool,
        additional_context_limit: Option<usize>,
        #[serde(flatten)]
        unknown: Unknown,
    },
    McpTool {
        server: String,
        tool: String,
        #[serde(default, deserialize_with = "mcp_input")]
        input: BTreeMap<String, Value>,
        timeout: Option<u64>,
        status_message: Option<String>,
        on_failure: Option<OnFailure>,
        #[serde(default)]
        include_workspace_roots: bool,
        additional_context_limit: Option<usize>,
        #[serde(flatten)]
        unknown: Unknown,
    },
    Prompt {},
    Agent {},
}

fn mcp_input<'de, D: serde::Deserializer<'de>>(input: D) -> Result<BTreeMap<String, Value>, D::Error> {
    fn representable(value: &Value) -> bool {
        match value {
            Value::Null => false,
            Value::Number(number) => !number.is_u64() || number.as_i64().is_some(),
            Value::Array(values) => values.iter().all(representable),
            Value::Object(values) => values.values().all(representable),
            _ => true,
        }
    }
    let input = BTreeMap::<String, Value>::deserialize(input)?;
    if !input.values().all(representable) {
        return Err(serde::de::Error::custom("MCP hook input is not representable as TOML"));
    }
    Ok(input)
}

impl Handler {
    /// Why the hash of `normalize` is not one to approve the hook by.
    fn unsure(&self) -> Option<String> {
        let (unknown, input) = match self {
            Self::Command { unknown, .. } => (unknown, None),
            Self::McpTool { unknown, input, .. } => (unknown, Some(input)),
            Self::Prompt {} | Self::Agent {} => return None,
        };
        unknown.keys().next().map(|field| unknown_reason(field)).or_else(|| {
            let number = input?.values().find_map(respelled)?;
            Some(format!("Luna cannot approve a tool input with {number}; review it in Codex"))
        })
    }

    fn normalize(self, event: &str, context_applies: bool) -> Result<(String, Value), &'static str> {
        let timeout_sec = |timeout: Option<u64>| match event {
            "SessionEnd" | "Interrupt" => timeout.unwrap_or(1).clamp(1, 3),
            _ => timeout.unwrap_or(600).max(1),
        };
        let mut cannot_block = matches!(event, "SessionEnd" | "PreModelRequest" | "PostModelRequest");
        let (command, mut normalized, shared) = match self {
            Self::Command {
                command,
                command_windows,
                timeout,
                r#async,
                status_message,
                on_failure,
                include_workspace_roots,
                additional_context_limit,
                unknown: _,
            } => {
                let command = if cfg!(windows) { command_windows.unwrap_or(command) } else { command };
                if command.trim().is_empty() {
                    return Err("empty command");
                }
                cannot_block |= r#async;
                let value = json!({"type": "command", "command": &command, "timeout": timeout_sec(timeout), "async": r#async});
                (command, value, Shared { status_message, on_failure, include_workspace_roots, additional_context_limit })
            }
            Self::McpTool { .. } if event == "SessionEnd" => return Err("Codex does not support an MCP tool hook on SessionEnd"),
            Self::McpTool {
                server,
                tool,
                input,
                timeout,
                status_message,
                on_failure,
                include_workspace_roots,
                additional_context_limit,
                unknown: _,
            } => {
                if server.trim().is_empty() || tool.trim().is_empty() {
                    return Err("empty MCP server or tool name");
                }
                let input: Value = input.into_iter().map(|(key, value)| (key, hashed(value))).collect();
                let value = json!({"type": "mcp_tool", "server": &server, "tool": &tool, "input": input, "timeout": timeout_sec(timeout)});
                // Codex takes 0, and anything above this, as this.
                let additional_context_limit = additional_context_limit.map(|limit| if limit == 0 { 10_000 } else { limit.min(10_000) });
                (
                    format!("{server}/{tool}"),
                    value,
                    Shared { status_message, on_failure, include_workspace_roots, additional_context_limit },
                )
            }
            Self::Prompt {} => return Err("Codex does not support prompt hooks"),
            Self::Agent {} => return Err("Codex does not support agent hooks"),
        };
        if cannot_block && shared.on_failure == Some(OnFailure::Block) {
            return Err("Codex takes `onFailure: block` only from a synchronous hook of an event that can be blocked");
        }
        if let Some(status) = shared.status_message {
            normalized["statusMessage"] = json!(status);
        }
        if let Some(on_failure) = shared.on_failure {
            normalized["onFailure"] = json!(on_failure);
        }
        if shared.include_workspace_roots {
            normalized["includeWorkspaceRoots"] = json!(true);
        }
        if let Some(limit) = shared.additional_context_limit.filter(|limit| context_applies && *limit != 2500) {
            normalized["additionalContextLimit"] = json!(limit);
        }
        Ok((command, normalized))
    }
}

#[cfg(test)]
pub(crate) fn with_test_root(root: &str, check: impl FnOnce()) {
    // Other tests may own roots at the same time.
    struct Root<'a>(&'a str);
    impl Drop for Root<'_> {
        fn drop(&mut self) {
            crate::settings::update(|s| s.codex_trusted_roots.retain(|r| r != self.0)).unwrap();
        }
    }
    crate::settings::update(|s| s.codex_trusted_roots.push(root.into())).unwrap();
    let _root = Root(root);
    check();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn pinned_only(roots: &[String]) -> Policy<'_> {
        Policy { roots, refresh: false }
    }

    struct Fixture(PathBuf);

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
            self.with_pin(path, roots, None)
        }

        fn with_pin(&self, path: &Path, roots: &[String], pinned: Option<&GrantSet>) -> ProjectHooks {
            let cwd = path.to_str().unwrap();
            let account = self.0.join("account");
            for_roots(account.to_str().unwrap(), cwd, Some(&trust::override_key(cwd)), pinned_only(roots), true, pinned, None)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_window_offers_the_events_codex_has() {
        let mut offered = luna_window::account_hooks::CODEX_EVENTS;
        let mut known = EVENTS.map(|event| event.0);
        offered.sort_unstable();
        known.sort_unstable();
        assert_eq!(offered, known);
    }

    #[test]
    fn an_accounts_hook_hashes_as_codex_reports_it() {
        // `currentHash` of `hooks/list`, Codex 0.179.0 app-server.
        for (event, matcher, handler, label, hash) in [
            (
                "Stop",
                None,
                json!({"type": "command", "command": "a", "timeout": 5}),
                "stop",
                "8ea23acde6178071459edb166ba9e6af103555180bce4fae61fb8bf15575ebd7",
            ),
            (
                "PreToolUse",
                Some("^shell$"),
                json!({"type": "command", "command": "b", "statusMessage": "m"}),
                "pre_tool_use",
                "852c5d31f9d5b398ed9a46bbc805c7ec53aa4b08ac827c31fd3f5155bcfa1f8c",
            ),
            (
                "UserPromptSubmit",
                Some("x"),
                json!({"type": "command", "command": "c"}),
                "user_prompt_submit",
                "7c96ebb87f4cd36cfa0db19f643ad93eb7ff4590794065279d55a6f60e1bb43c",
            ),
        ] {
            assert_eq!(event_label(event), Some(label));
            assert_eq!(trust_identity(event, matcher, &handler), Some(Some(format!("sha256:{hash}"))), "{event}");
        }
        for handler in [json!({"type": "prompt"}), json!({"type": "command", "command": " "}), Value::Null] {
            assert_eq!(trust_identity("Stop", None, &handler), None, "{handler}");
        }
        assert_eq!(trust_identity("Someday", None, &json!({"type": "command", "command": "a"})), None);
    }

    /// `currentHash` of app-server `hooks/list` for a project's hooks, the same
    /// from Codex 0.179.0 and 0.180.0, on a throwaway account.
    #[test]
    fn the_fields_that_change_what_a_hook_does_are_in_its_hash() {
        let with = |mut handler: Value, more: Value| {
            handler.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            handler
        };
        let command = |more| with(json!({"type": "command", "command": "node check.js"}), more);
        let tool = |more| with(json!({"type": "mcp_tool", "server": "notes", "tool": "add"}), more);
        let all = json!({"onFailure": "block", "includeWorkspaceRoots": true, "additionalContextLimit": 400, "timeout": 5});
        for (event, handler, hash) in [
            ("UserPromptSubmit", command(json!({})), "8b93f528a95b16a0"),
            ("UserPromptSubmit", command(json!({"onFailure": "block"})), "8e31dbda15737d93"),
            ("UserPromptSubmit", command(json!({"onFailure": "continue"})), "32ad4964f0364087"),
            ("UserPromptSubmit", command(json!({"onFailure": null})), "8b93f528a95b16a0"),
            ("UserPromptSubmit", command(json!({"includeWorkspaceRoots": true})), "c18691087f54143f"),
            ("UserPromptSubmit", command(json!({"includeWorkspaceRoots": false})), "8b93f528a95b16a0"),
            ("UserPromptSubmit", command(json!({"additionalContextLimit": 0})), "137bbb0be3f0eba1"),
            ("UserPromptSubmit", command(json!({"additionalContextLimit": 2500})), "8b93f528a95b16a0"),
            ("UserPromptSubmit", command(json!({"additionalContextLimit": 20000})), "c2f6b791c6677ec6"),
            ("UserPromptSubmit", command(json!({"onFailure": "continue", "async": true})), "fc3d93c0c5d1b1ac"),
            ("UserPromptSubmit", command(with(all.clone(), json!({"statusMessage": "Checking"}))), "1dd25089d8097258"),
            ("UserPromptSubmit", tool(json!({})), "790d1803cdf4d600"),
            ("UserPromptSubmit", tool(json!({"onFailure": "block"})), "67c73309b2f53b26"),
            ("UserPromptSubmit", tool(json!({"onFailure": "continue"})), "48d3118ca2b4e196"),
            ("UserPromptSubmit", tool(json!({"includeWorkspaceRoots": true})), "6bb67e4168bedb5b"),
            ("UserPromptSubmit", tool(json!({"includeWorkspaceRoots": false})), "790d1803cdf4d600"),
            ("UserPromptSubmit", tool(json!({"additionalContextLimit": 0})), "04479ad34300fbb4"),
            ("UserPromptSubmit", tool(json!({"additionalContextLimit": 1})), "d48cd261b649603f"),
            ("UserPromptSubmit", tool(json!({"additionalContextLimit": 2500})), "790d1803cdf4d600"),
            ("UserPromptSubmit", tool(json!({"additionalContextLimit": 10000})), "04479ad34300fbb4"),
            ("UserPromptSubmit", tool(json!({"additionalContextLimit": 10001})), "04479ad34300fbb4"),
            ("UserPromptSubmit", tool(with(all, json!({"statusMessage": "Noting", "input": {"b": 1, "a": "x"}}))), "f2f67759dd270b66"),
            ("UserPromptSubmit", tool(json!({"input": {"b": [1, 2.5]}})), "97cef80206b44844"),
            ("UserPromptSubmit", tool(json!({"input": {"b": {"c": 1, "d": [true, "x"]}}})), "e947abe7bd3fcc06"),
            ("UserPromptSubmit", tool(json!({"input": {"b": -1}})), "b50a38943f2a7a9a"),
            ("UserPromptSubmit", tool(json!({"input": {"b": 1e300}})), "09e3a68df22cf42f"),
            ("UserPromptSubmit", tool(json!({"input": {"b": 1e16}})), "e2f720a1a91be14f"),
            ("UserPromptSubmit", tool(json!({"input": {"b": 1e-7}})), "147dd12b82c0fe48"),
            ("Stop", command(json!({"additionalContextLimit": 400})), "2b804d9a182c60e3"),
            ("Stop", command(json!({"onFailure": "block", "includeWorkspaceRoots": true})), "77ad9fadda25c988"),
            ("Stop", tool(json!({"additionalContextLimit": 400})), "1879e2cc31a990df"),
            ("SessionEnd", command(json!({"onFailure": "continue", "includeWorkspaceRoots": true})), "0e0f1d831f08edee"),
            ("PreModelRequest", command(json!({"onFailure": "continue"})), "b398b02c4b6ca5be"),
            ("Interrupt", command(json!({"onFailure": "block"})), "33cc7bd2cf426fd8"),
        ] {
            let (_, label, _, context) = EVENTS.into_iter().find(|e| e.0 == event).unwrap();
            let read = Handler::deserialize(&handler).unwrap();
            let sure = read.unsure().is_none();
            let found = declaration_hash(label, None, read.normalize(event, context).unwrap().1);
            assert_eq!(trust_identity(event, None, &handler), Some(sure.then(|| found.clone())));
            assert!(found.starts_with(&format!("sha256:{hash}")), "{event} {handler}: {found}");
        }
        // Codex lists none of these, and hashes a field it does not know as if
        // it were not there.
        for (event, more) in [
            ("SessionEnd", json!({"onFailure": "block"})),
            ("PreModelRequest", json!({"onFailure": "block"})),
            ("PostModelRequest", json!({"onFailure": "block"})),
            ("Stop", json!({"onFailure": "block", "async": true})),
        ] {
            assert_eq!(trust_identity(event, None, &command(more.clone())), None, "{event} {more}");
        }
        for handler in [command(json!({"onTimeout": "block"})), command(json!({"onfailure": "block"})), tool(json!({"async": true}))] {
            assert_eq!(trust_identity("Stop", None, &handler), Some(None), "{handler}");
            assert!(is_unsure(&json!({"hooks": [handler]}), 0));
        }
        let known = json!({"matcher": "x", "hooks": [command(json!({"onFailure": "block"}))]});
        assert!(!is_unsure(&known, 0) && is_unsure(&with(known, json!({"onlyIf": "x"})), 0));
    }

    /// The text Codex 0.179.0 and 0.180.0 hash for a date in a `config.toml`.
    #[test]
    fn a_date_in_a_tools_input_is_hashed_as_its_text() {
        for (written, text) in [
            ("2020-01-02", "2020-01-02"),
            ("1979-05-27T07:32:00Z", "1979-05-27T07:32:00Z"),
            ("1979-05-27 07:32:00.50-07:00", "1979-05-27T07:32:00.5-07:00"),
            ("1979-05-27T07:32:00", "1979-05-27T07:32:00"),
            ("07:32:00.999999", "07:32:00.999999"),
        ] {
            let read = toml_hooks(&format!("[[hooks.Stop]]\nhooks = [{{ type = \"mcp_tool\", input = {{ b = {written} }} }}]\n"));
            assert_eq!(read["Stop"][0]["hooks"][0]["input"]["b"], text);
        }
    }

    #[test]
    fn a_file_that_is_not_read_says_what_is_in_the_way() {
        let fixture = Fixture::new();
        let dot = fixture.0.join(".codex");
        fs::create_dir(&dot).unwrap();
        let roots = [fixture.0.to_str().unwrap().to_owned()];
        let ok = r#"{"type":"command","command":"ok"}"#;
        let command = |more: &str| format!(r#"{{"hooks":[{ok},{{"type":"command","command":"a",{more}}}]}}"#);
        // The last is of Codex: None where it reads and runs these.
        for (group, why, codex) in [
            (command(r#""timeout":"5""#), "`timeout` under `Stop` has a value", true),
            (command(r#""onFailure":"maybe""#), "`onFailure` under `Stop` has a value", true),
            (command(r#""onFailure":"block","onFailure":"block""#), "`onFailure` is there twice", true),
            (command(r#""commandWindows":"b","command_windows":"c""#), "`commandWindows` is there twice", true),
            (format!(r#"{{"matcher":3,"hooks":[{ok}]}}"#), "`matcher` under `Stop` has a value", true),
            (r#"{"hooks":[{"type":"sonar"}]}"#.into(), "`type` under `Stop` has a value", true),
            (r#"{"hooks":[{"type":"mcp_tool","server":"s","tool":"t","input":{"a":9223372036854775808}}]}"#.into(), "`input` under", true),
            (r#"{"hooks":[{"type":"command"}]}"#.into(), "something under `Stop`", true),
            (format!(r#"["x",[{ok}]]"#), LISTED, false),
            (format!(r#"{{"hooks":[{ok},["command","a"]]}}"#), LISTED, false),
        ] {
            let text = format!(r#"{{"hooks":{{"Stop":[{group}]}}}}"#);
            fs::write(dot.join("hooks.json"), &text).unwrap();
            let plan = fixture.plan(&fixture.0, &roots);
            assert!(plan.grants.entries.is_empty(), "{group}");
            let said = serde_json::to_value(&plan.skipped).unwrap()[0]["reason"].as_str().unwrap().to_owned();
            assert!(said.contains(why), "{group}: {said}");
            let hooks = serde_json::from_str::<Value>(&text).unwrap()["hooks"].take();
            let listed = not_loaded(Some(&text), &hooks);
            assert_eq!(listed.is_some_and(|said| said.contains(why)), codex, "{group}");
        }
        for text in ["[]", "3", r#"{"hooks":3}"#] {
            fs::write(dot.join("hooks.json"), text).unwrap();
            assert!(fixture.plan(&fixture.0, &roots).grants.entries.is_empty());
        }
    }

    #[test]
    fn a_field_luna_does_not_know_is_never_granted_and_is_named() {
        let fixture = Fixture::new();
        let dot = fixture.0.join(".codex");
        fs::create_dir(&dot).unwrap();
        let roots = [fixture.0.to_str().unwrap().to_owned()];
        let write = |more: &str, group: &str| {
            let new = r#""onFailure":"block","includeWorkspaceRoots":true"#;
            let text = format!(
                r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"known",{new}}},{{"type":"command","command":"odd"{more}}}]{group}}}]}}}}"#
            );
            fs::write(dot.join("hooks.json"), text).unwrap();
        };
        let skipped = |plan: &ProjectHooks| serde_json::to_value(&plan.skipped).unwrap();
        let said = |command: &str, field: &str| {
            let reason = format!("Luna does not know its field `{field}`; review it in Codex");
            json!({"event": "Stop", "command": command, "reason": reason})
        };
        write("", "");
        let before = fixture.plan(&fixture.0, &roots);
        assert_eq!((before.grants.entries.len(), skipped(&before)), (2, json!([])));
        // Codex's hash is the same with the field, so neither a new grant nor
        // the session's first ones may be given.
        write(r#","onTimeout":"block""#, "");
        for plan in [fixture.plan(&fixture.0, &roots), fixture.with_pin(&fixture.0, &roots, Some(&before.grants))] {
            assert!(plan.grants.entries.keys().all(|key| key.ends_with(":stop:0:0")) && plan.grants.entries.len() == 1);
            assert_eq!(skipped(&plan), json!([said("odd", "onTimeout")]));
            assert!(plan.withheld.iter().any(|reason| reason.contains("`onTimeout`")));
        }
        write("", r#","onlyIf":"x""#);
        let plan = fixture.plan(&fixture.0, &roots);
        assert_eq!((plan.grants.entries.len(), skipped(&plan)), (0, json!([said("known", "onlyIf"), said("odd", "onlyIf")])));
        let tool = |input: &str| {
            let text = format!(r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"mcp_tool","server":"s","tool":"t","input":{input}}}]}}]}}}}"#);
            fs::write(dot.join("hooks.json"), text).unwrap();
            fixture.plan(&fixture.0, &roots)
        };
        assert_eq!(tool(r#"{"a":[1]}"#).grants.entries.len(), 1);
        for (number, why) in [
            ("1.50", "a fraction or an exponent"),
            ("1e5", "a fraction or an exponent"),
            ("-0", "a negative zero"),
            ("18446744073709551616", "a number beyond 64 bits"),
            ("-9223372036854775809", "a number beyond 64 bits"),
        ] {
            let plan = tool(&format!(r#"{{"a":[{number}]}}"#));
            let reason = format!("Luna cannot approve a tool input with {why}; review it in Codex");
            assert_eq!((plan.grants.entries.len(), skipped(&plan)[0]["reason"].as_str()), (0, Some(reason.as_str())), "{number}");
        }
        // The project writes the name.
        write(&format!(r#","\u001b[2J\u202e{}":1"#, "x".repeat(100)), "");
        let name = format!("\\u{{1b}}[2J\\u{{202e}}{}", "x".repeat(59));
        assert_eq!(skipped(&fixture.plan(&fixture.0, &roots)), json!([said("odd", &name)]));
        // What the person approved in Codex itself is Codex's to run.
        write(r#","onTimeout":"block""#, "");
        let entry = |(key, hash): (&String, &String)| format!("[hooks.state.'{key}']\ntrusted_hash = '{hash}'\n");
        let state: String = before.grants.entries.iter().map(entry).collect();
        fs::write(fixture.0.join("account/config.toml"), state).unwrap();
        let plan = fixture.plan(&fixture.0, &roots);
        assert_eq!((plan.grants.entries.len(), skipped(&plan)), (0, json!([])));
    }

    #[test]
    fn a_file_codex_would_drop_whole_is_told_with_what_is_wrong() {
        let command = json!({"type": "command", "command": "a"});
        let said = |file: Value| not_loaded(Some(&file.to_string()), &file["hooks"]);
        let stop = |handler: Value| json!({"hooks": {"Stop": [{"hooks": [command, handler]}]}});
        for sound in [
            json!({"description": "d", "hooks": {"Stop": [{"hooks": [command]}], "Someday": 3}}),
            json!({"hooks": {}}),
            json!({}),
            stop(json!({"type": "prompt", "prompt": "p"})),
            stop(json!({"type": "command", "command": "a", "onFailure": "block", "includeWorkspaceRoots": true, "later": 1})),
        ] {
            assert_eq!(said(sound.clone()), None, "{sound}");
        }
        assert!(said(json!({"$schema": "x", "hooks": {"Stop": [{"hooks": [command]}]}})).unwrap().contains("`$schema`"));
        for bad in [
            json!({"type": "sonar"}),
            json!({"command": "a"}),
            json!({"type": "command"}),
            json!({"type": "command", "command": "a", "timeout": "5"}),
            json!({"type": "command", "command": "a", "onFailure": "maybe"}),
            json!({"type": "command", "command": "a", "includeWorkspaceRoots": 1}),
            json!("a"),
        ] {
            assert!(said(stop(bad.clone())).unwrap().contains("`Stop`"), "{bad}");
        }
        for odd in [json!({"hooks": []}), json!({"hooks": null})] {
            assert!(said(odd).unwrap().contains("not a table"));
        }
        let twice = r#"{"hooks": {"Stop": [], "Stop": []}}"#;
        assert!(not_loaded(Some(twice), &json!({"Stop": []})).is_some());
        assert_eq!(not_loaded(None, &toml_hooks("model = \"gpt\"\n")), None);
        assert_eq!(not_loaded(None, &toml_hooks("[[hooks.Stop]]\nhooks = [{ type = \"command\", command = \"a\" }]\n")), None);
        assert!(not_loaded(None, &toml_hooks("[[hooks.Stop]]\nhooks = [{ type = \"sonar\" }]\n")).unwrap().contains("`Stop`"));
    }

    #[test]
    fn projects_root_grants_the_resolved_repo_hook_to_chat_and_helper() {
        let fixture = Fixture::new();
        let projects = fixture.0.join("projects");
        let repo = projects.join("repo");
        let nested = repo.join("nested");
        let dot = repo.join(".codex");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&dot).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
        let file = dot.join("hooks.json");
        fs::write(&file, r#"{"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"echo s4-hook"}]}]}}"#).unwrap();
        let account = fixture.0.join("account");
        let account = account.to_str().unwrap();
        let cwd = nested.to_str().unwrap();
        let helper_key = trust::override_key(cwd);
        assert!(for_chat(account, cwd, None, false, None, None).grants.entries.is_empty());
        assert!(for_run(account, cwd, Some(&helper_key), true).grants.entries.is_empty());
        with_test_root(projects.to_str().unwrap(), || {
            let chat_key = trust::trusted_root_key(cwd).unwrap();
            let chat = for_chat(account, cwd, Some(&chat_key), false, None, None);
            let helper = for_run(account, cwd, Some(&helper_key), true);
            let entry = format!("{}:user_prompt_submit:0:0", file.display());
            assert_eq!(chat.grants.entries, helper.grants.entries);
            assert_eq!(helper.grants.entries.len(), 1);
            assert_eq!(helper.grants.entries[&entry], "sha256:b43d70a55aec58d5e169c10036d032973c3da92ea5ef5360b8e3a8139984b5e7");
            assert!(helper.skipped.is_empty());
        });
    }

    #[test]
    fn the_librarys_hooks_go_first_and_a_pin_does_not_know_of_them() {
        let mut project = ProjectHooks::default();
        let key = "/work/site/.codex/hooks.json:stop:0:0".to_string();
        assert!(add_entry(&mut project.grants, key.clone(), "sha256:mine".into()));
        project.granted.insert(key.clone(), ("Stop", "echo done".into()));
        let mut library = GrantSet::default();
        library.grant("/accounts/a/config.toml:stop:0:0".into(), "sha256:shared".into()).unwrap();
        assert_eq!(project.launch_state(&library).len(), 2);
        assert!(project.skipped.is_empty());

        let full = (1..).find_map(|n| library.grant(format!("/accounts/a/config.toml:stop:{n}:0"), "sha256:".repeat(9)).err());
        assert_eq!(full, Some(BUDGET));
        let state = project.launch_state(&library);
        assert!(state.to_string().len() <= 8192 && !state.contains_key(&key));
        assert_eq!(state.len(), library.entries.len());
        assert_eq!(json!(project.skipped), json!([{"event": "Stop", "command": "echo done", "reason": BUDGET}]));
        assert_eq!(project.grants.entries.keys().collect::<Vec<_>>(), [&key], "what is pinned stays as planned");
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
        let before = fixture.plan(&project, &root).grants.launch_state();
        let key = format!("{}:user_prompt_submit:0:0", json.display());
        let end = format!("{}:session_end:0:0", config.display());
        let hash = |state: &InlineTable, key| {
            state.get(key).unwrap().as_inline_table().unwrap().get("trusted_hash").unwrap().as_str().unwrap().to_owned()
        };
        assert_eq!(before.len(), 2);
        // Codex 0.172.0 hooks/list hashes the command with the default
        // timeout and leaves the UserPromptSubmit matcher out.
        assert_eq!(hash(&before, &key), "sha256:44405804d849555aa8a6ac2b735317a37474038fbe50351321ba1627aef3ee52");
        assert_eq!(hash(&before, &end), hooks::trusted_hash("session_end", "end", 1));
        write("different command");
        let after = fixture.plan(&project, &root).grants.launch_state();
        assert_ne!(hash(&before, &key), hash(&after, &key));
        assert_eq!(hash(&before, &end), hash(&after, &end));
        assert_eq!(fs::read_to_string(account_config).unwrap(), "# kept byte for byte\n");

        let outside = fixture.plan(&project, &[]);
        assert!(outside.grants.launch_state().is_empty());
        assert_eq!(
            serde_json::to_value(outside.skipped).unwrap(),
            json!([
                {"event":"UserPromptSubmit","command":"different command","reason":"folder outside codexTrustedRoots"},
                {"event":"SessionEnd","command":"end","reason":"folder outside codexTrustedRoots"}
            ])
        );
    }

    #[test]
    fn account_roots_refresh_both_files_but_a_helper_override_alone_never_does() {
        let fixture = Fixture::new();
        let account = fixture.0.join("account");
        let project = fixture.0.join("project");
        let folder = project.join("child");
        let dot = folder.join(".codex");
        fs::create_dir_all(&dot).unwrap();
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::write(project.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
        let file = dot.join("hooks.json");
        let write = |command| {
            let handler = json!({"type":"command","command":command});
            fs::write(&file, json!({"hooks":{"Stop":[{"hooks":[handler]}]}}).to_string()).unwrap();
        };
        write("first");
        let cwd = folder.to_str().unwrap();
        let config = account.join("config.toml");
        let account = account.to_str().unwrap();
        let key = project.to_str().unwrap();
        let helper = |pin: &GrantSet| for_pinned_run(account, cwd, Some(key), pin);
        let empty = GrantSet::default();
        assert!(helper(&empty).grants.entries.is_empty(), "outside all trusted roots");
        let trusted = format!("[projects.'{key}']\ntrust_level='trusted'\n");
        fs::write(&config, &trusted).unwrap();
        let initial = for_chat(account, cwd, None, false, None, None).grants;
        assert_eq!(initial.entries.len(), 1);
        write("edited");
        fs::write(dot.join("config.toml"), "[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype='command'\ncommand='added'\n").unwrap();
        let resumed = for_chat(account, cwd, None, false, Some(Some(cwd)), Some(&initial));
        let current = helper(&initial);
        assert!(current.skipped.is_empty());
        assert_eq!(current.grants.entries, resumed.grants.entries);
        assert_eq!(current.grants.entries.len(), 2);
        assert_eq!(current.grants.entries[&format!("{}:stop:0:0", file.display())], hooks::trusted_hash("stop", "edited", 600));
        assert_eq!(fs::read_to_string(&config).unwrap(), trusted);
        let off = for_roots(account, cwd, None, pinned_only(&[]), true, Some(&initial), None);
        assert!(off.grants.entries.is_empty());
        fs::write(&config, format!("{trusted}[projects.'{cwd}']\ntrust_level='untrusted'\n")).unwrap();
        assert!(helper(&initial).grants.entries.is_empty());
        fs::write(&config, format!("[projects.'{key}']\ntrust_level='untrusted'\n")).unwrap();
        assert!(helper(&initial).grants.entries.is_empty());
        with_test_root(key, || {
            let on = helper(&initial);
            let off = fixture.plan(&folder, &[key.into()]);
            assert_eq!(on.grants.entries, off.grants.entries);
            assert_eq!(on.grants.entries.len(), 2);
            assert!(on.skipped.is_empty());
            assert_eq!(for_chat(account, cwd, Some(key), false, None, None).grants.entries, on.grants.entries);
        });
    }

    #[test]
    fn trusting_only_the_child_does_not_grant_the_parents_hooks_to_a_helper() {
        let fixture = Fixture::new();
        let repo = fixture.0.join("repo");
        let child = repo.join("child");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
        for folder in [&repo, &child] {
            let dot = folder.join(".codex");
            fs::create_dir_all(&dot).unwrap();
            fs::write(dot.join("hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"ok"}]}]}}"#).unwrap();
        }
        let account = fixture.0.join("account");
        fs::write(account.join("config.toml"), format!("[projects.'{}']\ntrust_level='trusted'\n", child.display())).unwrap();
        let plan = for_run(account.to_str().unwrap(), child.to_str().unwrap(), repo.to_str(), true);
        assert_eq!(plan.grants.entries.len(), 1);
        assert!(plan.grants.entries.contains_key(&format!("{}:stop:0:0", child.join(".codex").join("hooks.json").display())));
    }

    #[test]
    fn a_saved_alias_matches_the_plain_folder_but_a_linked_launch_is_still_refused() {
        let fixture = Fixture::new();
        let project = fixture.0.join("project");
        let alias = fixture.0.join("alias");
        let dot = project.join(".codex");
        fs::create_dir_all(&dot).unwrap();
        fs::write(dot.join("hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"ok"}]}]}}"#).unwrap();
        crate::checkout::link_dir(&alias, &project);
        let account = fixture.0.join("account");
        fs::write(account.join("config.toml"), format!("[projects.'{}']\ntrust_level='trusted'\n", alias.display())).unwrap();
        let plan = |path: &Path| for_run(account.to_str().unwrap(), path.to_str().unwrap(), None, true);
        assert_eq!(plan(&project).grants.entries.len(), 1);
        assert!(plan(&alias).grants.entries.is_empty());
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
        let account = fixture.0.join("account");
        fs::write(account.join("config.toml"), format!("[projects.'{}']\ntrust_level='trusted'\n", outer.display())).unwrap();
        let account = account.to_str().unwrap();
        let cwd = nested.to_str().unwrap();
        assert!(for_chat(account, cwd, None, false, None, None).grants.entries.is_empty());
        assert!(for_pinned_run(account, cwd, Some(cwd), &GrantSet::default()).grants.entries.is_empty());
        let plan = fixture.plan(&nested, &roots);
        let state = plan.grants.launch_state();
        assert_eq!(state.len(), 1);
        assert!(state.contains_key(&format!("{}:stop:0:0", nested.join(".codex").join("hooks.json").display())));
        assert!(fixture.plan(outside.parent().unwrap(), &roots).grants.launch_state().is_empty(), "a sibling with the same path prefix");
        let dot = nested.join(".codex");
        fs::remove_dir_all(&dot).unwrap();
        crate::checkout::link_dir(&dot, &outside);
        let plan = fixture.plan(&nested, &roots);
        assert!(plan.grants.launch_state().is_empty());
        let report = serde_json::to_value(plan.skipped).unwrap();
        assert_eq!(report, json!([{"reason": "hooks not inspected: the .codex directory is linked, inaccessible or not a directory"}]));
    }

    #[test]
    fn malformed_hook_files_are_rejected_whole_and_unhandled_hooks_are_reported() {
        let fixture = Fixture::new();
        let dot = fixture.0.join(".codex");
        fs::create_dir(&dot).unwrap();
        let roots = [fixture.0.to_str().unwrap().to_owned()];
        let file = dot.join("hooks.json");
        for text in [
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"valid"}]}],"SessionStart":false}}"#,
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"valid"}]}]},"unknown":true}"#,
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"mcp_tool","server":"s","tool":"t","input":{"value":null}}]}],"SessionStart":[{"hooks":[{"type":"command","command":"valid"}]}]}}"#,
        ] {
            fs::write(&file, text).unwrap();
            let plan = fixture.plan(&fixture.0, &roots);
            assert!(plan.grants.launch_state().is_empty());
            assert!(matches!(plan.skipped.as_slice(), [SkippedHook::Diagnostic { .. }]));
        }
        fs::write(&file, r#"{"hooks":{"Stop":[{"hooks":[{"type":"prompt"},{"type":"agent"}]}],"SessionEnd":[{"hooks":[{"type":"mcp_tool","server":"s","tool":"t"}]}]}}"#).unwrap();
        let plan = fixture.plan(&fixture.0, &roots);
        assert_eq!(plan.skipped.len(), 3);
        assert!(plan.skipped.iter().all(|item| matches!(item, SkippedHook::Diagnostic { .. })));
        fs::write(dot.join("config.toml"), "[hooks]\nStop = [{hooks=[{type='command',command='valid'}]}]\nSessionStart = 7\n").unwrap();
        assert!(fixture.plan(&fixture.0, &roots).grants.launch_state().is_empty());
    }

    #[test]
    fn a_new_worktree_needs_a_main_checkout_and_a_resume_needs_the_same_folder() {
        let fixture = Fixture::new();
        let other = fixture.0.join("account");
        let path = fixture.0.to_str().unwrap();
        assert!(chat_refusal(path, false, None).is_none());
        assert!(chat_refusal(path, true, None).is_some());
        fs::create_dir(fixture.0.join(".git")).unwrap();
        fs::write(fixture.0.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
        assert!(chat_refusal(path, true, None).is_none());
        assert!(chat_refusal(path, false, Some(None)).is_some());
        assert!(chat_refusal(path, false, Some(other.to_str())).is_some());
        assert!(chat_refusal(path, false, Some(Some(path))).is_none());
    }

    #[test]
    fn only_a_saved_isolated_worktree_can_reuse_the_trusted_main_checkout_pin_outside_the_roots() {
        let fixture = Fixture::new();
        let main = fixture.0.join("main");
        let account = fixture.0.join("account");
        let worktree = account.join("worktrees").join("1234").join("main");
        let other = account.join("worktrees").join("abcd").join("main");
        let file = main.join(".codex").join("hooks.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"marker"}]}]}}"#).unwrap();
        for (name, folder) in [("first", &worktree), ("other", &other)] {
            let admin = main.join(".git/worktrees").join(name);
            fs::create_dir_all(&admin).unwrap();
            fs::create_dir_all(folder.join(".codex")).unwrap();
            fs::write(folder.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
            fs::write(admin.join("commondir"), "../..\n").unwrap();
            fs::write(admin.join("gitdir"), format!("{}\n", folder.join(".git").display())).unwrap();
        }
        fs::write(main.join(".git/HEAD"), "ref: refs/heads/main").unwrap();
        let main = main.to_str().unwrap();
        let worktree = worktree.to_str().unwrap();
        let account = account.to_str().unwrap();
        let start = || for_chat(account, main, Some(main), true, None, None).grants;
        let resume = |cwd, pin: &GrantSet| for_chat(account, cwd, Some(main), false, Some(Some(worktree)), Some(pin)).grants;
        assert!(start().entries.is_empty());
        let mut pin = GrantSet::default();
        with_test_root(main, || {
            let first = start();
            assert_eq!(
                first.entries,
                BTreeMap::from([(format!("{}:stop:0:0", file.display()), hooks::trusted_hash("stop", "marker", 600))])
            );
            pin = serde_json::from_value(serde_json::to_value(first).unwrap()).unwrap();
            let resumed = resume(worktree, &pin);
            assert_eq!(resumed.entries, pin.entries);
            assert_eq!(resumed.launch_cwd(), Some(worktree));
            assert!(resume(other.to_str().unwrap(), &pin).entries.is_empty());
            assert!(for_pinned_run(account, worktree, Some(main), &pin).grants.entries.is_empty());
            let ordinary = for_chat(account, main, Some(main), false, None, None).grants;
            assert!(resume(worktree, &ordinary).entries.is_empty());
            let mut unrelated = pin.clone();
            unrelated.isolated_main = trust::project_trust(account);
            assert!(resume(worktree, &unrelated).entries.is_empty());
        });
        assert!(resume(worktree, &pin).entries.is_empty());
        with_test_root(main, || {
            fs::remove_file(&file).unwrap();
            let empty = start();
            assert!(empty.entries.is_empty());
            fs::write(file, r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"changed"}]}]}}"#).unwrap();
            assert_eq!(resume(worktree, &empty).entries.len(), 1);
            let refreshed = resume(worktree, &pin);
            assert_eq!(refreshed.entries.len(), 1);
            assert_ne!(refreshed.entries, pin.entries);
        });
    }

    #[test]
    fn a_folder_without_declarations_has_no_withheld_grant_to_log() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.0.join(".codex")).unwrap();
        let account = fixture.0.join("account");
        let plan = for_roots(account.to_str().unwrap(), fixture.0.to_str().unwrap(), None, pinned_only(&[]), false, None, None);
        assert!(plan.withheld.is_empty());
    }

    #[test]
    fn an_untrusted_layer_and_a_full_launch_table_have_distinct_reasons_even_on_the_first_pinned_turn() {
        let fixture = Fixture::new();
        let dot = fixture.0.join(".codex");
        fs::create_dir(&dot).unwrap();
        let hooks = vec![json!({"type":"command","command":"marker"}); 180];
        fs::write(dot.join("hooks.json"), json!({"hooks":{"Stop":[{"hooks":hooks}]}}).to_string()).unwrap();
        fs::write(dot.join("config.toml"), "[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype='command'\ncommand='last'\n").unwrap();
        let cwd = fixture.0.to_str().unwrap();
        let roots = [cwd.to_owned()];
        let account = fixture.0.join("account");
        fs::write(account.join("config.toml"), format!("[projects.'{cwd}']\ntrust_level='untrusted'\n")).unwrap();
        let untrusted = for_roots(account.to_str().unwrap(), cwd, None, pinned_only(&roots), true, None, None);
        assert!(untrusted.grants.entries.is_empty());
        assert_eq!(serde_json::to_value(untrusted.skipped).unwrap()[0]["reason"], "project layer not trusted by Codex");

        let first = for_roots(account.to_str().unwrap(), cwd, Some(cwd), pinned_only(&roots), false, None, None);
        assert!(first.skipped.is_empty());
        assert!(first.grants.budget_truncated);
        assert!(!first.grants.entries.is_empty());
        assert!(first.grants.launch_state().to_string().len() <= 8192);
        let pin: GrantSet = serde_json::from_value(serde_json::to_value(&first.grants).unwrap()).unwrap();
        let rechecked = fixture.with_pin(&fixture.0, &roots, Some(&pin));
        assert_eq!(first.grants.entries, rechecked.grants.entries);
        assert_eq!(rechecked.skipped.len(), 64);
        for hook in rechecked.skipped {
            assert_eq!(serde_json::to_value(hook).unwrap()["reason"], "hook launch state exceeds 8192 bytes");
        }
        fs::remove_file(dot.join("hooks.json")).unwrap();
        let later = fixture.with_pin(&fixture.0, &roots, Some(&pin));
        assert!(later.grants.entries.is_empty());
        assert_eq!(serde_json::to_value(later.skipped).unwrap(), json!([{"event":"Stop","command":"last","reason":INCOMPLETE}]));
    }

    #[test]
    fn with_refresh_off_a_session_keeps_its_original_grants_after_a_turn_or_a_restart() {
        let fixture = Fixture::new();
        let cwd = &fixture.0;
        let roots = [cwd.to_str().unwrap().to_owned()];
        let dot = cwd.join(".codex");
        fs::create_dir(&dot).unwrap();
        let write = |commands: &[&str]| {
            let hooks: Vec<_> = commands.iter().map(|command| json!({"type":"command","command":command})).collect();
            fs::write(dot.join("hooks.json"), json!({"hooks":{"Stop":[{"hooks":hooks}]}}).to_string()).unwrap();
        };
        write(&["first", "kept"]);
        let first = fixture.plan(cwd, &roots).grants;
        assert_eq!(first.entries.len(), 2);
        write(&["edited", "kept", "later"]);
        let restored: GrantSet = serde_json::from_value(serde_json::to_value(&first).unwrap()).unwrap();
        for pin in [&first, &restored] {
            let carried = fixture.with_pin(cwd, &roots, Some(pin));
            assert_eq!(carried.grants.entries.len(), 1);
            let (key, hash) = carried.grants.entries.first_key_value().unwrap();
            assert!(key.ends_with(":stop:0:1"));
            assert_eq!(first.entries.get(key), Some(hash));
            assert_eq!(
                serde_json::to_value(carried.skipped).unwrap(),
                json!([
                    {"event":"Stop", "command":"edited", "reason":"changed since the session started"},
                    {"event":"Stop", "command":"later", "reason":"added after the session started"}
                ])
            );
        }
        let fresh = fixture.plan(cwd, &roots);
        assert_eq!(fresh.grants.entries.len(), 3);
        assert!(fresh.skipped.is_empty());
    }

    #[test]
    fn the_linked_checkout_uses_the_main_checkout_hook_key() {
        let fixture = Fixture::new();
        let main = fixture.0.join("main");
        let worktree = fixture.0.join("registered-worktree");
        let admin = main.join(".git").join("worktrees").join("linked");
        fs::create_dir_all(&admin).unwrap();
        for folder in [&main, &worktree] {
            let hooks = folder.join(".codex");
            fs::create_dir_all(&hooks).unwrap();
            fs::write(hooks.join("hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"marker"}]}]}}"#).unwrap();
        }
        fs::write(worktree.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        fs::write(admin.join("commondir"), "../..\n").unwrap();
        fs::write(admin.join("gitdir"), format!("{}\n", worktree.join(".git").display())).unwrap();
        let plan = fixture.plan(&worktree, &[fixture.0.to_str().unwrap().into()]);
        let state = plan.grants.launch_state();
        assert_eq!(state.len(), 1);
        assert!(state.contains_key(&format!("{}:stop:0:0", main.join(".codex").join("hooks.json").display())));
        assert!(chat_refusal(worktree.to_str().unwrap(), true, None).is_some());
        let account = fixture.0.join("account");
        fs::write(account.join("config.toml"), format!("[projects.'{}']\ntrust_level='trusted'\n", main.display())).unwrap();
        let saved = || for_run(account.to_str().unwrap(), worktree.to_str().unwrap(), None, true);
        assert_eq!(saved().grants.entries, plan.grants.entries);
        let dot = worktree.join(".codex");
        fs::remove_dir_all(&dot).unwrap();
        assert!(saved().grants.entries.is_empty());
        fs::create_dir(&dot).unwrap();
        assert_eq!(saved().grants.entries, plan.grants.entries);
        for (only, reason) in [(&main, "folder outside codexTrustedRoots"), (&worktree, ".codex directory outside codexTrustedRoots")] {
            let plan = fixture.plan(&worktree, &[only.to_str().unwrap().into()]);
            assert!(plan.grants.launch_state().is_empty());
            assert_eq!(serde_json::to_value(plan.skipped).unwrap()[0]["reason"], reason);
        }
    }

    #[cfg(windows)]
    #[test]
    fn an_aliased_launch_uses_the_long_hook_key_and_refuses_special_paths() {
        let fixture = Fixture::new();
        let project = fixture.0.join("Long Project With Spaces");
        let dot = project.join(".codex");
        fs::create_dir_all(&dot).unwrap();
        fs::write(dot.join("hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"marker"}]}]}}"#).unwrap();
        let roots = [fixture.0.to_str().unwrap().into()];
        // Case and separators always exercise resolution. Add an actual DOS
        // alias where the test volume assigns short names.
        let alternate = PathBuf::from(project.to_str().unwrap().to_lowercase().replace('\\', "/"));
        for alias in std::iter::once(alternate).chain(crate::checkout::short_alias(&project)) {
            let grants = fixture.plan(&alias, &roots).grants;
            assert_eq!(grants.launch_cwd(), project.to_str());
            assert!(grants.launch_state().contains_key(&format!("{}:stop:0:0", dot.join("hooks.json").display())));
            let project_key = trust::override_key(alias.to_str().unwrap());
            let [_, flag] = trust::trust_override(&project_key);
            let parsed: toml_edit::DocumentMut = flag.parse().unwrap();
            assert_eq!(parsed["projects"].as_inline_table().unwrap().iter().next().unwrap().0, project.to_str().unwrap());
        }
        for path in [format!(r"\\?\{}", project.display()), format!("{}.", project.display()), r"\\example\share".into()] {
            let plan = fixture.plan(Path::new(&path), &roots);
            assert!(plan.grants.launch_state().is_empty());
            assert!(matches!(plan.skipped.as_slice(), [SkippedHook::Diagnostic { .. }]));
        }
        let link = fixture.0.join("root-link");
        crate::checkout::link_dir(&link, &project);
        let plan = fixture.plan(&project, &[link.to_str().unwrap().into()]);
        assert!(plan.grants.launch_state().is_empty());
        assert!(matches!(plan.skipped.first(), Some(SkippedHook::Diagnostic { reason }) if reason.contains("configured trusted root")));
    }
}
