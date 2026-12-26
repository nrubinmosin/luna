//! What a helper is made of: what it was spawned with (`Spec`), what is seen of it
//! (`Observed`, `Context`, `Signs`), a turn's run (`Run`), and the text
//! queued for it (`Queued`, `Held`).

use super::*;

/// What a helper is started with, every turn the same.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spec {
    pub provider: Provider,
    pub account_path: String,
    /// The project folder, or the worktree it was handed to run in.
    pub folder: String,
    pub model: Option<String>,
    pub effort: String,
    /// Claude: the permission mode. Codex: the sandbox.
    pub mode: String,
    /// Leave Claude's mode or Codex's sandbox to the CLI's own settings.
    /// For Claude, `mode` records the configured value for display.
    #[serde(default)]
    pub own_mode: bool,
    /// Codex: the approval policy its parent named (`never`, `on-request`),
    /// or the closed `on-request` where its config would not read; None: none
    /// passed, its config decides. Missing in a `helpers.json` from before
    /// `codex app-server`: `never`, which `codex exec` always ran with.
    #[serde(default = "approval_before")]
    pub approval: Option<String>,
    /// Codex: who answers what it asks, `user` or `auto_review`: as its parent
    /// named, or `user` with Luna's default for a helper; None: its config's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(flatten)]
    pub(crate) old_reviewer: OldReviewer,
    /// Whether it may run unrestricted (agents/authority.rs): settled at its
    /// spawn, asked again as each turn starts (`hold_to_parent`). A turn its
    /// CLI says runs so without it is ended. None in a `helpers.json` from
    /// before the rule: left as it was spawned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unrestricted: Option<bool>,
    /// The parent under which the operator let it run unrestricted: their yes
    /// goes no further than that one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_under: Option<String>,
    /// What it was let run unrestricted as, put by while its turns run held
    /// because Luna cannot tell yet whether it still may
    /// (`authority::hold_to_parent`). Saved: the core that can tell may be
    /// the next one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) kept: Option<Box<KeptMode>>,
    pub tools: bool,
    /// Claude: without the edit tools. Codex's sandbox says it there.
    #[serde(default)]
    pub read_only: bool,
    /// Claude: the agent it runs as (`--agent`).
    #[serde(default)]
    pub agent: Option<String>,
    /// The session it answers to, for what it is told of itself: who started it
    /// until that one is deleted or the person moves it (`set_parent`). Here
    /// and not looked up: `command_for` runs under this module's lock.
    #[serde(default)]
    pub parent: Option<String>,
    /// Keeps the MCP servers and connectors of its account, as spawned with
    /// `connectors`; else it has Luna's server alone.
    #[serde(default)]
    pub connectors: bool,
    /// What it and every session under it keep to, its caller's first
    /// (agents/spawn `Constraint`): set at the spawn and never changed, and
    /// given as the last of its role layers at every turn (`command_for`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<crate::agents::Constraint>,
    /// The declaration grants computed before the Codex helper's first turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) project_hook_grants: Option<crate::codex::project_hooks::GrantSet>,
    /// The bearer token of its MCP config, with Luna's tools (`tools`) alone:
    /// a Claude Code helper asks on its own stdout. Never saved: a core
    /// started later issues its own.
    #[serde(skip)]
    pub token: Option<String>,
}

impl Spec {
    pub(crate) fn check_environment_sandbox(&self, cwd: &str, resume: Option<&str>, history_pending: bool) -> Result<(), String> {
        if self.provider != Provider::Codex {
            return Ok(());
        }
        let sandbox = if self.own_mode && !crate::codex::launch::takes_profile(&self.mode, cfg!(windows)) {
            crate::codex::defaults::OWN
        } else {
            &self.mode
        };
        use crate::codex::environment::{needs_preflight, own_sandbox, require};
        require(sandbox, needs_preflight(), || {
            let key = crate::codex::trust::override_key(&self.folder);
            own_sandbox(&self.account_path, cwd, Some(&key), resume, history_pending)
        })
    }
}

/// How a `helpers.json` from before `Spec::reviewer` says it, carried over as
/// it is read (`Spec::carry_reviewer`). `autoReview` is written on, always
/// false: a core from then reads no helper without it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct OldReviewer {
    /// Codex's `--approve-for-me`: the reviewer `auto_review` with the approval
    /// `on-request`, in `workspace-write`.
    auto_review: bool,
    /// The reviewer `user`.
    #[serde(skip_serializing)]
    asks_person: bool,
}

impl OldReviewer {
    fn carry(&mut self, mode: &mut String, own_mode: &mut bool, approval: &mut Option<String>, reviewer: &mut Option<String>) {
        let old = std::mem::take(self);
        if old.auto_review {
            (*mode, *own_mode) = ("workspace-write".into(), false);
            (*approval, *reviewer) = (Some("on-request".into()), Some("auto_review".into()));
        } else if old.asks_person {
            reviewer.get_or_insert_with(|| crate::codex::defaults::HELPER_REVIEWER.into());
        }
    }
}

impl Spec {
    /// A helper of a core from before `reviewer`, with what it ran with in the
    /// fields of now.
    pub(super) fn carry_reviewer(&mut self) {
        self.old_reviewer.carry(&mut self.mode, &mut self.own_mode, &mut self.approval, &mut self.reviewer);
        if let Some(kept) = &mut self.kept {
            kept.old_reviewer.carry(&mut kept.mode, &mut kept.own_mode, &mut kept.approval, &mut kept.reviewer);
            crate::codex::defaults::carry_mode_settings(&mut kept.settings);
        }
    }
}

/// A helper's mode as it was spawned with (`Spec::kept`).
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeptMode {
    pub(super) mode: String,
    pub(super) own_mode: bool,
    pub(super) approval: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) reviewer: Option<String>,
    #[serde(flatten)]
    pub(super) old_reviewer: OldReviewer,
    pub(super) operator_under: Option<String>,
    /// The registry's words for it (`Known::settings`).
    pub(super) settings: Value,
}

fn approval_before() -> Option<String> {
    Some("never".into())
}

/// How full a session's context is as of its latest usage reading.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    /// `tokens` of `window`, rounded and capped at 100.
    pub pct: u64,
    pub tokens: u64,
    pub window: u64,
    /// The denominator, either the auto-compaction point or the model window.
    pub basis: &'static str,
}

impl Context {
    /// The transcript or rollout's context, once it has recorded an answer.
    pub(crate) fn read(
        path: &std::path::Path,
        id: &str,
        provider: Provider,
        launch: Option<&crate::to_compact::Launch>,
    ) -> Option<(Self, Option<u64>)> {
        let (tokens, window, model, fresh_tokens) = match provider {
            Provider::Claude => {
                let c = crate::claude::session::last_context(path)?;
                (c.tokens, c.window, c.model, c.fresh_tokens)
            }
            Provider::Codex => {
                let tail = crate::codex::session::read_tail(path);
                let tokens = tail.context_tokens?;
                (tokens, tail.context_window?, tail.context_model, Some(tokens))
            }
        };
        Self::measure(id, launch, tokens, window, model.as_deref(), fresh_tokens)
    }

    /// The same reading supplies both the context share and the estimated
    /// tokens left. After a Claude compaction, its boundary can give newer usage.
    pub(crate) fn measure(
        id: &str,
        launch: Option<&crate::to_compact::Launch>,
        tokens: f64,
        window: f64,
        model: Option<&str>,
        fresh_tokens: Option<f64>,
    ) -> Option<(Self, Option<u64>)> {
        if !(tokens >= 0.0 && window > 0.0) {
            return None;
        }
        let limit = launch.zip(model).and_then(|(launch, model)| crate::to_compact::threshold(id, launch, model, window as u64));
        let tokens = fresh_tokens.unwrap_or(tokens) as u64;
        let (window, basis, left) = match limit {
            Some(limit) => (limit, "autoCompact", fresh_tokens.map(|_| limit.saturating_sub(tokens))),
            None => (window as u64, "model", None),
        };
        let context = Self { pct: (Self::share(tokens, window) * 100.0).round() as u64, tokens, window, basis };
        Some((context, left))
    }

    pub(crate) fn fraction(&self) -> f64 {
        Self::share(self.tokens, self.window)
    }

    fn share(tokens: u64, window: u64) -> f64 {
        (tokens as f64 / window.max(1) as f64).min(1.0)
    }
}

/// What a session's own events and files show beyond its state, as `luna_session_get`
/// gives it when diagnostics are requested.
#[derive(Serialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Signs {
    /// When the turn on now began; null between turns.
    pub turn_started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<String>,
    /// The full model id the CLI used, whatever alias it was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<Context>,
    /// The last delegate turn's estimated tokens to auto-compaction.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_to_compact: Option<u64>,
    /// Between turns, what it runs beside them, by name ("tail.exe (pid
    /// 22104)") or count ("2 shells"): each keeps it active for as long as it
    /// is there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_running: Vec<String>,
}

/// An instant as the rest of `luna_session_get` writes one.
pub fn iso(ms: u64) -> Option<String> {
    let t = jiff::Timestamp::from_second((ms / 1000) as i64).ok()?;
    Some(t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// What a helper's turns have shown of it. All but the last event's moment
/// is saved with it: the model it ran on must outlive a core, and a moment
/// rewritten with every event would rewrite the file every SAVE_EVERY of every
/// turn.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Observed {
    pub(super) model: Option<String>,
    /// The typed approval policy Codex reported for this helper's thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) codex_approval: Option<Value>,
    /// Whether its CLI last said that it runs unrestricted (events.rs
    /// `runs_in`); None before it said anything Luna could read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) ran_unrestricted: Option<bool>,
    /// When its last turn ended: the last it did, for a core started since.
    pub(super) turn_ended_ms: u64,
    /// When it last printed anything.
    #[serde(skip)]
    pub(super) event_ms: u64,
    /// Codex has said this turn runs on another model than it asked for.
    #[serde(skip)]
    pub(super) rerouted: Option<Reroute>,
    /// Luna stopped turn N of it, and why (control.rs `stop_of`): kept past the
    /// next turn's start, which clears `Entry::error`. Not saved: a core
    /// started later tells a cut turn its own way (`cut_short`).
    #[serde(skip)]
    pub(super) stopped: Option<(u32, String)>,
    /// The turn failed before opening the batch's prompt. The batch's
    /// undelivered IDs carry its outcome across a core restart.
    #[serde(skip)]
    pub(super) unopened: Option<u32>,
    /// Which turn this is, for what is read of the last one once it is over.
    #[serde(skip)]
    pub(super) generation: u64,
    /// The model has written or run something this turn: a CLI that goes before
    /// that has started nothing of the model's (`turn_over`).
    #[serde(skip)]
    pub(super) acted: bool,
    /// A turn's model has answered, this one's or one before: until then the
    /// model it was asked for is no model it ran on, whatever its error says
    /// (a next turn's start clears that, a restore drops it).
    pub(super) answered: bool,
    /// The background work its turns' ends cut off that some caller owed an
    /// answer then has yet to hear of, a turn's each (`record_loss`): said
    /// to each such caller in its notices and replies, once, then let go
    /// (`losses_told`). Saved: a core that goes before they are in must not
    /// lose them. A later loss is one of its own, with its own cause, so a
    /// caller told of an earlier one hears only of the new one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) losses: Vec<Loss>,
    /// What 0.19 saved of a stop, read once and turned into a loss
    /// (`take_legacy_stop`); never written, so a 0.19 that reads this file
    /// back finds no stop rather than a cause it does not know.
    #[serde(skip_serializing)]
    pub(super) background_stopped: bool,
    #[serde(skip_serializing)]
    pub(super) stopped_turn: u32,
    #[serde(skip_serializing)]
    pub(super) stop_owed: Vec<String>,
    #[serde(skip_serializing)]
    pub(super) stop_told: Vec<String>,
    #[serde(skip_serializing)]
    pub(super) stop_cause: StopCause,
}

/// What a turn's end cut off of its background work, and who is to hear of it.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Loss {
    /// The turn count it came at the end of: which loss it is.
    pub turn: u32,
    pub cause: StopCause,
    /// How the turn's process went, where that and not its CLI's own end
    /// cut the work off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<LostBy>,
    /// The subagents it took, one entry each: a Claude Code subagent's
    /// description (events.rs `unfinished_subagents`), a Codex one's name, ""
    /// for one with none (codex::session `subagents_cut_at_turn_end`). Empty
    /// where only the CLI's own word says it.
    pub names: Vec<String>,
    /// The callers owed an answer when it came (`stop_owed_to`), taken then,
    /// as the turn each is owed moves on with a message queued behind that
    /// turn, a retry or a resume.
    pub owed: Vec<String>,
    /// Those of them it has been said to.
    pub told: Vec<String>,
}

/// What stopped a helper's background work before it was done. A value a
/// later Luna adds reads as `Ceiling`, which is last for that.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StopCause {
    /// A Codex turn's server went with the subagents its turn spawned
    /// unfinished: at the turn's end, its stdin closed, or mid-turn
    /// (codex::session `subagents_cut_at_turn_end`).
    TurnEnd,
    /// Claude Code ended the turn's background work itself: its wait for it
    /// ran out (background/run.rs `stops_background`), or, with `Loss::by`,
    /// its process went with it.
    #[default]
    #[serde(other)]
    Ceiling,
}

/// How a turn's process went with subagents unfinished, by no word of its
/// CLI's (`Loss::by`). A value a later Luna adds reads as `Exited`, which is
/// last for that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LostBy {
    /// Luna stopped it: a stop, an interrupt, Luna's own going
    /// (`Run::luna_stopped`).
    Stopped,
    /// Killed by something else, or gone on an error.
    #[serde(other)]
    Exited,
}

impl Observed {
    /// A turn's process is up.
    pub(super) fn begin_turn(&mut self) {
        self.generation += 1;
        self.rerouted = None;
        self.acted = false;
    }

    /// What the rollout said of a Codex turn once it was over, unless another
    /// has begun since: its model.
    pub(super) fn apply_rollout(&mut self, generation: u64, model: Option<String>) {
        if self.generation == generation && model.is_some() {
            self.model = model;
        }
    }
}

#[derive(Clone)]
pub(super) enum Reroute {
    Pending(String),
    Confirmed,
}

pub(super) struct Run {
    pub(super) pid: Option<u32>,
    /// When the turn started, for the window's "working 4 min".
    pub(super) started_ms: u64,
    /// A stop came while the turn was claimed but had no process yet: it
    /// has no pid to kill, so `spawn_turn` does not start it, or kills what
    /// it just started.
    pub(super) stopped: bool,
    /// The CLI's stdin, while it still takes text (`feed_stdin`): Claude
    /// Code's stream-json lines, a Codex server's JSON-RPC.
    pub(super) feed: Option<std::sync::mpsc::Sender<String>>,
    /// A Codex turn's conversation with its `codex app-server` (appserver.rs).
    pub(super) rpc: Option<Rpc>,
    /// Its process has been reaped: its pid is no longer its own to signal.
    pub(super) exited: bool,
    /// The uuid of the line this process was started on.
    pub(super) line: Option<String>,
    /// A `result` of this process's said it failed: a later one that succeeds
    /// clears what that one left in `Entry::error`.
    pub(super) result_failed: bool,
    /// Claude Code: the API error this process's model message stood in for
    /// (its stream's `assistant` event's `error`, `StopFailure`'s words:
    /// `rate_limit`, `billing_error`, …), for the `result` that fails on it.
    pub(super) api_error: Option<&'static str>,
    /// Its CLI has written the turn's `result` and the main loop has said
    /// nothing since: the process is up only for what the turn left in the
    /// background (`waits_on_background`).
    pub(super) after_result: bool,
    /// How many background tasks (subagents, shells, monitors) its CLI says
    /// it has running, from its last `background_tasks_changed`.
    pub(super) background_tasks: usize,
    /// How many of those may ask for a permission or put a question: the
    /// background subagents and workflows (`task_type` `local_agent`,
    /// `local_workflow`, or none said), not its shells and monitors
    /// (events.rs `keeps_listening`).
    pub(super) asking_tasks: usize,
    /// The ids of the tool calls this process's stream has shown, the newest
    /// `TOOL_USES_KEPT`: an ask on its stdout is about one of them (ask.rs
    /// `take_ask`).
    pub(super) tool_uses: VecDeque<String>,
    /// Claude Code: the tool calls of its main thread under way (a `tool_use`
    /// its `user` `tool_result` has not answered yet): what text that joined
    /// its turn waits behind (events.rs `track_open_tools`).
    pub(super) open_tools: Vec<OpenTool>,
    /// The background subagents its CLI has said it started, and whether each
    /// is over (events.rs `track_subagent`): those not over when the process
    /// goes ended with it, their work undone.
    pub(super) subagents: Vec<Subagent>,
    /// The background tasks a subagent of its started (its own shells,
    /// monitors, subagents), by `task_id`, till their end: the `task_id` of
    /// the subagent that started each, None for a shell known only to be a
    /// subagent's (`owned_by_subagent`). The CLI hands such an end to that
    /// subagent while it runs, and to the main thread once it does not
    /// (events.rs `subagents_task`).
    pub(super) subagents_tasks: HashMap<String, Option<String>>,
    /// The subagents of any depth its stream has said started and not yet
    /// said ended (`task_started`, `task_notification`): the ones a task's
    /// end can go to rather than to the main thread.
    pub(super) agents_running: std::collections::HashSet<String>,
    /// The turn's `result` is the last its main thread wrote: a task stopped
    /// now is the CLI's doing on its way out, not the model's.
    pub(super) model_done: bool,
    /// Luna stopped this process (a stop, an interrupt, its own going): what
    /// went with it is no doing of its CLI's.
    pub(super) luna_stopped: bool,
    /// The id of the `interrupt` control request Luna wrote on its stdin
    /// (control.rs `ask_to_stop`): the `result` that follows is that stop's,
    /// not a failure of the turn's.
    pub(super) interrupt: Option<String>,
    /// Since when its stdin has been kept open past a `result` while its own
    /// background tasks run, for their asks and a lead's notices (events.rs
    /// `keeps_listening`); None once it is closed as ever.
    pub(super) listening_since: Option<u64>,
    /// The processes in its job, as read while it waits so (rows.rs `lives`):
    /// what its caller hears it waits on, where its stream says nothing.
    pub(super) watched: Vec<Leftover>,
    /// Which claim this is, of all this core has made: a batch reserved on it
    /// (`Reservation`) tells the claim it holds from one made after it.
    pub(super) claim: u64,
    /// Whether this process may allow on its own word what a helper of its
    /// asks: false until its CLI has said it runs unrestricted (events.rs
    /// `runs_in`), and for good once the process is gone. None where nothing
    /// may give it that.
    pub(super) standing: Option<crate::agents::Standing>,
}

/// A tool call of a Claude Code turn's main thread under way (`Run::open_tools`).
pub(super) struct OpenTool {
    /// Its `tool_use` id.
    pub(super) id: String,
    pub(super) name: String,
    /// Since when it has run: its permission's answer, or its task's start,
    /// where the stream says so; else the `tool_use` itself.
    pub(super) since_ms: u64,
    /// The `can_use_tool` request it waits on, if its CLI asked: it starts
    /// once the answer is echoed.
    pub(super) asked: Option<String>,
}

/// A background subagent (a `local_agent` task) of a Claude Code turn's process.
pub(super) struct Subagent {
    pub(super) task_id: String,
    /// Which registration of it this is: a subagent resumed in the same
    /// process keeps its `task_id` and gets a new `run_id` (2.1.325).
    pub(super) run_id: Option<String>,
    /// What the model called it as it started it: what its callers read.
    pub(super) description: String,
    /// Its CLI said it completed or failed, or the model stopped it.
    pub(super) done: bool,
    /// Its CLI stopped it on its way out: never undone by a later event of
    /// the same run, whatever order they come in.
    pub(super) cut: bool,
}

/// Text moved from a helper's queue onto the stdin of its running process
/// (events.rs `feed_queued`): whose answer that process owes now
/// (agents/owed.rs `moved_onto_stdin`).
pub(super) struct Drained {
    /// Its `Queued::id`.
    pub(super) id: String,
    /// Its sender.
    pub(super) from: Option<String>,
    /// The helper's turn count while that process ran: its end goes past it.
    pub(super) turns_ended: u32,
}

impl Run {
    pub(super) fn claimed(pid: Option<u32>, started_ms: u64) -> Run {
        static CLAIMS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let claim = CLAIMS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Run {
            pid,
            started_ms,
            stopped: false,
            feed: None,
            rpc: None,
            exited: false,
            line: None,
            result_failed: false,
            api_error: None,
            after_result: false,
            background_tasks: 0,
            asking_tasks: 0,
            tool_uses: VecDeque::new(),
            open_tools: Vec::new(),
            subagents: Vec::new(),
            subagents_tasks: HashMap::new(),
            agents_running: Default::default(),
            model_done: false,
            luna_stopped: false,
            interrupt: None,
            listening_since: None,
            watched: Vec::new(),
            claim,
            standing: None,
        }
    }
}

/// A fresh id in the shape Claude Code's stream-json wants of a message's uuid.
/// Unique is all it has to be; no crate here makes them.
pub(super) fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let word = |n: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n);
        h.finish()
    };
    let (a, b) = (word(SEQ.fetch_add(1, Ordering::Relaxed)), word(crate::throttle::now_ms()));
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        0x8000 | ((b >> 48) & 0x3fff),
        b & 0xffff_ffff_ffff
    )
}

/// Text sent to a helper, and by whom: what never reaches it goes back only to
/// whoever sent it, sessions being free to keep things from each other.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Queued {
    /// None: no session's (a notice of Luna's, an opening prompt), its parent's
    /// to hear of.
    #[serde(default)]
    pub from: Option<String>,
    pub text: String,
    /// Its own id, the same on every try.
    #[serde(default = "new_id")]
    pub id: String,
    /// The uuid of the stdin line that carries it: its own, or the first's of the
    /// batch it went in. What the CLI's word and its transcript go by (`took`,
    /// `settle_lines`). None once nothing can come of that line any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    /// Its turn was cut off with it on stdin, by a core going or a line Luna
    /// could not read, and nothing can tell whether the model got it: its
    /// sender decides, and it is not sent again by itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maybe_reached: bool,
    /// The session that sent it is deleted: nobody asks for it once it cannot
    /// reach the helper any more (queue.rs `keep_for_deleted`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sender_deleted: bool,
    /// Codex: it has gone to the server as the message `line` names (its
    /// `clientUserMessageId`), saved so before it went (appserver.rs
    /// `send_turn`, a steer): a core gone before the server said it took it
    /// settles its fate by the rollout, never by sending it again
    /// (persist.rs `settle_sent`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sent: bool,
    /// A notice's `[job running: …]` footers, each a helper's: brought up to
    /// what its job holds as the text is written (control.rs `refresh_jobs`),
    /// on a stdin or as a turn's start, however long it waited in the queue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<JobFooter>,
}

/// What opens a text whose sender is told that it may have arrived.
const MAY_HAVE: &str =
    "[This one MAY have reached it before its turn was cut off: Luna cannot tell. Check what it did before sending it again.]";

/// Whether `told` (`Queued::told`) says that the text may have arrived.
pub fn may_have_reached(told: &str) -> bool {
    told.starts_with(MAY_HAVE)
}

impl Queued {
    /// Its words for whoever hears that it did not reach the helper, saying so
    /// where it may have (`maybe_reached`).
    pub fn told(&self) -> String {
        if self.maybe_reached {
            format!("{MAY_HAVE}\n\n{}", self.text)
        } else {
            self.text.clone()
        }
    }

    pub fn new(from: Option<String>, text: String) -> Queued {
        Queued { from, text, id: new_id(), line: None, maybe_reached: false, sender_deleted: false, sent: false, jobs: Vec::new() }
    }
}

/// Where in a notice's text a helper's `[job running: …]` stands, by byte
/// range: what is rewritten there, and nothing else, a reply quoted in the
/// notice that reads alike included.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct JobFooter {
    pub helper: String,
    pub at: usize,
    pub len: usize,
}

#[cfg(test)]
impl From<&str> for Queued {
    fn from(text: &str) -> Queued {
        Queued::new(None, text.to_string())
    }
}

#[cfg(test)]
impl PartialEq<&str> for Queued {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

/// A permission or question held for an answer.
pub(super) struct Held {
    pub(super) serial: u64,
    pub(super) ask: Ask,
    /// The tool input as the CLI sent it, returned with the answer.
    pub(super) input: Value,
    /// What a yes covers (ask.rs `covered`), where `input` is not that: a
    /// Codex server's request, by its method's arguments. Null: `input` is.
    pub(super) covers: Value,
    /// The call's id, by which its stream-json message says who made it.
    pub(super) tool_use_id: Option<String>,
    pub(super) answer: Option<Value>,
    /// Asked by its CLI on its stdout (ask.rs `take_ask`): where the answer
    /// goes. None for one held for a test.
    pub(super) reply: Option<Reply>,
}

/// Where the answer to an ask its CLI made on its stdout goes: the stdin of
/// the process `claim` that asked, as the answer to `request_id`.
pub(super) struct Reply {
    pub(super) claim: u64,
    pub(super) request_id: String,
    /// When it was read, for `ASK_TIMEOUT` (ask.rs `expire_asks`).
    pub(super) since: std::time::Instant,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_read_of_a_turn_gone_by_does_not_touch_the_next() {
        let mut o = Observed::default();
        o.begin_turn();
        let generation = o.generation;
        o.begin_turn();
        o.model = Some("rerouted-to".into());
        o.rerouted = Some(Reroute::Confirmed);
        o.apply_rollout(generation, Some("asked-for".into()));
        assert_eq!(o.model.as_deref(), Some("rerouted-to"));
        assert!(o.rerouted.is_some(), "its own lookup is its own to skip");
    }

    /// How full the context is, off a transcript and a rollout as Claude Code
    /// 2.1.3xx and Codex 0.166.0 write them, cut to the fields read here.
    #[test]
    fn context_is_what_the_last_answer_left_in_the_window() {
        let dir = std::env::temp_dir().join(format!("luna-context-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let claude = dir.join("transcript.jsonl");
        let prompt = r#"{"type":"user","message":{"role":"user","content":"hi"}}"#;
        std::fs::write(&claude, format!("{prompt}\n")).unwrap();
        assert_eq!(Context::read(&claude, "context-test", Provider::Claude, None).map(|(c, _)| c), None, "no answer yet");
        // Input side only, cache included; a subagent's runs in a window of its own.
        let answer = r#"{"type":"assistant","message":{"model":"claude-sonnet-4-5","usage":{"input_tokens":10,"cache_creation_input_tokens":20000,"cache_read_input_tokens":29990,"output_tokens":300},"content":[]}}"#;
        let subagent = r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-sonnet-4-5","usage":{"input_tokens":150000},"content":[]}}"#;
        std::fs::write(&claude, [prompt, answer, subagent].join("\n") + "\n").unwrap();
        let context = Context::read(&claude, "context-test", Provider::Claude, None).map(|(c, _)| c);
        assert_eq!(context, Some(Context { pct: 25, tokens: 50_000, window: 200_000, basis: "model" }));
        assert_eq!(serde_json::to_value(context).unwrap(), json!({ "pct": 25, "tokens": 50000, "window": 200000, "basis": "model" }));

        let codex = dir.join("rollout-2026-11-05T10-00-00-abc.jsonl");
        let started = concat!(
            r#"{"timestamp":"t","type":"session_meta","payload":{"id":"abc","cwd":"/p"}}"#,
            "\n",
            r#"{"timestamp":"t","type":"turn_context","payload":{"model":"gpt-5-codex"}}"#,
            "\n",
            r#"{"timestamp":"t","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"primary":null}}}"#,
            "\n",
        );
        std::fs::write(&codex, started).unwrap();
        assert_eq!(
            Context::read(&codex, "context-test", Provider::Codex, None).map(|(c, _)| c),
            None,
            "a count of rate limits alone: no turn yet"
        );
        // Reasoning is not kept in the window, as Codex itself counts it.
        let count = r#"{"timestamp":"t","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":90000},"last_token_usage":{"input_tokens":64000,"output_tokens":700,"reasoning_output_tokens":100,"total_tokens":64700},"model_context_window":258400}}}"#;
        std::fs::write(&codex, format!("{started}{count}\n")).unwrap();
        assert_eq!(
            Context::read(&codex, "context-test", Provider::Codex, None).map(|(c, _)| c),
            Some(Context { pct: 25, tokens: 64_600, window: 258_400, basis: "model" })
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_model_comes_back_with_the_helper_and_the_last_event_only_as_the_turn_end() {
        let o = Observed { model: Some("m".into()), turn_ended_ms: 5, event_ms: 9, ..Default::default() };
        let json = serde_json::to_value(&o).unwrap();
        assert!(json.get("eventMs").is_none(), "not written with every event");
        let back: Observed = serde_json::from_value(json).unwrap();
        assert_eq!((back.model.as_deref(), back.turn_ended_ms, back.event_ms), (Some("m"), 5, 0));
        // helpers.json from before these fields reads as nothing known.
        let bare: Observed = serde_json::from_value(json!({})).unwrap();
        assert_eq!((bare.model, bare.turn_ended_ms), (None, 0));
    }

    #[test]
    fn a_helper_saved_before_these_options_comes_back_without_them() {
        let spec: Spec = serde_json::from_value(json!({
            "provider": "claude", "accountPath": "C:\\acc", "folder": "C:\\p", "worktree": false, "model": null,
            "effort": "low", "mode": "default", "autoReview": false, "tools": false, "hooksUnasked": false,
            // Gone since, and no bar to what it is said beside.
            "parentMoved": true,
        }))
        .expect("helpers.json from before them still reads");
        assert!(!spec.read_only && spec.agent.is_none() && spec.parent.is_none());
    }

    /// A helper 0.19 saved with a worktree of its own comes back: what Luna kept
    /// of the worktree is let go, the helper runs on.
    #[test]
    fn a_helper_saved_with_a_worktree_of_its_own_still_reads() {
        let spec: Spec = serde_json::from_value(json!({
            "provider": "claude", "accountPath": "C:\\acc", "folder": "C:\\p", "worktree": true, "worktreeName": "luna-x",
            "model": null, "effort": "low", "mode": "default", "autoReview": false, "tools": false, "hooksUnasked": false,
        }))
        .expect("a helpers.json of 0.19 still reads");
        assert_eq!(spec.folder, "C:\\p");
    }

    #[test]
    fn ids_are_uuids_and_differ() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        let parts: Vec<&str> = a.split('-').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12], "{a}");
        assert!(parts[2].starts_with('4') && "89ab".contains(&parts[3][..1]), "{a}");
        assert!(a.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));
    }
}
