//! `luna_session_list` and `luna_session_get`, `luna_account_list` and
//! `luna_account_get`: the compact rows a caller polls, and one item whole.

use crate::agents::admission::refuse_luna;
use crate::agents::ask::state_of;
use crate::agents::read::transcript_path;
use crate::agents::registry::{descendants, is_descendant, is_dev, is_self, persons_chat_in, reg, scope_all_in, write_reach, Registry};
use crate::agents::spawn::account::allowed_account_dirs;
use crate::agents::spawn::places;
use crate::agents::teardown::unread_until;
use crate::boundary::AbsPath;
use crate::mcp::size;
use crate::provider::Provider;
use crate::throttle::now_ms;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AccountRow {
    pub provider: Provider,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) blocked: Option<crate::account_blocks::Blocked>,
    /// The settings a helper gets here unless the spawn says otherwise, for
    /// the caller's folder: the flags as `spawn` echoes them.
    pub defaults: Value,
    /// The models a helper may ask for here, each with its name and levels:
    /// the account's own list for Claude Code (a full id works too; the four
    /// aliases where Luna knows none yet), Codex's catalog. Only
    /// when asked (`models: true`): Codex's catalog is most of what a listing
    /// weighs, and a caller lists far more often than it picks a model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<Value>>,
    /// Its usage as the window last showed it (see `account_usage`); none
    /// before the window has said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
}

/// The models a helper may ask for on the account at `path`.
fn models_of(provider: Provider, path: &str) -> Vec<Value> {
    match provider {
        Provider::Claude => crate::claude::models::models_known(path)
            .into_iter()
            .map(|m| {
                serde_json::json!({ "id": m.id(), "name": m.display_name, "efforts": m.efforts, "defaultEffort": m.default_effort, "more": m.more })
            })
            .collect(),
        Provider::Codex => crate::codex::models::models_known(path)
            .into_iter()
            .map(|m| serde_json::json!({ "id": m.slug, "name": m.display_name, "efforts": m.efforts, "defaultEffort": m.default_effort }))
            .collect(),
    }
}

/// What `luna_session_get` says of a chat the window runs beyond its state: its turn's
/// start from the activity tracker, and from its transcript when the CLI last
/// wrote there — the screen is no measure, a spinner paints through a hung
/// call — the model and how full its context is.
fn chat_signs(pty: &crate::pty::PtyManager, id: &str, provider: Provider) -> crate::background::Signs {
    chat_signs_at(pty, id, provider, transcript_path(pty, id).as_deref()).0
}

fn chat_signs_at(
    pty: &crate::pty::PtyManager,
    id: &str,
    provider: Provider,
    path: Option<&std::path::Path>,
) -> (crate::background::Signs, Option<String>, Option<String>) {
    let turn_started_at = crate::activity::turn_started_ms(id).and_then(crate::background::iso);
    let Some(path) = path else {
        return (crate::background::Signs { turn_started_at, ..Default::default() }, None, None);
    };
    let last_activity_at = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| crate::background::iso(d.as_millis() as u64));
    let (resolved_model, answered_effort, rerouted_model) = match provider {
        Provider::Claude => (crate::claude::session::last_model(path), None, None),
        // The rollout names the model a turn is to run on before asking it:
        // the one that answered is the last with tokens spent after it.
        Provider::Codex => {
            let turn = crate::codex::session::turn_models(path);
            let (model, effort) = turn.answered.map_or((None, None), |(model, effort)| (Some(model), effort));
            (model, effort, turn.rerouted)
        }
    };
    let folder = pty.probe(id).and_then(|p| p.working_dir());
    let launch = pty.compaction_launch(id, folder);
    let context = crate::background::Context::read(path, id, provider, launch.as_ref()).map(|(context, _)| context);
    let left_running = crate::activity::left_running(id);
    (
        crate::background::Signs { turn_started_at, last_activity_at, resolved_model, context, left_running, ..Default::default() },
        answered_effort,
        rerouted_model,
    )
}

/// What `luna_session_list` is asked: whose sessions, which of them, how many.
/// Check the registry filters before looking up CLI ids or reading state.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionQuery {
    /// `mine` (the default): the caller's helpers and theirs; `all`: every session.
    pub scope: Option<String>,
    /// Only these, of any session: a row says no more of another's than `scope` lets it.
    pub ids: Option<Vec<String>>,
    pub state: Option<Vec<String>>,
    pub provider: Option<String>,
    pub account: Option<String>,
    /// A window group, 1-based as the title bar counts (I = 1), or `mine`.
    pub group: Option<Value>,
    /// Text in the name, folder, account or id, or a CLI id prefix, any case.
    pub q: Option<String>,
    pub limit: Option<usize>,
    /// Where the page before ended (`nextCursor`).
    pub cursor: Option<String>,
}

/// How many rows a page holds unless asked, and at most.
const PAGE: usize = 50;
const PAGE_MAX: usize = 200;

/// One row of `luna_session_list`: what is on hand without reading a transcript
/// or asking git. `luna_session_get` has the rest.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// See `state_of`.
    pub state: &'static str,
    /// What it waits on, by id, for `luna_session_answer`: a background helper's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask_id: Option<String>,
    /// The owner if it cannot be inferred from the caller.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub turns_ended: u32,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SessionPage {
    pub me: String,
    pub sessions: Vec<SessionSummary>,
    /// More past this page: pass it as `cursor`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// Of the sessions asked for by id, those Luna does not know.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unknown: Vec<String>,
}

fn can_name(r: &Registry, caller: &str, id: &str) -> bool {
    persons_chat_in(r, caller) || is_self(r, caller, id) || is_descendant(r, caller, id)
}

/// A helper names only itself and the sessions under it (`persons_chat_in`):
/// asked for others by id, it is refused, naming them.
fn ids_in_reach(r: &Registry, caller: &str, ids: &[String]) -> Result<(), String> {
    let past: Vec<&str> = ids.iter().filter(|id| r.known.contains_key(*id) && !can_name(r, caller, id)).map(String::as_str).collect();
    if past.is_empty() {
        return Ok(());
    }
    Err(format!("{} not under you: a helper looks only at itself and its own helpers and theirs", past.join(", ")))
}

/// The 1-based group `group` asks for, `mine` resolved against the caller's.
fn group_asked(group: Option<&Value>, mine: Option<u32>) -> Result<Option<u32>, String> {
    let Some(v) = group else { return Ok(None) };
    if v.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case("mine")) {
        return mine.map(Some).ok_or_else(|| "your session is in no window group, so \"mine\" matches nothing".to_string());
    }
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .filter(|g| *g >= 1)
        .map(|g| Some(g as u32))
        .ok_or_else(|| format!("group {v} is neither a number from 1 nor \"mine\""))
}

/// The same id as diagnostics, without reading a transcript for its title or model.
fn cli_session_id(id: &str) -> Option<String> {
    crate::background::session_id(id).or_else(|| {
        let pty = crate::pty::manager();
        let p = pty.probe(id)?;
        match p.provider {
            Provider::Claude => pty.claude_conversation_id(&p),
            Provider::Codex => crate::codex::session::current_thread_id(&crate::codex::session::Live {
                chat_id: id,
                cwd: &p.cwd,
                spawned_at_ms: p.spawned_at_ms,
                resume: p.resume.as_deref(),
                account_path: &p.account_path,
            }),
        }
    })
}

fn cli_id_prefix(text: &str) -> bool {
    (8..=36).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')
}

pub(crate) enum SessionTarget {
    Metadata,
    Read,
    Send,
}

/// Resolve once, before the tool checks the Luna id as usual. Even the list
/// of alternatives in an ambiguity error must stay within the tool's reach.
pub(crate) fn resolve_session(caller: &str, id: &str, scope: Option<&str>, target: SessionTarget) -> Result<String, String> {
    let unknown = || format!("unknown session {id}; luna_session_list lists them");
    let reachable = |r: &Registry, key: &str, all: bool| {
        if is_dev(key) && !is_dev(caller) {
            return false;
        }
        match target {
            SessionTarget::Metadata => can_name(r, caller, key),
            SessionTarget::Read | SessionTarget::Send => {
                key != caller
                    && (all || is_descendant(r, caller, key))
                    && (!matches!(target, SessionTarget::Send) || write_reach(r, caller, key).is_ok())
            }
        }
    };
    let mut ids: Vec<_> = {
        let r = reg().lock().unwrap_or_else(|e| e.into_inner());
        if r.known.contains_key(id) {
            return Ok(id.to_owned());
        }
        let all = scope_all_in(&r, caller, scope)?;
        if id.len() != 36 || !cli_id_prefix(id) {
            return Err(unknown());
        }
        r.known.keys().filter(|key| reachable(&r, key, all)).cloned().collect()
    };
    // Both CLIs can switch conversations in place. Look up the current one
    // outside the registry lock, then check ownership again after the I/O.
    ids.retain(|key| cli_session_id(key).is_some_and(|cli| cli.eq_ignore_ascii_case(id)));
    let r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let all = scope_all_in(&r, caller, scope)?;
    ids.retain(|key| r.known.contains_key(key) && reachable(&r, key, all));
    if ids.len() > 1 {
        ids.sort_unstable();
        return Err(format!("ambiguous CLI session id; use one of these Luna ids: {}", ids.join(", ")));
    }
    ids.pop().ok_or_else(unknown)
}

/// List the caller's sessions, every session with scope "all", or the requested ids.
pub fn session_list(caller: &str, q: &SessionQuery) -> Result<SessionPage, String> {
    let limit = q.limit.unwrap_or(PAGE).clamp(1, PAGE_MAX);
    let from: usize = match q.cursor.as_deref() {
        None | Some("") => 0,
        Some(c) => c.parse().map_err(|_| format!("cursor {c:?} is not one a page gave; leave it out to start over"))?,
    };
    let text = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_lowercase);
    let mut unknown = Vec::new();
    let rows: Vec<_> = {
        let r = reg().lock().unwrap_or_else(|e| e.into_inner());
        let all = scope_all_in(&r, caller, q.scope.as_deref())?;
        let group = group_asked(q.group.as_ref(), r.groups.get(caller).map(|g| g + 1))?;
        ids_in_reach(&r, caller, q.ids.as_deref().unwrap_or_default())?;
        let visible = |id: &str| !is_dev(id) || is_dev(caller);
        let mut ids: Vec<String> = match &q.ids {
            Some(asked) => {
                let mut out: Vec<String> = Vec::new();
                for id in asked {
                    if out.contains(id) || unknown.contains(id) {
                        continue;
                    }
                    if r.known.contains_key(id) && visible(id) {
                        out.push(id.clone());
                    } else {
                        unknown.push(id.clone());
                    }
                }
                out
            }
            None if all => r.known.keys().filter(|id| visible(id)).cloned().collect(),
            None => descendants(&r, caller),
        };
        if q.ids.is_none() {
            ids.sort();
        }
        ids.into_iter()
            .filter_map(|id| {
                let k = r.known.get(&id)?;
                let name = r.names.get(&id).cloned().unwrap_or_default();
                let keep = q.provider.as_deref().is_none_or(|p| k.provider.as_str() == p)
                    && q.account.as_deref().is_none_or(|a| k.account == a)
                    && group.is_none_or(|g| r.groups.get(&id).map(|x| x + 1) == Some(g));
                if !keep {
                    return None;
                }
                let told = all || is_self(&r, caller, &id) || is_descendant(&r, caller, &id);
                let parent = k.parent.as_ref().filter(|p| p.as_str() != caller).cloned();
                let found =
                    text.as_deref().is_none_or(|t| [&name, &k.folder, &k.account, &id].iter().any(|f| f.to_lowercase().contains(t)));
                Some((id, name, parent, told, found))
            })
            .collect()
    };
    let prefix = text.as_deref().filter(|t| cli_id_prefix(t));
    let wanted = q.state.as_ref().filter(|s| !s.is_empty());
    let matched = rows.into_iter().filter_map(|(id, name, parent, told, found)| {
        if !found {
            let prefix = prefix?;
            if !cli_session_id(&id)?.get(..prefix.len())?.eq_ignore_ascii_case(prefix) {
                return None;
            }
            // A handover during the lookup can put this row outside the selection.
            let r = reg().lock().unwrap_or_else(|e| e.into_inner());
            let all = scope_all_in(&r, caller, q.scope.as_deref()).ok()?;
            let visible = if q.ids.is_some() { can_name(&r, caller, &id) } else { all || is_descendant(&r, caller, &id) };
            if !visible || !r.known.contains_key(&id) {
                return None;
            }
        }
        let (state, ask) = state_of(&id);
        if wanted.is_some_and(|w| !w.iter().any(|s| s == state)) {
            return None;
        }
        Some((id, name, parent, told, state, ask))
    });
    let mut sessions = Vec::new();
    let mut next_cursor = None;
    // What one answer carries, less the rest of this one.
    let mut room = size::ANSWER.saturating_sub(size::of_value(&unknown) + size::of_value(&caller) + 100).max(size::ANSWER / 4);
    for (id, name, parent, told, state, ask) in matched.skip(from) {
        let row = SessionSummary {
            ask_id: ask.and_then(|a| a.id).filter(|_| told),
            turns_ended: crate::activity::turn_state(&id).map(|t| t.turns_ended).unwrap_or(0),
            name,
            parent,
            state,
            id,
        };
        let size = size::of_value(&row);
        if sessions.len() == limit || (size > room && !sessions.is_empty()) {
            next_cursor = Some((from + sessions.len()).to_string());
            break;
        }
        room = room.saturating_sub(size);
        sessions.push(row);
    }
    Ok(SessionPage { me: caller.to_string(), sessions, next_cursor, unknown })
}

/// The session's identity, turn and ask. Read extra groups only when requested.
pub fn session_get(caller: &str, id: &str, all: bool, include: &[String]) -> Result<Map<String, Value>, String> {
    let (known, name, told, task, group, left) = {
        let r = reg().lock().unwrap_or_else(|e| e.into_inner());
        ids_in_reach(&r, caller, &[id.to_string()])?;
        let known = r
            .known
            .get(id)
            .filter(|_| !is_dev(id) || is_dev(caller))
            .ok_or_else(|| format!("unknown session {id}; luna_session_list lists them"))?;
        let told = all || is_self(&r, caller, id) || is_descendant(&r, caller, id);
        let task = r.tasks.get(id).filter(|_| told).cloned();
        let group = r.groups.get(id).map(|g| g + 1);
        let left = r.auto.get(id).and_then(|a| a.idle_since.map(|since| since.saturating_add(a.idle_limit()))).map(|until| {
            let unread = r.owed.iter().filter(|((_, target), _)| target == id).filter_map(|(_, o)| unread_until(o)).max();
            until.max(unread.unwrap_or(0))
        });
        (known.clone(), r.names.get(id).cloned().unwrap_or_default(), told, task, group, left)
    };
    let (state, ask) = state_of(id);
    let turns_ended = crate::activity::turn_state(id).map_or(0, |t| t.turns_ended);
    let mut out = Map::from_iter([
        ("id".into(), json!(id)),
        ("name".into(), json!(name)),
        ("provider".into(), json!(known.provider)),
        ("account".into(), json!(known.account)),
        ("state".into(), json!(state)),
        ("turnsEnded".into(), json!(turns_ended)),
    ]);
    if let Some(parent) = known.parent {
        out.insert("parent".into(), json!(parent));
    }
    if let Some(ask) = ask.filter(|_| told) {
        out.insert("ask".into(), json!(ask));
    }
    if let Some(task) = task {
        out.insert("task".into(), json!(task));
    }
    let wants = |group| include.iter().any(|g| g == group);
    if wants("places") {
        out.insert("places".into(), json!(places(caller)));
    }
    if wants("settings") {
        let mut settings = known.settings;
        if let Some(o) = settings.as_object_mut() {
            o.remove(crate::agents::authority::UNRESTRICTED);
            o.remove(crate::agents::authority::REPORTED_OTHER);
        }
        out.insert("settings".into(), settings);
    }
    let pty = crate::pty::manager();
    if wants("paths") {
        let cwd =
            pty.probe(id).map(|p| p.cwd).or_else(|| crate::background::working_dir(id)).filter(|c| !crate::pty::same_dir(c, &known.folder));
        out.insert("folder".into(), json!(known.folder));
        if let Some(cwd) = cwd {
            out.insert("cwd".into(), json!(cwd));
        }
        if let Some(path) = transcript_path(pty, id) {
            out.insert("transcript".into(), json!(path.to_string_lossy()));
        }
    }
    if wants("diagnostics") {
        let signs = crate::background::signs(id).unwrap_or_else(|| chat_signs(pty, id, known.provider));
        if let Ok(Value::Object(fields)) = serde_json::to_value(signs) {
            out.extend(fields);
        }
        out.insert("group".into(), json!(group));
        if let Some(until) = left {
            out.insert("deletesInMin".into(), json!(until.saturating_sub(now_ms()).div_ceil(60_000)));
        }
        if let Some(session_id) = cli_session_id(id) {
            out.insert("sessionId".into(), json!(session_id));
        }
        if let Some(version) = crate::cli::session_version(id) {
            out.insert("cliVersion".into(), json!(version));
        }
    }
    Ok(out)
}

/// Read through the window's core command. The IPC caller supplies an ID, never a path
/// or settings to interpret, and receives no tokens or unredacted command.
pub(crate) fn session_properties(id: String) -> Result<Option<luna_window::dto::SessionProperties>, String> {
    use crate::applied::{PropertyScrub, REDACTED};
    use luna_window::dto::{custom_property_value, ContextUse, RelatedSession, SessionProperties};
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return Err("invalid session ID".into());
    }
    let scrub = PropertyScrub::new(&[]);
    let identifier = |value: &str| scrub.id(value).to_owned();
    let (known, title, parent, mut children, child_count) = {
        let r = reg().lock().unwrap_or_else(|e| e.into_inner());
        let Some(known) = r.known.get(&id).filter(|_| !is_dev(&id)).cloned() else { return Ok(None) };
        let related = |id: &str| RelatedSession {
            id: identifier(id),
            title: r.names.get(id).map(|name| scrub.text(name, 1024).to_owned()).unwrap_or_else(|| identifier(id)),
            status: None,
        };
        let parent = known.parent.as_deref().map(related);
        let mut children = r.known.iter().filter(|(_, k)| k.parent.as_deref() == Some(&id)).map(|(id, _)| related(id)).collect::<Vec<_>>();
        children.sort_unstable_by(|a, b| (&a.title, &a.id).cmp(&(&b.title, &b.id)));
        let child_count = children.len();
        children.truncate(128);
        (known, r.names.get(&id).cloned(), parent, children, child_count)
    };
    for child in &mut children {
        use crate::activity::Turn;
        child.status = crate::activity::turn_state(&child.id).and_then(|state| match state.turn {
            Turn::Busy => Some("working".into()),
            Turn::Waiting => Some("waiting".into()),
            _ => None,
        });
    }
    let pty = crate::pty::manager();
    let helper = crate::background::helper_properties(&id);
    let role = helper.as_ref().map_or_else(
        || {
            if known.is_persons_chat() {
                "chat"
            } else if known.tools {
                "lead"
            } else {
                "helper"
            }
        },
        |h| h.role,
    );
    let probe = pty.probe(&id);
    let transcript = if helper.is_some() { crate::background::transcript(&id) } else { transcript_path(pty, &id) };
    let conversation = crate::background::session_id(&id)
        .or_else(|| match known.provider {
            Provider::Claude => probe.as_ref().and_then(|p| {
                crate::claude::session::conversation_id(p.pid, p.resume.as_deref(), &p.cwd, p.spawned_at_ms, &p.account_path)
            }),
            Provider::Codex => {
                transcript.as_ref().and_then(|p| crate::codex::session::parse_name(p.file_name()?.to_str()?)).map(|(_, id)| id)
            }
        })
        .or_else(|| known.properties_launch.as_ref().and_then(|(_, launch)| launch.conversation.clone()))
        .map(|id| identifier(&id));
    let folder = crate::background::working_dir(&id)
        .or_else(|| probe.as_ref().and_then(|probe| probe.working_dir()))
        .or_else(|| probe.as_ref().map(|probe| probe.cwd.clone()))
        .unwrap_or(known.folder);
    let (status, _) = if known.provider == Provider::Codex && helper.is_none() {
        super::ask::state_with_ask(&id, || crate::codex::session::cached_ask(&id, transcript.as_deref()?))
    } else {
        state_of(&id)
    };
    let turns = crate::activity::turn_state(&id).map(|state| state.turns_ended);
    let (signs, answered_effort, rerouted_model) = if let Some(helper) = &helper {
        let mut signs = crate::background::signs(&id).unwrap_or_default();
        let mut effort = None;
        if known.provider == Provider::Codex {
            if let Some(model) = &helper.observed_model {
                signs.resolved_model = Some(model.clone());
            } else if let Some((model, turn_effort)) =
                transcript.as_deref().and_then(|path| crate::codex::session::turn_models(path).answered)
            {
                signs.resolved_model = Some(model);
                effort = turn_effort;
            } else {
                signs.resolved_model = None;
            }
        }
        (signs, effort, helper.rerouted_model.clone())
    } else {
        chat_signs_at(pty, &id, known.provider, transcript.as_deref())
    };
    let id_value = |value: String| identifier(&value);
    let text = |key| known.settings[key].as_str().filter(|value| !value.is_empty()).map(identifier);
    // Nobody named one, and Luna passed none.
    let own = known.settings["modeFrom"] == "cli";
    let mode = || match known.provider {
        Provider::Claude => match text("permissionMode").filter(|mode| mode != crate::claude::defaults::OWN_MODE) {
            Some(mode) => Some(format!("At launch: --permission-mode {mode}")),
            None => own.then(|| "Not set in Luna: Claude Code uses its own settings".into()),
        },
        Provider::Codex => {
            // `read-only` with the network goes as a permission profile, not
            // as a `sandbox_mode` (codex/launch.rs `READ_ONLY_NET`).
            let network = known.settings["networkEnabled"] == true;
            let mut set: Vec<String> =
                [("approval_policy", "approval"), ("approvals_reviewer", "approvalsReviewer"), ("sandbox_mode", "sandbox")]
                    .into_iter()
                    .filter(|(_, setting)| !(network && *setting == "sandbox"))
                    .filter_map(|(key, setting)| Some(format!("{key} {}", text(setting).filter(|v| v != crate::codex::defaults::OWN)?)))
                    .collect();
            if network {
                set.push("a permission profile: extends :read-only, network.enabled true".into());
            }
            if set.is_empty() {
                return own.then(|| "Not set in Luna: Codex uses its own config".into());
            }
            Some(format!("At launch: {}", set.join(" · ")))
        }
    };
    let constraints = super::spawn::constraints_of(&known.settings)
        .into_iter()
        .take(128)
        .map(|c| format!("{} · {}", identifier(&c.from), scrub.text(&c.text, 4096)))
        .collect();
    let launch = helper.as_ref().and_then(|h| h.launch.as_ref()).or_else(|| known.properties_launch.as_ref().map(|(_, r)| r.as_ref()));
    let resolved = launch.and_then(|r| r.resolved_model.clone());
    let launch_model = resolved.clone().or_else(|| launch.and_then(|r| r.model.clone())).or_else(|| {
        let value = helper.as_ref().and_then(|h| h.model.as_deref()).or_else(|| known.settings["model"].as_str())?;
        (!value.is_empty()).then(|| {
            if known.provider == Provider::Claude && crate::claude::models::ALIASES.contains(&value) {
                scrub.observed_model(value)
            } else {
                custom_property_value("model", value)
            }
        })
    });
    let launch_effort = launch.and_then(|r| r.effort.clone()).or_else(|| {
        let value = helper.as_ref().map(|h| h.effort.as_str()).or_else(|| known.settings["effort"].as_str())?;
        (!value.is_empty()).then(|| custom_property_value("effort", value))
    });
    let checkout = crate::checkout::properties(&folder).map(|mut checkout| {
        checkout.repository = scrub.text(&checkout.repository, 4096).to_owned();
        checkout.branch = checkout.branch.map(|branch| scrub.text(&branch, 1024).to_owned());
        checkout
    });
    Ok(Some(SessionProperties {
        title: title.map(|title| scrub.text(&title, 1024).to_owned()),
        provider: Some(match known.provider {
            Provider::Claude => luna_window::Provider::Claude,
            Provider::Codex => luna_window::Provider::Codex,
        }),
        account: Some(id_value(known.account)),
        conversation,
        role: Some(role.into()),
        parent,
        children,
        child_count,
        constraints,
        launch_model,
        launch_model_comparable: resolved.is_some(),
        launch_effort,
        answered_model: signs.resolved_model.map(|value| scrub.observed_model(&value)),
        answered_effort: answered_effort
            .map(|value| scrub.observed_effort(&value).map_or_else(|| custom_property_value("effort", &value), str::to_owned)),
        rerouted_model: rerouted_model.map(|value| scrub.observed_model(&value)),
        checkout,
        folder: Some(scrub.text(&folder, 4096).to_owned()),
        permission: helper.as_ref().and_then(|h| h.mode.clone()).or_else(mode).map(|v| if v.len() <= 256 { v } else { REDACTED.into() }),
        status: Some(status.into()),
        started_ms: helper.as_ref().map(|h| h.started_ms).or_else(|| known.properties_launch.as_ref().map(|(started, _)| *started)),
        turn_started_at: signs.turn_started_at,
        last_activity: signs.last_activity_at,
        turns,
        pid: helper.as_ref().and_then(|h| h.pid).or_else(|| probe.as_ref().and_then(|p| p.pid)),
        context: signs.context.map(|c| ContextUse { pct: c.pct, tokens: c.tokens, window: c.window, basis: c.basis.into() }),
        transcript: transcript.map(|p| scrub.text(&p.to_string_lossy(), 4096).to_owned()),
        tools: Some(known.tools),
        tools_seen_ms: known.tools_seen_ms,
        servers: helper.as_ref().and_then(|h| h.servers.clone()),
        launch: helper.and_then(|h| h.launch).or_else(|| known.properties_launch.map(|(_, record)| (*record).clone())),
    }))
}

/// One row of `luna_account_list`: an account agents may spawn on, and its
/// usage as the window last showed it.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub provider: Provider,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) blocked: Option<crate::account_blocks::Blocked>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
}

/// `luna_account_list`: every account folder an agent may use, `provider`'s alone
/// if given.
pub fn account_list(provider: Option<&str>) -> Result<Vec<AccountSummary>, String> {
    let usage = reg().lock().unwrap_or_else(|e| e.into_inner()).usage.clone();
    Ok(allowed_account_dirs()?
        .into_iter()
        .filter(|a| provider.is_none_or(|p| a.provider.as_str() == p))
        .map(|a| AccountSummary {
            blocked: crate::account_blocks::for_account(a.provider, &a.path),
            usage: usage.get(&format!("{}/{}", a.provider.as_str(), a.name)).cloned(),
            provider: a.provider,
            name: a.name,
        })
        .collect())
}

/// `luna_account_get`: one account with what a helper gets on it in `folder`
/// (default: the caller's), its usage and the models it may ask for. The
/// folder, named or the caller's own, is refused where a spawn would refuse
/// it, in or above Luna's own, before any account or settings file is read.
pub fn account_get(caller: &str, name: &str, provider: Option<&str>, folder: Option<AbsPath>) -> Result<AccountRow, String> {
    let folder = match folder {
        Some(f) => String::from(f),
        None => reg().lock().unwrap_or_else(|e| e.into_inner()).known.get(caller).map(|k| k.folder.clone()).unwrap_or_default(),
    };
    // A blank one (a caller registered with none) reads no project.
    let folder = if folder.trim().is_empty() {
        String::new()
    } else {
        refuse_luna(&folder)?;
        folder
    };
    let found: Vec<_> =
        allowed_account_dirs()?.into_iter().filter(|a| a.name == name && provider.is_none_or(|p| a.provider.as_str() == p)).collect();
    if found.len() > 1 {
        return Err(format!("both providers have an account {name:?}: say which with provider"));
    }
    let Some(a) = found.into_iter().next() else {
        return Err(format!("no account {name:?} agents may use; luna_account_list lists them"));
    };
    Ok(account_row(a, &folder))
}

fn account_row(a: crate::accounts::AccountInfo, folder: &str) -> AccountRow {
    let defaults = match a.provider {
        Provider::Claude => crate::claude::defaults::flags(&a.path, folder),
        Provider::Codex => crate::codex::defaults::helper_defaults(&a.path, folder).0,
    };
    let usage = reg().lock().unwrap_or_else(|e| e.into_inner()).usage.get(&format!("{}/{}", a.provider.as_str(), a.name)).cloned();
    AccountRow {
        blocked: crate::account_blocks::for_account(a.provider, &a.path),
        models: Some(models_of(a.provider, &a.path)),
        provider: a.provider,
        name: a.name,
        defaults,
        usage,
    }
}

/// What the CLI has on disk about a live session: its cwd, ids and title.
pub(super) fn disk_meta(p: &crate::pty::ActivityProbe) -> Option<crate::pty::SessionMeta> {
    match p.provider {
        Provider::Claude => crate::claude::session::meta(p.pid, p.resume.as_deref(), &p.cwd, p.spawned_at_ms, &p.account_path),
        Provider::Codex => crate::codex::session::meta(&crate::codex::session::Live {
            chat_id: &p.id,
            cwd: &p.cwd,
            spawned_at_ms: p.spawned_at_ms,
            resume: p.resume.as_deref(),
            account_path: &p.account_path,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::registry::{reg, register};

    #[test]
    fn an_account_row_has_models_only_when_asked() {
        let row = |models| AccountRow {
            provider: Provider::Codex,
            name: "one".into(),
            defaults: serde_json::json!({}),
            models,
            usage: None,
            blocked: None,
        };
        assert_eq!(serde_json::to_value(row(None)).unwrap(), serde_json::json!({ "provider": "codex", "name": "one", "defaults": {} }));
        let with = serde_json::to_value(row(Some(vec![serde_json::json!({ "id": "gpt-5.5" })]))).unwrap();
        assert_eq!(with["models"], serde_json::json!([{ "id": "gpt-5.5" }]));
    }

    #[test]
    fn account_get_reports_which_default_a_helper_would_get() {
        crate::codex::config::use_empty_machine_layers_for_test();
        let root = std::env::temp_dir().join(format!("luna-account-mode-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let defaults = |provider| {
            account_row(crate::accounts::AccountInfo { provider, name: "one".into(), path: root.to_string_lossy().into_owned() }, "")
                .defaults
        };
        let codex = defaults(Provider::Codex);
        assert_eq!(codex["modeFrom"], "luna");
        assert_eq!(codex["approval"], "on-request");
        assert_eq!(codex["sandbox"], "workspace-write");
        std::fs::write(root.join("config.toml"), "default_permissions = \":workspace\"\n").unwrap();
        let codex = defaults(Provider::Codex);
        assert_eq!(codex["modeFrom"], "cli");
        assert_eq!(codex["approval"], Value::Null, "not set in its config");
        assert_eq!((&codex["sandbox"], &codex["defaultPermissions"]), (&Value::Null, &":workspace".into()));
        if !crate::claude::defaults::managed_mode_for_test() {
            let claude = defaults(Provider::Claude);
            assert_eq!(claude["modeFrom"], "luna");
            assert_eq!(claude["permissionMode"], "auto");
            std::fs::write(root.join("settings.json"), r#"{ "permissions": { "defaultMode": "plan" } }"#).unwrap();
            let claude = defaults(Provider::Claude);
            assert_eq!(claude["modeFrom"], "cli");
            assert_eq!(claude["permissionMode"], "plan");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_page_of_sessions_ends_where_one_answer_does() {
        let register_one = |id: &str, parent: Option<&str>| {
            register(id, Provider::Claude, "/p", "/acc/anthropic/one", parent, parent.is_none(), serde_json::json!({}));
        };
        register_one("big-me", None);
        let ids: Vec<String> = (0..120).map(|n| format!("big-{n:03}")).collect();
        for id in &ids {
            register_one(id, Some("big-me"));
            crate::agents::registry::set_name(id, &"\u{e9}\"\\".repeat(80), true);
        }
        let (mut got, mut cursor, mut pages) = (Vec::new(), None, 0);
        loop {
            let page = session_list("big-me", &SessionQuery { limit: Some(PAGE_MAX), cursor, ..Default::default() }).unwrap();
            let size = size::of_answer(&json!(page));
            assert!(size <= size::ANSWER, "{size}");
            got.extend(page.sessions.into_iter().map(|s| s.id));
            (cursor, pages) = (page.next_cursor, pages + 1);
            if cursor.is_none() {
                break;
            }
        }
        assert!(got == ids && pages > 1, "{} in {pages}", got.len());
        for id in ids.iter().map(String::as_str).chain(["big-me"]) {
            crate::agents::teardown::forget(id);
        }
    }

    #[test]
    fn session_list_filters_by_group_and_text_and_pages() {
        let none = serde_json::json!({});
        register("grp-me", Provider::Claude, "C:\\work\\luna", "C:\\acc\\anthropic\\one", None, true, none.clone());
        register("grp-peer", Provider::Codex, "C:\\work\\shop", "C:\\acc\\openai\\two", None, false, none.clone());
        register("grp-far", Provider::Claude, "C:\\work\\luna", "C:\\acc\\anthropic\\one", None, false, none.clone());
        register("grp-loose", Provider::Claude, "C:\\work\\luna", "C:\\acc\\anthropic\\one", None, false, none.clone());
        for i in 0..3 {
            register(
                &format!("grp-kid-{i}"),
                Provider::Claude,
                "C:\\work\\luna",
                "C:\\acc\\anthropic\\one",
                Some("grp-me"),
                false,
                none.clone(),
            );
        }
        // Added to what is there and not said as `chat_names` says it: the window's
        // whole list, which would let go of every other test's waiting chat.
        {
            let mut r = reg().lock().unwrap();
            r.names
                .extend([("grp-me", "builder"), ("grp-peer", "Tester"), ("grp-far", "docs")].map(|(k, v)| (k.to_string(), v.to_string())));
            r.groups.extend([("grp-me", 1), ("grp-peer", 1), ("grp-far", 0)].map(|(k, v)| (k.to_string(), v)));
        }
        let ids = |caller: &str, q: SessionQuery| -> Vec<String> {
            session_list(caller, &q).unwrap().sessions.into_iter().map(|s| s.id).filter(|id| id.starts_with("grp-")).collect()
        };
        let all = |q: SessionQuery| SessionQuery { scope: Some("all".into()), ..q };
        // Its own by default; every session with scope all.
        assert_eq!(ids("grp-me", SessionQuery::default()), ["grp-kid-0", "grp-kid-1", "grp-kid-2"]);
        // Groups go out 1-based, as the title bar counts them.
        let by = |g: Value| all(SessionQuery { group: Some(g), ..Default::default() });
        assert_eq!(ids("grp-me", by(serde_json::json!("mine"))), ["grp-me", "grp-peer"]);
        assert_eq!(ids("grp-me", by(serde_json::json!(1))), ["grp-far"]);
        assert_eq!(ids("grp-me", by(serde_json::json!("2"))), ["grp-me", "grp-peer"]);
        assert!(session_list("grp-loose", &by(serde_json::json!("mine"))).is_err(), "a session in no group has no mine");
        assert!(session_list("grp-me", &by(serde_json::json!(0))).is_err());
        let q = |text: &str| all(SessionQuery { q: Some(text.into()), ..Default::default() });
        assert_eq!(ids("grp-me", q("tester")), ["grp-peer"], "name, any case");
        assert_eq!(ids("grp-me", q("shop")), ["grp-peer"], "folder");
        let codex = all(SessionQuery { provider: Some("codex".into()), q: Some("grp-".into()), ..Default::default() });
        assert_eq!(ids("grp-me", codex), ["grp-peer"]);
        // A page at a time, the cursor going on where the last ended.
        let page = |cursor: Option<&str>| {
            session_list("grp-me", &SessionQuery { limit: Some(2), cursor: cursor.map(str::to_owned), ..Default::default() }).unwrap()
        };
        let first = page(None);
        assert_eq!(first.sessions.len(), 2);
        let next = first.next_cursor.clone().expect("one more");
        let second = page(Some(&next));
        assert_eq!(second.sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["grp-kid-2"]);
        assert!(second.next_cursor.is_none());
        assert!(session_list("grp-me", &SessionQuery { cursor: Some("x".into()), ..Default::default() }).is_err());
        // A row is small: what it costs a caller that polls.
        assert_eq!(json!(first.sessions[0]), json!({ "id": "grp-kid-0", "state": "exited", "turnsEnded": 0 }));
        // Named, any session, and unknown ones said.
        let named =
            session_list("grp-me", &SessionQuery { ids: Some(vec!["grp-far".into(), "grp-gone".into()]), ..Default::default() }).unwrap();
        assert_eq!(named.sessions.len(), 1);
        assert_eq!(named.unknown, ["grp-gone"]);
        register("grp-grandkid", Provider::Claude, "C:/p", "C:/acc/anthropic/one", Some("grp-kid-0"), false, json!({}));
        let nested = session_list("grp-me", &SessionQuery { ids: Some(vec!["grp-grandkid".into()]), ..Default::default() }).unwrap();
        assert_eq!(json!(nested.sessions[0])["parent"], "grp-kid-0");
        crate::agents::teardown::forget("grp-grandkid");
        for i in 0..3 {
            crate::agents::teardown::forget(&format!("grp-kid-{i}"));
        }
    }

    #[test]
    fn session_get_has_only_the_groups_requested() {
        let none = serde_json::json!({});
        register("sg-me", Provider::Claude, "C:\\work\\luna", "C:/acc/anthropic/one", None, true, none.clone());
        register(
            "sg-kid",
            Provider::Claude,
            "C:\\work\\luna",
            "C:/acc/anthropic/one",
            Some("sg-me"),
            false,
            serde_json::json!({ "model": "m", "modeFrom": "luna" }),
        );
        let get = |groups: &[&str]| {
            json!(session_get("sg-me", "sg-kid", false, &groups.iter().map(|g| g.to_string()).collect::<Vec<_>>()).unwrap())
        };
        assert_eq!(
            get(&[]),
            json!({
                "id": "sg-kid", "name": "", "provider": "claude", "account": "one",
                "state": "exited", "turnsEnded": 0, "parent": "sg-me"
            })
        );
        assert_eq!(get(&["paths"])["folder"], "C:\\work\\luna");
        assert_eq!(get(&["settings"])["settings"], json!({ "model": "m", "modeFrom": "luna" }));
        assert!(get(&["diagnostics"]).get("turnStartedAt").is_some());
        assert!(get(&["places"])["places"]["of"].is_number());
        assert!(get(&["paths"]).get("settings").is_none());
        let combined = get(&["settings", "paths"]);
        assert_eq!(combined["settings"]["model"], "m");
        assert_eq!(combined["folder"], "C:\\work\\luna");
        assert!(combined.get("turnStartedAt").is_none() && combined.get("places").is_none());
        assert!(session_get("sg-me", "sg-nobody", false, &[]).err().unwrap().contains("luna_session_list"));
        crate::agents::teardown::forget("sg-kid");
        crate::agents::teardown::forget("sg-me");
    }
}
