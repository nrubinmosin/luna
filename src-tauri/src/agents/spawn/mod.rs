//! `luna_session_spawn`: a helper run in the background here, in the core, its account,
//! folder and role settled first. A spawn under way is on disk until a
//! helper comes of it (`SpawnUnderWay`).

pub(crate) mod account;
pub(super) mod background;
pub(crate) use background::model_id;
pub(super) mod folder;
mod role;
pub(super) mod settle;

use crate::agents::admission::{plain_text, refuse_luna};
use crate::agents::authority::{self, Need};
use crate::agents::operator::{self, Detail, Named, Question, Verdict};
use crate::agents::registry::{depth_of, reg, stands, top_chat, Registry, TOKEN_GONE};
use crate::agents::said::{first_words, TASK_CHARS};
use crate::agents::spawn::account::{allowed_account_dirs, list_provider, pick_from_list, signed_in, AccountChoice};
#[cfg(test)]
pub(crate) use crate::agents::spawn::background::{background_spec_for_test, background_spec_on_for_test};
use crate::agents::spawn::background::{spawn_background, Settled};
use crate::agents::spawn::folder::caller_worktree;
use crate::agents::spawn::role::settle_role;
use crate::provider::Provider;
use crate::throttle::now_ms;
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// How many sessions under a line's top chat may be at work at once, all
/// generations counted, unless the person sets otherwise
/// (`Settings::max_helpers`), and the range they may set it in: each place is
/// a turn running, its CLI process and its tokens. A value past the range, in
/// a file written by hand, is held to it where it is read.
pub(crate) const HELPERS_DEFAULT: u32 = luna_window::starts::MAX_HELPERS;
pub(crate) const HELPERS_RANGE: std::ops::RangeInclusive<u32> = 1..=64;

/// The most sessions one line may have at work under its top chat, as the
/// person set it, held to `HELPERS_RANGE` whatever the file says. Reads the
/// settings file's stamp: called before any lock is held. The helpers' gate
/// reads it from there (background/places.rs `set_most`).
pub(crate) fn max_descendants() -> usize {
    let known = crate::settings::known();
    let most = known.as_ref().map_or(HELPERS_DEFAULT, |s| s.max_helpers);
    let most = most.clamp(*HELPERS_RANGE.start(), *HELPERS_RANGE.end()) as usize;
    // The default is not kept for the person's number: nothing starts until
    // that is read (`crate::starts`), and then it counts at once.
    if known.is_ok() {
        crate::background::set_most(most);
    }
    most
}

/// A child of a child may exist; a child of that may not have tools.
const MAX_TOOL_DEPTH: usize = 1;

/// What an agent asks for. Everything but the prompt may be left to the
/// account's defaults.
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct SpawnParams {
    pub provider: Option<String>,
    pub account: Option<AccountAsk>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    /// Codex's `approval_policy`, `approvals_reviewer` and `sandbox_mode`.
    pub approval: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approvals_reviewer: Option<String>,
    pub sandbox: Option<String>,
    /// Codex's `network.enabled` of a permission profile, on in its read-only
    /// sandbox, which `sandbox_mode` cannot say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_enabled: Option<bool>,
    pub folder: Option<String>,
    pub prompt: String,
    pub name: Option<String>,
    pub tools: Option<bool>,
    /// Deleted once its answer is out (see `reap`). This and the others not
    /// written with the record of a spawn under way are written beside it
    /// (`SpawnTaken`), as every chat-ties.json has had them.
    #[serde(skip_serializing)]
    pub auto_delete: Option<bool>,
    /// A background helper a core's going stopped mid-turn starts its next
    /// turn by itself under the core after it (`background::resume_stopped`).
    /// Kept in the settings it runs with.
    #[serde(skip_serializing)]
    pub resume_on_restart: Option<bool>,
    /// The `requestKey` the spawn came with, which notices name its answer by
    /// (said.rs `Request`); the retry itself is the dispatcher's.
    #[serde(skip_serializing)]
    pub request_key: Option<String>,
    /// Without the edit tools (Claude Code); in a read-only sandbox (Codex).
    pub read_only: Option<bool>,
    /// The agent it runs as: Claude Code's `--agent`.
    pub agent: Option<String>,
    /// Keeps the MCP servers and connectors its account has (claude.ai's,
    /// Codex's apps), which a helper otherwise starts without.
    #[serde(skip_serializing)]
    pub connectors: Option<bool>,
    /// What the helper and every session under it are to keep to, added word
    /// for word to what its caller was given (`Constraint`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraints: Option<String>,
}

/// One spawn's `constraints`, and the session whose spawn gave them. A
/// session's are its caller's, then its own spawn's: set once at the spawn,
/// never changed, and passed down whole to every session it starts. Text,
/// not enforcement: a session is told them as the last of its role layers
/// (library/role.rs), at every start and resume, and the mode it runs in
/// is what it was.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Constraint {
    pub from: String,
    pub text: String,
}

/// The most one spawn's constraints may hold, and a whole chain's, in bytes:
/// all of it goes into every turn of every session under it, and on a Codex
/// command line (library/role.rs `CODEX_ROLE_MAX`).
pub const CONSTRAINT_MAX: usize = 4 * 1024;
pub const CONSTRAINTS_MAX: usize = 16 * 1024;

/// The constraints a session carries, as its registry settings keep them
/// (`"constraints"`); none where it has none or they will not read.
pub fn constraints_of(settings: &serde_json::Value) -> Vec<Constraint> {
    serde_json::from_value(settings["constraints"].clone()).unwrap_or_default()
}

/// The chain a spawn by `caller` gives its helper: the caller's own, then
/// what the spawn adds, checked and held to the caps.
pub(super) fn constraints_for(caller: &str, carried: Vec<Constraint>, added: Option<&str>) -> Result<Vec<Constraint>, String> {
    let mut chain = carried;
    if let Some(text) = added.map(str::trim).filter(|t| !t.is_empty()) {
        plain_text(text).map_err(|e| format!("constraints: {e}"))?;
        if text.len() > CONSTRAINT_MAX {
            return Err(format!("constraints come to {} bytes, over the {CONSTRAINT_MAX} one spawn may add", text.len()));
        }
        chain.push(Constraint { from: caller.to_string(), text: text.to_string() });
    }
    let total: usize = chain.iter().map(|c| c.text.len()).sum();
    if total > CONSTRAINTS_MAX {
        return Err(format!(
            "constraints come to {total} bytes with those the caller carries, over the {CONSTRAINTS_MAX} a chain may hold"
        ));
    }
    Ok(chain)
}

/// `account` in a spawn: a name, or names to choose from (`pick_from_list`).
/// Once `spawn` has settled it, the one name taken.
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(untagged)]
pub enum AccountAsk {
    One(String),
    List(Vec<String>),
}

impl SpawnParams {
    /// The account's name, once `spawn` has settled it.
    pub(super) fn account_name(&self) -> Option<&str> {
        match &self.account {
            Some(AccountAsk::One(name)) => Some(name),
            _ => None,
        }
    }
}

/// A `luna_session_spawn` taken on, in `chat-ties.json` until a helper has come of it and
/// its caller is owed by that: a core going before then leaves the caller an error
/// from the call, or nothing at all, and this is what the next core tells it from.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SpawnTaken {
    pub(super) request: u64,
    pub(super) caller: String,
    /// What was asked, its account and folder settled.
    pub(super) params: SpawnParams,
    /// What `params` does not write (`SpawnParams::auto_delete`).
    pub(super) auto_delete: Option<bool>,
    pub(super) resume_on_restart: bool,
    #[serde(default)]
    pub(super) connectors: bool,
    pub(super) in_worktree: Option<String>,
    pub(super) account_path: String,
    /// The session it came to, as soon as there is one (`spawn_is`).
    pub(super) helper: Option<String>,
    /// That session owes its caller by now, whatever has become of the debt since,
    /// and no core after this is to make it owe again (`take_up_spawns`).
    #[serde(default)]
    pub(super) owed_placed: bool,
    /// Read from what the last core left: no call waits on it any more.
    #[serde(skip)]
    pub(super) left_by_core: bool,
    /// Given up on, as far as starting goes: a helper still being made for it is
    /// refused (`spawn_is`), so what its caller is told stays true.
    #[serde(skip)]
    pub(super) settled: bool,
    /// What its caller is to be told, once worked out (`settle_spawns`).
    #[serde(skip)]
    pub(super) news: Option<String>,
}

/// A spawn's record for as long as its call runs, however that ends.
pub(super) struct SpawnUnderWay(pub(super) u64);

impl SpawnUnderWay {
    /// On disk before anything is made. `replaces`: the record of the spawn this
    /// asks for again, gone in the same hold, as two would start two after a restart.
    /// A place on its caller's line is promised to it first (background/places.rs
    /// `promise_place`), counted in the hold every helper turn is claimed under,
    /// with the turns at work and those waiting for a place there: two spawns at
    /// once cannot both take the last place, nor a spawn one a waiting turn is
    /// owed. Refused, nothing is recorded.
    pub(super) fn begin(
        caller: &str,
        params: &SpawnParams,
        account_path: &str,
        in_worktree: Option<&str>,
        replaces: Option<u64>,
    ) -> Result<SpawnUnderWay, String> {
        let most = max_descendants();
        let taken = SpawnTaken {
            request: 0,
            caller: caller.to_string(),
            params: params.clone(),
            auto_delete: params.auto_delete,
            resume_on_restart: params.resume_on_restart == Some(true),
            connectors: params.connectors == Some(true),
            in_worktree: in_worktree.map(str::to_owned),
            account_path: account_path.to_string(),
            helper: None,
            owed_placed: false,
            left_by_core: false,
            settled: false,
            news: None,
        };
        let request = {
            let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
            let request = r.next_request;
            r.next_request += 1;
            request
        };
        if crate::background::promise_place(caller, request, most).is_err() {
            let why = refusal(caller, &crate::background::lines(), most);
            refused_a_place(&mut reg().lock().unwrap_or_else(|e| e.into_inner()), caller);
            return Err(why);
        }
        {
            let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(old) = replaces {
                r.spawns.remove(&old);
            }
            r.spawns.insert(request, SpawnTaken { request, ..taken });
        }
        crate::background::save();
        Ok(SpawnUnderWay(request))
    }
}

/// Whether `caller` may spawn one more of the `most` its line may have at work
/// (`max_descendants`), as its line stands now: the early look, before folders
/// and logins are read; `begin` counts again where it promises the place.
fn room_now(caller: &str, most: usize) -> Result<(), String> {
    let lines = crate::background::lines();
    let taken = lines.taken(&lines.top(caller));
    if taken.in_use() + taken.waiting < most {
        return Ok(());
    }
    Err(refusal(caller, &lines, most))
}

/// What a caller refused a place for a spawn is told: what takes the places
/// on its line, and how it can free one itself.
fn refusal(caller: &str, lines: &crate::background::Lines, most: usize) -> String {
    let top = lines.top(caller);
    let taken = lines.taken(&top);
    let mut more = Vec::new();
    if taken.promised > 0 {
        more.push(format!("{} spawn(s) under way", taken.promised));
    }
    if taken.waiting > 0 {
        more.push(format!("{} turn(s) waiting for a place", taken.waiting));
    }
    let more = if more.is_empty() { String::new() } else { format!(", and {}", more.join(" and ")) };
    let full = if top == caller {
        let at_work = if taken.at_work.is_empty() { "none".to_string() } else { taken.at_work.join(", ") };
        format!("all {most} places under you are taken: at work {at_work}{more}")
    } else {
        format!("all {most} places on your line, under its top chat {top}, are taken: {} at work{more}", taken.at_work.len())
    };
    format!("{full}. {AT_WORK}. {}", free_first(caller, lines, &taken.at_work))
}

/// What takes a place, as a refusal for want of one says it.
const AT_WORK: &str = "A place is taken by a helper with a turn running or waiting on a question, and by a spawn under \
                       way; a helper between turns takes none, and text sent to one waits for a place rather than being \
                       refused";

/// What a caller refused a place can do: of the helpers at work on its line,
/// those under it are the only ones it can free, by waiting for a turn to end
/// or stopping it. One below the top of its line hears that the rest are its
/// top chat's to free, which is told (`refused_a_place`).
fn free_first(caller: &str, lines: &crate::background::Lines, at_work: &[String]) -> String {
    let own: Vec<&str> = at_work.iter().filter(|id| lines.below(caller, id)).map(String::as_str).collect();
    let own = if own.is_empty() { "none of them is under you".to_string() } else { format!("yours at work: {}", own.join(", ")) };
    let free = "wait for one of yours to end its turn (luna_session_wait), or stop one whose work you no longer need \
                (luna_session_stop), then try again";
    let top = lines.top(caller);
    if top == caller {
        return format!("{free} ({own})");
    }
    let chat = top_chat(&reg().lock().unwrap_or_else(|e| e.into_inner()), caller);
    if chat.as_deref() == Some(top.as_str()) {
        return format!("{free} ({own}). The rest are not yours to free; {top}, at the top of your line, is told");
    }
    format!("{free} ({own}). The rest are not yours to free")
}

/// A session below the top of its line refused a place: its top chat, the only
/// one that can free every place, hears of it once with its next notice, or
/// alone if no active debt can bring a notice. Refusals until then join the
/// one line; one after it was told starts another.
pub(in crate::agents) fn refused_a_place(r: &mut Registry, caller: &str) {
    let Some(top) = top_chat(r, caller).filter(|top| top != caller) else { return };
    let p = r.places_refused.entry(top).or_insert_with(|| PlacesRefused { since: Instant::now(), who: Vec::new() });
    if !p.who.iter().any(|w| w == caller) {
        p.who.push(caller.to_string());
    }
}

/// Sessions below a top chat refused a place since it was last told.
#[derive(Clone, Debug)]
pub(in crate::agents) struct PlacesRefused {
    pub(in crate::agents) who: Vec<String>,
    pub(in crate::agents) since: Instant,
}

impl PlacesRefused {
    /// The line its top chat's notice carries.
    pub(in crate::agents) fn line(&self) -> String {
        format!(
            "No place was left on your line for a helper of {} (luna_session_spawn refused: every place is taken by a \
             helper at work or a spawn under way). Only you can free any of them: wait for a turn under you to end, or \
             stop one whose work is no longer needed (luna_session_stop).",
            self.who.join(", ")
        )
    }
}

/// Where a caller's line stands against its cap (background/places.rs): the
/// places in use under its top chat — its helpers at work, every generation,
/// and its spawns under way, each session once; not the helpers between turns —
/// of how many there are, how many of those are under the caller itself, the
/// only ones it can free, and how many turns wait for a place.
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Places {
    pub in_use: usize,
    pub of: usize,
    pub under_you: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub waiting: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn places_in(lines: &crate::background::Lines, caller: &str, most: usize) -> Places {
    let taken = lines.taken(&lines.top(caller));
    Places {
        in_use: taken.in_use(),
        of: most,
        under_you: taken.at_work.iter().filter(|id| lines.below(caller, id)).count() + lines.promised_under(caller),
        waiting: taken.waiting,
    }
}

/// `places_in` for `caller` now.
pub(in crate::agents) fn places(caller: &str) -> Places {
    let most = max_descendants();
    places_in(&crate::background::lines(), caller, most)
}

impl Drop for SpawnUnderWay {
    fn drop(&mut self) {
        reg().lock().unwrap_or_else(|e| e.into_inner()).spawns.remove(&self.0);
        // Its helper's first turn has its place by now, or there is none to keep.
        crate::background::unpromise(self.0);
        crate::background::save();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spawned {
    pub id: String,
    /// Other live sessions in reach working in the same directory, the caller aside.
    pub same_folder: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode_from: Option<&'static str>,
    /// With `account` as a list: the one taken, and why not the ones before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_choice: Option<AccountChoice>,
    #[serde(flatten)]
    pub(super) skipped: crate::codex::project_hooks::Skipped,
}

/// Why a spawn stopped where it did.
pub(super) enum Stopped {
    Refused(String),
    /// It is the operator's to let through (agents/authority.rs).
    Operator(Box<Asked>),
}

impl From<String> for Stopped {
    fn from(why: String) -> Stopped {
        Stopped::Refused(why)
    }
}

impl From<&str> for Stopped {
    fn from(why: &str) -> Stopped {
        Stopped::Refused(why.into())
    }
}

/// A spawn as the operator is asked about it: their yes is to this, whole, and
/// to nothing the spawn has become since.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Asked {
    need: Need,
    provider: Provider,
    account: String,
    account_path: String,
    /// Where it runs.
    folder: String,
}

/// Starts a helper in the background on what was asked; returns once its first
/// turn is under way.
#[cfg(any(test, luna_test))]
pub fn spawn(caller: &str, params: SpawnParams) -> Result<Spawned, String> {
    spawn_asking(caller, params, &|| false)
}

/// `luna_session_spawn`: one that needs the operator's yes waits for it
/// here. `canceled`: whether its call has been given up on.
pub fn spawn_asking(caller: &str, params: SpawnParams, canceled: &dyn Fn() -> bool) -> Result<Spawned, String> {
    let work = |granted: Option<&Asked>| {
        // Not across the wait: a power-off waits for what is let in here.
        crate::power::admitted(|| Ok(spawn_with(caller, params.clone(), None, granted))).unwrap_or_else(|why| Err(why.into()))
    };
    through_operator(caller, &params, canceled, work)
}

/// What the operator lets a helper have by letting it start, beside its mode:
/// how far it reaches, and what it is told to do.
fn covers(params: &SpawnParams) -> Vec<Detail> {
    let yes = |on: Option<bool>, what: &str| if on == Some(true) { what.to_string() } else { "no".to_string() };
    let mut out = vec![
        Detail::new("tools", yes(params.tools, "yes: it may start and answer helpers of its own through Luna")),
        Detail::new("connectors", yes(params.connectors, "yes: its account's own MCP servers and connectors")),
        Detail::new("agent", params.agent.clone().filter(|a| !a.trim().is_empty()).unwrap_or_else(|| "none named".into())),
    ];
    if params.read_only == Some(true) {
        out.push(Detail::new("readOnly", "yes: without the edit tools"));
    }
    if params.resume_on_restart == Some(true) {
        out.push(Detail::new("resumeOnRestart", "yes: it goes on by itself after Luna restarts"));
    }
    if let Some(constraints) = params.constraints.as_deref().filter(|c| !c.trim().is_empty()) {
        out.push(Detail::new("constraints", constraints));
    }
    out.push(Detail::new("prompt", params.prompt.clone()));
    out
}

/// Runs `work`, and where it stops for the operator, again with their yes. The
/// second run settles everything afresh, so a folder, an account or a config
/// that changed meanwhile is seen, and one the yes was not for is refused.
pub(super) fn through_operator(
    caller: &str,
    params: &SpawnParams,
    canceled: &dyn Fn() -> bool,
    work: impl Fn(Option<&Asked>) -> Result<Spawned, Stopped>,
) -> Result<Spawned, String> {
    let asked = match work(None) {
        Ok(made) => return Ok(made),
        Err(Stopped::Refused(why)) => return Err(why),
        Err(Stopped::Operator(asked)) => asked,
    };
    let Asked { need, provider, account, folder, .. } = &*asked;
    let question = Question {
        kind: "spawn",
        session: Named::of(caller),
        session_mode: format!("{} ({})", need.parent.words, need.parent.from),
        helper: None,
        provider: provider.as_str(),
        asks: need.child.words.clone(),
        details: covers(params),
        reach: operator::Reach::Helper,
        from: need.child.from.clone(),
        account: Some(account.clone()),
        folder: Some(folder.clone()),
        changes: Vec::new(),
    };
    let still = || !canceled() && stands(&reg().lock().unwrap_or_else(|e| e.into_inner()), caller);
    match operator::ask(question, &still) {
        Verdict::Allowed => {}
        verdict => return Err(authority::refusal(need, *provider, &verdict.why())),
    }
    match work(Some(&asked)) {
        Ok(made) => Ok(made),
        Err(Stopped::Refused(why)) => Err(why),
        Err(Stopped::Operator(now)) => {
            Err(authority::refusal(&now.need, now.provider, "what they allowed is no longer what this spawn comes to"))
        }
    }
}

/// `spawn`, up to the operator's yes where it needs one that `granted` is not.
/// `replaces`: the record of the spawn this asks for again.
pub(super) fn spawn_with(
    caller: &str,
    mut params: SpawnParams,
    replaces: Option<u64>,
    granted: Option<&Asked>,
) -> Result<Spawned, Stopped> {
    if params.prompt.trim().is_empty() {
        return Err("prompt is required".into());
    }
    // Before an account is chosen or the operator asked: which accounts are
    // closed to agents is not known.
    crate::starts::settings_known()?;
    // Kept on disk with the spawn, and read back as it was asked: never as keys.
    plain_text(&params.prompt)?;
    // A blank folder is none named, as `luna_account_get` has it.
    params.folder = params.folder.take().filter(|f| !f.trim().is_empty());
    // Off the registry lock: this reads the CLI's registry from disk. A
    // helper works where its caller does, in the worktree its CLI made for it
    // as well.
    let worktree = if params.folder.is_none() { caller_worktree(caller) } else { None };
    let most = max_descendants();
    // Early, before folders and logins are read, and off the registry's lock,
    // as the helpers' is taken for it; `begin` counts again.
    let room = room_now(caller, most);
    let me = {
        let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
        let me = r.known.get(caller).cloned().ok_or("caller is not a registered session")?;
        // Its depth and constraints, read below, change as a helper is handed
        // over to the person: read only while the call's token stands for it.
        if !stands(&r, caller) {
            return Err(TOKEN_GONE.into());
        }
        if let Err(e) = room {
            refused_a_place(&mut r, caller);
            return Err(e.into());
        }
        if params.tools.unwrap_or(false) && depth_of(&r, caller) >= MAX_TOOL_DEPTH {
            return Err("a session this deep cannot spawn sessions with tools of their own".into());
        }
        me
    };
    // What the caller carries, then what this spawn adds: nothing a caller
    // asks takes one off (`Constraint`).
    let constraints = constraints_for(caller, constraints_of(&me.settings), params.constraints.as_deref())?;
    // Off the registry lock: what follows reads folders and login files,
    // and every Claude Code session's hook waits on this lock with its next
    // step behind it (activity/sample.rs `sample` has the same care).
    if params.folder.is_none() {
        params.folder = Some(worktree.unwrap_or_else(|| me.folder.clone()));
    }
    // Luna's own folder is refused before anything in it, its `.git` among
    // them, is read. A blank one (a caller registered with none) holds all.
    if let Some(dir) = params.folder.as_deref().filter(|d| !d.trim().is_empty()) {
        refuse_luna(dir)?;
    }
    // A folder inside a CLI-made worktree files the helper under the
    // worktree's project, like the chat it came from; it runs in that
    // worktree. Classification checks the Git registration on plain local
    // paths (`checkout::project_of`), and the project is refused in Luna's
    // folder in turn.
    let mut in_worktree = None;
    if let Some(project) = params.folder.as_deref().and_then(crate::checkout::project_of) {
        refuse_luna(&project)?;
        in_worktree = params.folder.replace(project);
    }
    let allowed = allowed_account_dirs()?;
    let (one, list) = match params.account.take() {
        Some(AccountAsk::One(name)) => (Some(name), None),
        Some(AccountAsk::List(names)) => (None, Some(names)),
        None => (None, None),
    };
    let provider = match params.provider.as_deref() {
        // An account runs one provider only: one named that the
        // caller's provider has no account of brings its own.
        None => match one.as_deref() {
            Some(name) if !allowed.iter().any(|a| a.provider == me.provider && a.name == name) => {
                allowed.iter().find(|a| a.name == name).map_or(me.provider, |a| a.provider)
            }
            _ => me.provider,
        },
        Some("claude") => Provider::Claude,
        Some("codex") => Provider::Codex,
        Some(other) => return Err(format!("unknown provider {other}; use claude or codex").into()),
    };
    let provider = match &list {
        Some(names) => list_provider(names, &allowed, params.provider.is_some().then_some(provider), me.provider)?,
        None => provider,
    };
    settle_role(&mut params, provider)?;
    params.provider = Some(provider.as_str().to_string());
    let picked = match &list {
        Some(names) => {
            // A copy, and off the lock: choosing reads login files.
            let usage = reg().lock().unwrap_or_else(|e| e.into_inner()).usage.clone();
            Some(pick_from_list(names, provider, &allowed, &usage, |a| signed_in(provider, &a.path), now_ms())?)
        }
        None => None,
    };
    let ours = allowed.iter().filter(|a| a.provider == provider);
    let pick = match (&picked, one.as_deref()) {
        (Some((a, _)), _) => Some(a),
        (None, Some(name)) => ours.clone().find(|a| a.name == name),
        // The caller's own account, else one somebody signed in to, else
        // any: the user said which accounts agents may use, not which
        // of them works.
        (None, None) => {
            let mut usable = ours.clone().filter(|a| crate::account_blocks::check(provider, &a.path).is_ok());
            usable
                .clone()
                .find(|a| provider == me.provider && a.name == me.account)
                .or_else(|| usable.clone().find(|a| signed_in(provider, &a.path)))
                .or_else(|| usable.next())
                .or_else(|| ours.clone().next())
        }
    };
    let Some(account) = pick.cloned() else {
        return Err(match one.as_deref() {
            Some(name) => {
                format!("no {} account named {name:?} is available to agents; luna_account_list shows the ones that are", provider.as_str())
            }
            None => format!("no {} account is available to agents", provider.as_str()),
        }
        .into());
    };
    crate::account_blocks::check(provider, &account.path)?;
    params.account = Some(AccountAsk::One(account.name.clone()));
    let run_in = in_worktree.clone().or_else(|| params.folder.clone()).unwrap_or_default();
    // A folder the helper's CLI could not start in (pty/folder.rs), said to
    // the caller now rather than as a first turn that fails.
    if let Some(why) = crate::pty::folder_refusal(&run_in, false) {
        return Err(why.into());
    }
    let (unrestricted, need) = authority::of_spawn(caller, &params, provider, &account.path, &run_in)?;
    let by_operator = need.is_some();
    if let Some(need) = need {
        let asked = Asked { need, provider, account: account.name.clone(), account_path: account.path.clone(), folder: run_in };
        if granted != Some(&asked) {
            return Err(Stopped::Operator(Box::new(asked)));
        }
    }

    let account_choice = picked.map(|(_, choice)| choice);
    let taken = SpawnUnderWay::begin(caller, &params, &account.path, in_worktree.as_deref(), replaces)?;
    let settled = Settled { in_worktree, request: taken.0, constraints, unrestricted, by_operator };
    let made = spawn_background(caller, params, account.path, settled, crate::background::start_on)?;
    Ok(Spawned { account_choice, ..made })
}

/// The helper a spawn came to, as soon as it is registered and before its CLI is
/// started: what the spawn asked of it that `register` does not carry goes on it
/// now, as a core may go before the spawn gets any further, and from here on
/// `take_up_spawns` finds it. Refused for a spawn given up on (`settle_spawns`),
/// whose caller has been or is being told so: the helper goes unstarted rather
/// than a second one run or what was said prove false.
pub(super) fn spawn_is(request: u64, id: &str) -> Result<(), String> {
    {
        let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = r.spawns.get_mut(&request).filter(|s| !s.settled) else {
            r.known.remove(id);
            crate::agents::registry::revoke(&mut r, id);
            return Err("Luna's core has since given up on this spawn".into());
        };
        s.helper = Some(id.to_string());
        let task = first_words(&s.params.prompt, TASK_CHARS);
        if let Some(task) = task {
            r.tasks.insert(id.to_string(), task);
        }
    }
    crate::background::save();
    Ok(())
}

/// The helpers' settings the window shows: how many places a line has
/// (`max_descendants`), the range it may be set in, and whether chats may
/// read and change Luna's settings.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HelperSettings {
    pub max_helpers: u32,
    pub min: u32,
    pub max: u32,
    pub delegate_auto_compact_tokens: u32,
    pub agent_settings: bool,
}

pub fn helper_settings() -> HelperSettings {
    helper_settings_of(&crate::settings::get())
}

/// As they are in force: a number out of its range in the file is held to it.
pub(crate) fn helper_settings_of(s: &crate::settings::Settings) -> HelperSettings {
    HelperSettings {
        max_helpers: s.max_helpers.clamp(*HELPERS_RANGE.start(), *HELPERS_RANGE.end()),
        min: *HELPERS_RANGE.start(),
        max: *HELPERS_RANGE.end(),
        delegate_auto_compact_tokens: crate::settings::delegate_auto_compact_tokens(s.delegate_auto_compact_tokens).unwrap_or(0),
        agent_settings: s.agent_settings,
    }
}

pub fn set_delegate_auto_compact_tokens(tokens: u32) -> Result<HelperSettings, String> {
    let tokens = crate::settings::delegate_auto_compact_tokens(tokens).unwrap_or(0);
    crate::settings::update(|s| s.delegate_auto_compact_tokens = tokens)?;
    Ok(helper_settings())
}

pub fn set_agent_settings(on: bool) -> Result<HelperSettings, String> {
    crate::settings::update(|s| s.agent_settings = on)?;
    crate::log::info("agents", &format!("chats may read and change Luna's settings: {on}"));
    Ok(helper_settings())
}

/// More places are more processes under one chat, each its CLI and its tokens.
pub fn set_max_helpers(n: u32) -> Result<HelperSettings, String> {
    let n = n.clamp(*HELPERS_RANGE.start(), *HELPERS_RANGE.end());
    crate::settings::update(|s| s.max_helpers = n)?;
    crate::log::info("agents", &format!("places on a line: {n}"));
    max_helpers_changed();
    Ok(helper_settings())
}

/// The saved number is in force, whoever saved last; with more, turns waiting
/// for a place start now.
pub(crate) fn max_helpers_changed() {
    max_descendants();
    crate::background::wake();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::persist::{chats_now, ties_in};
    use crate::agents::registry::{reg, register};
    use crate::agents::teardown::forget;

    #[test]
    fn account_comes_as_a_name_or_a_list_and_goes_out_as_a_name() {
        let p: SpawnParams =
            serde_json::from_value(serde_json::json!({ "prompt": "x", "account": "a", "readOnly": true, "agent": "checker" })).unwrap();
        assert_eq!(p.account_name(), Some("a"));
        assert_eq!(p.read_only, Some(true));
        assert_eq!(p.agent.as_deref(), Some("checker"));
        let p: SpawnParams = serde_json::from_value(serde_json::json!({ "prompt": "x", "account": ["a", "b"] })).unwrap();
        assert!(matches!(p.account, Some(AccountAsk::List(ref l)) if l.len() == 2));
        assert_eq!(p.account_name(), None, "not settled yet");
        let p = SpawnParams { account: Some(AccountAsk::One("a".into())), ..Default::default() };
        let out = serde_json::to_value(&p).unwrap();
        assert_eq!(out["account"], "a", "a record on disk reads a string");
    }

    #[test]
    fn a_spawn_is_on_disk_for_as_long_as_it_is_under_way() {
        let params: SpawnParams =
            serde_json::from_value(serde_json::json!({ "prompt": "go", "resumeOnRestart": true, "autoDelete": true })).unwrap();
        let saved = |request: u64| chats_now().spawns.into_iter().find(|s| s.request == request);
        let under_way = SpawnUnderWay::begin("uw-caller", &params, "C:\\acc\\anthropic\\one", Some("C:\\p\\wt"), None).unwrap();
        let request = under_way.0;
        let s = saved(request).unwrap();
        assert_eq!((s.caller.as_str(), s.params.prompt.as_str(), s.in_worktree.as_deref()), ("uw-caller", "go", Some("C:\\p\\wt")));
        assert!(s.resume_on_restart && s.auto_delete == Some(true));
        // Its helper registers, and its task goes on it.
        register("uw-helper", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("uw-caller"), false, serde_json::json!({}));
        spawn_is(request, "uw-helper").unwrap();
        assert_eq!(saved(request).unwrap().helper.as_deref(), Some("uw-helper"));
        assert_eq!(ties_in(&reg().lock().unwrap(), "uw-helper").unwrap().task.as_deref(), Some("go"));
        drop(under_way);
        assert!(saved(request).is_none(), "seen through, nothing is left to tell");
        // A record a core of an earlier version wrote, a visible spawn's marks and
        // all, still reads.
        let old = serde_json::json!({
            "request": 7, "caller": "c", "params": { "prompt": "go", "visible": true, "worktree": true }, "autoDelete": null,
            "resumeOnRestart": false, "visible": true, "inWorktree": null, "accountPath": "a",
            "worktreesBefore": ["/p/.claude/worktrees/a"], "helper": null
        });
        let back: SpawnTaken = serde_json::from_value(old).expect("an older chat-ties.json still reads");
        assert_eq!(back.params.prompt, "go");
        forget("uw-helper");
    }

    #[test]
    fn a_spawn_result_is_an_id_and_count_for_one_account() {
        let mut spawned =
            Spawned { id: "helper".into(), same_folder: 0, mode_from: None, account_choice: None, skipped: Default::default() };
        assert_eq!(serde_json::json!(spawned), serde_json::json!({ "id": "helper", "sameFolder": 0 }));
        for mode in ["cli", "closed", "luna"] {
            spawned.mode_from = Some(mode);
            assert_eq!(serde_json::json!(spawned), serde_json::json!({ "id": "helper", "sameFolder": 0, "modeFrom": mode }));
        }
    }

    #[test]
    fn a_spawn_result_distinguishes_an_uninspected_hook_path_from_no_skips() {
        let report = crate::codex::project_hooks::for_run("", "relative", None, true);
        let skipped = crate::codex::project_hooks::Skipped { project: report.skipped, library: Vec::new() };
        let spawned = Spawned { id: "helper".into(), same_folder: 0, mode_from: None, account_choice: None, skipped };
        assert!(serde_json::json!(spawned)["skippedProjectHooks"].as_array().unwrap().contains(&serde_json::json!({
            "reason": "hooks not inspected: working directory: a path is not a plain local absolute path"
        })));
    }

    #[test]
    fn the_places_a_person_sets_are_held_to_their_range() {
        assert_eq!(HELPERS_DEFAULT, crate::settings::Settings::default().max_helpers);
        assert!(HELPERS_RANGE.contains(&HELPERS_DEFAULT));
        let read: crate::settings::Settings = serde_json::from_str(r#"{"maxHelpers": 0}"#).unwrap();
        assert_eq!(read.max_helpers.clamp(*HELPERS_RANGE.start(), *HELPERS_RANGE.end()), 1, "never none");
        let read: crate::settings::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(read.max_helpers, 32, "a file that never set it");
        assert_eq!(HELPERS_RANGE, 1..=64);
        // A file written before the settings for helpers' modes went still reads.
        let read: crate::settings::Settings =
            serde_json::from_str(r#"{"helperMode": "account", "helpersAboveCaller": true, "maxHelpers": 3}"#).unwrap();
        assert_eq!(read.max_helpers, 3);
        // One set past the old ceiling of 32 by hand keeps its number; one past 64 is held to it.
        let held = |file: &str| {
            let read: crate::settings::Settings = serde_json::from_str(file).unwrap();
            read.max_helpers.clamp(*HELPERS_RANGE.start(), *HELPERS_RANGE.end())
        };
        assert_eq!(held(r#"{"maxHelpers": 40}"#), 40);
        assert_eq!(held(r#"{"maxHelpers": 64}"#), 64);
        assert_eq!(held(r#"{"maxHelpers": 500}"#), 64);
    }

    /// A spawn that stops for the operator goes on with their yes alone, and
    /// only as what the yes was to.
    #[test]
    fn a_spawn_the_operator_must_let_goes_on_with_their_yes_alone() {
        use crate::agents::authority::Mode;
        use crate::agents::operator::{open_for_test, operator_says, OPERATOR_WAIT, WAIT_FOR_TEST};
        use std::cell::Cell;
        let caller = "ts-held";
        register(caller, Provider::Codex, "C:\\p", "C:\\acc", None, true, serde_json::json!({ "approval": "on-request" }));
        let mode = |words: &str, from: &str| Mode { words: words.into(), from: from.into() };
        let asked = |account: &str| {
            let need = Need {
                child: mode("permissionMode bypassPermissions", "/acc/settings.json"),
                parent: mode("approval_policy on-request, sandbox_mode workspace-write", "named when the chat was started"),
            };
            let (account, account_path) = (account.to_string(), "/acc".to_string());
            Asked { need, provider: Provider::Claude, account, account_path, folder: "/p".into() }
        };
        let params = SpawnParams {
            prompt: "fix the build".into(),
            connectors: Some(true),
            tools: Some(true),
            agent: Some("checker".into()),
            ..Default::default()
        };
        let runs = Cell::new(0);
        // The spawn comes to `accounts` in turn, and starts where the yes fits.
        let go = |accounts: [&str; 2], canceled: bool| {
            runs.set(0);
            let work = |granted: Option<&Asked>| {
                let now = asked(accounts[runs.get()]);
                runs.set(runs.get() + 1);
                if granted == Some(&now) {
                    return Err(Stopped::Refused("started".into()));
                }
                Err(Stopped::Operator(Box::new(now)))
            };
            through_operator(caller, &params, &|| canceled, work).err().unwrap()
        };

        let said = operator_says(caller, true);
        assert_eq!(go(["one", "one"], false), "started");
        let shown = said.join().unwrap();
        assert_eq!((&shown["kind"], &shown["session"]["id"]), (&serde_json::json!("spawn"), &serde_json::json!(caller)));
        for (key, value) in [
            ("asks", "permissionMode bypassPermissions"),
            ("from", "/acc/settings.json"),
            ("account", "one"),
            ("folder", "/p"),
            ("provider", "claude"),
        ] {
            assert_eq!(shown[key], value, "{shown}");
        }
        let covered = |name: &str| {
            let all = shown["details"].as_array().unwrap();
            all.iter().find(|d| d["name"] == name).unwrap_or_else(|| panic!("no {name}: {shown}"))["value"].as_str().unwrap().to_string()
        };
        assert_eq!((covered("prompt").as_str(), covered("agent").as_str()), ("fix the build", "checker"));
        assert!(covered("connectors").starts_with("yes") && covered("tools").starts_with("yes"), "{shown}");

        let said = operator_says(caller, false);
        let why = go(["one", "one"], false);
        said.join().unwrap();
        assert_eq!(runs.get(), 1, "a no starts nothing");
        for part in [
            "the operator denied it",
            "permissionMode bypassPermissions (/acc/settings.json)",
            "approval_policy on-request, sandbox_mode workspace-write (named when the chat was started)",
            "Name a mode in the spawn, permissionMode auto",
        ] {
            assert!(why.contains(part), "{why}");
        }

        WAIT_FOR_TEST.set(std::time::Duration::from_millis(30));
        assert!(go(["one", "one"], false).contains("did not answer within"));
        WAIT_FOR_TEST.set(OPERATOR_WAIT);
        assert_eq!(runs.get(), 1, "no answer starts nothing");

        // What it comes to has changed by the time they answer.
        let said = operator_says(caller, true);
        assert!(go(["one", "two"], false).contains("no longer what this spawn comes to"));
        said.join().unwrap();

        assert!(go(["one", "one"], true).contains("withdrawn"), "its call was given up on");
        assert!(open_for_test(caller).is_empty());
        forget(caller);
    }

    /// With the settings never read, which accounts are closed to agents is not
    /// known: a lead and a helper are refused on any, none is listed, and
    /// text for a helper is not taken. Once they read, the closed one stays so.
    #[test]
    fn unread_settings_refuse_a_spawn_and_list_no_account() {
        use crate::agents::list::account_list;
        use crate::settings::{OwnSettings, UNREAD};
        let own = OwnSettings::new("spawns", Some(OwnSettings::CUT));
        let (caller, helper) = ("unread-top", "unread-helper");
        register(caller, Provider::Claude, "C:\\p", "C:\\acc", None, true, serde_json::json!({}));
        register(helper, Provider::Claude, "C:\\p", "C:\\acc", Some(caller), false, serde_json::json!({}));
        crate::background::idle_for_test(helper, Provider::Claude, 1, false);
        let named = |why: &str| assert!(why.starts_with(UNREAD) && why.contains("settings.json"), "{why}");
        for provider in [Provider::Claude, Provider::Codex] {
            for tools in [true, false] {
                for account in [None, Some("closed")] {
                    let params: SpawnParams = serde_json::from_value(serde_json::json!({
                        "prompt": "go", "provider": provider.as_str(), "tools": tools, "account": account,
                    }))
                    .unwrap();
                    named(&spawn(caller, params).err().unwrap());
                }
            }
        }
        named(&allowed_account_dirs().err().unwrap());
        named(&account_list(None).err().unwrap());
        named(&crate::agents::send(caller, helper, "go on", false, None, true).err().unwrap());

        for name in ["open", "closed"] {
            std::fs::create_dir_all(own.dir.join("accounts/anthropic").join(name)).unwrap();
        }
        own.write(&serde_json::json!({ "accountsRoot": own.dir.join("accounts"), "agentBlockedAccounts": ["claude/closed"] }).to_string());
        let listed: Vec<_> = account_list(None).unwrap().into_iter().map(|a| a.name).collect();
        assert_eq!(listed, ["open"]);
        crate::background::gone_for_test(helper);
        forget(helper);
        forget(caller);
    }

    /// A spawn takes a place on its caller's line as it is taken on, counted
    /// in the hold helper turns are claimed under with the helpers at work and
    /// the turns waiting there, and is refused past them, told what takes the
    /// places and how to free one. Helpers between turns take none, and each
    /// session counts once.
    #[test]
    fn a_spawn_is_refused_past_the_places_its_line_has_at_work() {
        let one = |id: &str, parent: &str, at_work: bool| {
            register(id, Provider::Claude, "C:\\p", "C:\\acc", Some(parent), false, serde_json::json!({}));
            crate::background::idle_for_test(id, Provider::Claude, 1, false);
            crate::background::set_parent_for_test(id, Some(parent.to_string()));
            if at_work {
                crate::background::in_turn_for_test(id);
            }
        };
        register("sp-top", Provider::Claude, "C:\\p", "C:\\acc", None, true, serde_json::json!({}));
        let most = max_descendants();
        one("sp-lead", "sp-top", true);
        let busy: Vec<String> = (0..most - 3).map(|i| format!("sp-busy-{i:02}")).collect();
        for id in &busy {
            one(id, "sp-lead", true);
        }
        // As many again between turns: none of them takes a place.
        let idle: Vec<String> = (0..most).map(|i| format!("sp-idle-{i:02}")).collect();
        for id in &idle {
            one(id, "sp-top", false);
        }
        assert_eq!(places("sp-top"), Places { in_use: most - 2, of: most, under_you: most - 2, waiting: 0 });
        assert_eq!(places("sp-lead").under_you, most - 3, "its own");

        let params: SpawnParams = serde_json::from_value(serde_json::json!({ "prompt": "go" })).unwrap();
        let begin = |caller: &str| SpawnUnderWay::begin(caller, &params, "C:\\acc", None, None);
        let first = begin("sp-lead").unwrap();
        let second = begin("sp-top").unwrap();
        assert_eq!(places("sp-top").in_use, most, "a spawn under way, counted once");
        assert_eq!(places("sp-lead").under_you, most - 2, "its own spawn too");
        let e = begin("sp-top").err().unwrap();
        assert!(e.contains(&format!("all {most} places under you are taken")) && e.contains("sp-busy-00"), "{e}");
        assert!(e.contains("2 spawn(s) under way") && e.contains("between turns takes none") && e.contains("luna_session_wait"), "{e}");
        // Below the top it hears its own, and that its top chat is told.
        let e = begin("sp-lead").err().unwrap();
        assert!(e.contains("yours at work: sp-busy-00") && e.contains("sp-top, at the top of your line, is told"), "{e}");
        assert_eq!(reg().lock().unwrap().places_refused["sp-top"].who, ["sp-lead"]);

        // Text for an idle helper is taken, and waits for a place.
        assert_eq!(crate::background::send("sp-idle-00", "go on", Some("sp-top")), Ok(crate::background::Placed::Waits));
        // A spawn gone frees its place; the turn waiting is ahead of a new one.
        drop(first);
        assert_eq!(places("sp-top"), Places { in_use: most - 1, of: most, under_you: most - 1, waiting: 1 });
        let e = begin("sp-top").err().unwrap();
        assert!(e.contains("1 turn(s) waiting for a place"), "{e}");

        drop(second);
        reg().lock().unwrap().places_refused.remove("sp-top");
        for id in busy.iter().chain(&idle).map(String::as_str).chain(["sp-lead", "sp-top"]) {
            crate::background::gone_for_test(id);
            forget(id);
        }
    }

    #[test]
    fn a_session_starting_for_a_spawn_given_up_on_is_refused_so_what_was_said_stays_true() {
        let params: SpawnParams = serde_json::from_value(serde_json::json!({ "prompt": "go" })).unwrap();
        let under_way = SpawnUnderWay::begin("gu-caller", &params, "C:\\acc\\anthropic\\one", None, None).unwrap();
        reg().lock().unwrap().spawns.get_mut(&under_way.0).unwrap().settled = true;
        register("gu-late", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("gu-caller"), false, serde_json::json!({}));
        assert!(spawn_is(under_way.0, "gu-late").is_err(), "it does not start");
        assert!(!reg().lock().unwrap().known.contains_key("gu-late"), "and leaves nothing behind");
        assert!(!reg().lock().unwrap().tasks.contains_key("gu-late"));
        // A request nothing stands for any more is refused the same.
        register("gu-none", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("gu-caller"), false, serde_json::json!({}));
        assert!(spawn_is(1, "gu-none").is_err());
    }

    #[test]
    fn constraints_add_to_the_callers_and_none_is_ever_taken_off() {
        let one = |from: &str, text: &str| Constraint { from: from.into(), text: text.into() };
        // A chat of the person's carries none: the first spawn's are the chain.
        let lead = constraints_for("chat", Vec::new(), Some("  Touch nothing in src/.\n")).unwrap();
        assert_eq!(lead, [one("chat", "Touch nothing in src/.")]);
        // Its helper inherits them whole, its own after them.
        let helper = constraints_for("lead", lead.clone(), Some("No network.")).unwrap();
        assert_eq!(helper, [one("chat", "Touch nothing in src/."), one("lead", "No network.")]);
        // A spawn that adds nothing passes them on as they are; none it asks for removes any.
        assert_eq!(constraints_for("lead", lead.clone(), None).unwrap(), lead);
        assert_eq!(constraints_for("lead", lead.clone(), Some("  ")).unwrap(), lead);
        // Kept as the registry keeps them, and read back from there by a spawn of its own.
        let settings = serde_json::json!({ "model": "x", "constraints": helper });
        assert_eq!(constraints_of(&settings), helper);
        assert!(constraints_of(&serde_json::json!({})).is_empty(), "a session without any");
        assert!(constraints_of(&serde_json::json!({ "constraints": "loose text" })).is_empty(), "none it cannot read");
    }

    #[test]
    fn constraints_are_plain_text_within_their_caps() {
        assert!(constraints_for("c", Vec::new(), Some("ok\x1b[201~")).unwrap_err().contains("control character"));
        assert!(constraints_for("c", Vec::new(), Some("line one\nline two\ttabbed")).is_ok(), "lines and tabs are text");
        let big = "a".repeat(CONSTRAINT_MAX + 1);
        assert!(constraints_for("c", Vec::new(), Some(&big)).unwrap_err().contains("one spawn may add"));
        let full: Vec<Constraint> = (0..4).map(|i| Constraint { from: format!("s{i}"), text: "a".repeat(CONSTRAINT_MAX) }).collect();
        assert!(constraints_for("c", full.clone(), None).is_ok(), "16 KB in all is the most");
        assert!(constraints_for("c", full, Some("one more")).unwrap_err().contains("a chain may hold"));
    }

    #[test]
    fn a_callers_constraints_reach_its_helper_and_the_person_taking_it_over_drops_them() {
        let chain = vec![Constraint { from: "ct-top".into(), text: "No network.".into() }];
        register("ct-lead", Provider::Claude, "C:\\p", "C:\\acc", Some("ct-top"), true, serde_json::json!({ "constraints": chain }));
        let carried = constraints_of(&crate::agents::registry::settings_of("ct-lead"));
        assert_eq!(carried, chain, "what a spawn of its own starts from");
        // Registered again at its next start, as every turn's does: kept.
        register("ct-lead", Provider::Claude, "C:\\p", "C:\\acc", Some("ct-top"), true, serde_json::json!({}));
        assert_eq!(constraints_of(&crate::agents::registry::settings_of("ct-lead")), chain);
        // The person opens it as their own chat: a chat of the person's carries none.
        crate::agents::take_over("ct-lead", || None).unwrap();
        assert!(constraints_of(&crate::agents::registry::settings_of("ct-lead")).is_empty());
        forget("ct-lead");
    }

    #[test]
    fn a_spawn_record_of_before_constraints_still_reads() {
        let p: SpawnParams = serde_json::from_value(serde_json::json!({ "prompt": "go" })).unwrap();
        assert_eq!(p.constraints, None);
        let p: SpawnParams = serde_json::from_value(serde_json::json!({ "prompt": "go", "constraints": "No network." })).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap()["constraints"], "No network.", "kept with a spawn under way");
        let spec: crate::background::Spec = serde_json::from_value(serde_json::json!({
            "provider": "claude", "accountPath": "a", "folder": "f", "worktree": false, "model": null, "effort": "low",
            "mode": "default", "autoReview": false, "tools": true, "hooksUnasked": false
        }))
        .expect("a helpers.json of before still reads");
        assert!(spec.constraints.is_empty() && spec.tools, "with none, a lead all the same");
    }

    #[test]
    fn a_spawns_prompt_is_plain_text_before_anything_else() {
        let p = SpawnParams { prompt: "go\x1b[201~\ry".into(), ..Default::default() };
        assert!(spawn("nobody", p).err().unwrap().contains("control character"));
    }
}
