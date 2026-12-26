//! Helpers with no terminal and no row: every one `luna_session_spawn` starts. The
//! person watches one read-only, or opens it as a chat, which hands it over to
//! them for good (agents/handover.rs). Each turn is one run of the CLI in its headless
//! mode — `claude -p --output-format stream-json`, `codex app-server` — with
//! the prompt on stdin (Claude Code's first line; a Codex server's
//! `turn/start`), the events on stdout, and the next turn a resume of the
//! same conversation. Whether it works is whether that process runs; what it
//! said is the turn's last message. No screen to read, no keys to press, and
//! no window needed to start one.
//!
//! Claude Code's stdin stays open until its first `result` (`feed_stdin`), and
//! past it while its background tasks run, so text sent meanwhile joins the
//! turn: the CLI takes it in at the next tool boundary, and says so (`took`).
//! A Codex server's stays open until `turn/completed`, and text sent
//! meanwhile steers the turn (`turn/steer`, appserver.rs), the model's once
//! it is a message of the turn.
//!
//! A helper is never left to ask the air: Claude Code's permission prompts
//! and `AskUserQuestion` come as control requests on its stdout
//! (`--permission-prompt-tool stdio`), a Codex server's approvals and
//! questions as its requests (appserver.rs), each held until the agent that
//! spawned it answers with `luna_session_answer`, and the answer goes back on
//! its stdin. A stop or an interrupt asks its CLI to stop the turn first
//! (Claude Code's `interrupt` control request, Codex's `turn/interrupt`)
//! before it kills anything (control.rs `ask_to_stop`).
//!
//! The conversation itself lands on disk as with any session — Claude Code's
//! transcript, Codex's rollout — so `luna_message_list` reads it there.

use crate::agents::Ask;
use crate::procs::{left_names, Leftover};
use crate::provider::Provider;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::{Condvar, Mutex, OnceLock};

mod appserver;
mod ask;
mod command;
mod control;
mod events;
mod persist;
mod places;
mod queue;
mod rows;
pub(crate) use rows::helper_properties;
mod run;
#[cfg(test)]
mod testkit;
mod types;

// Every file of the module reaches the others' items through `use super::*`,
// and the rest of the crate keeps its `crate::background::X` paths.
use appserver::*;
pub(crate) use ask::*;
use command::*;
pub(crate) use control::*;
pub(crate) use events::*;
pub(crate) use persist::*;
pub(crate) use places::*;
pub(crate) use queue::*;
pub(crate) use rows::*;
pub(crate) use run::*;
#[cfg(test)]
pub(crate) use testkit::*;
pub(crate) use types::*;

/// Lines of what a helper did kept for `luna_message_list(screen)`: its messages,
/// commands and errors, one line each.
const LOG_LINES: usize = 200;
/// How much of a message one log line keeps.
const LOG_CHARS: usize = 300;
/// How long a held permission or question waits for `luna_session_answer` before the
/// CLI is told nobody answered. Under the MCP call timeout the CLIs are given
/// (pty/start.rs `MCP_TOOL_TIMEOUT_MS`).
const ASK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// Tool calls kept with who made them (`Entry::calls`): more than a turn's
/// subagents ask about at once.
const CALLS: usize = 64;
/// How many of what was moved onto stdin a helper keeps past the process that
/// took it (`Entry::drained`): the sends that may still be looking for theirs
/// are the few in flight in this moment, not one per process.
const DRAINED_KEPT: usize = 16;

struct Entry {
    spec: Spec,
    /// When it was spawned.
    started_ms: u64,
    /// Claude Code's session id / Codex's thread id, once the first turn has
    /// said it.
    session: Option<String>,
    /// Where the CLI says it works: the worktree it went into, if it did.
    cwd: Option<String>,
    run: Option<Run>,
    /// What the most recent process and its thread were actually launched with.
    properties: Option<luna_window::dto::LaunchRecord>,
    /// Provider-reported startup status for that launch.
    mcp_servers: Option<Vec<luna_window::dto::Server>>,
    effective_mode: Option<String>,
    /// The last turn's compaction inputs, kept here through idle.
    compaction: Option<crate::to_compact::Launch>,
    turns_ended: u32,
    /// Text sent while a turn ran, for the turn after it.
    queue: Vec<Queued>,
    /// The batch a turn was claimed for, from then until the CLI has it: saved,
    /// so that a core killed in between neither forgets it nor, reading an older
    /// save, hands back what was processed. Claude Code has it when it says so
    /// (`took`), a pipe taking the bytes being no sign of that; a Codex server
    /// when it answers the turn's `turn/start` (appserver.rs).
    in_flight: Vec<Queued>,
    /// Text that joined the running turn on stdin, until the CLI says it took
    /// it in. One killed before that has not kept it, whatever the pipe took.
    fed: Vec<Queued>,
    /// What was moved from its queue onto its running process's stdin
    /// (events.rs `feed_queued`), oldest first: all of it while that process
    /// runs, the last DRAINED_KEPT once it is gone (`turn_over`). A send
    /// whose debt goes in only after its text was moved, taken in and
    /// answered, and the process gone, still finds what it is owed by there
    /// (`moved_onto_stdin_at`). Not saved: a core gone takes the send with it.
    drained: Vec<Drained>,
    received: VecDeque<(String, u32)>,
    log: VecDeque<String>,
    /// What it is held on, oldest first: parallel subagents and tool calls ask
    /// at once, and the first still unanswered is the one shown.
    held: VecDeque<Held>,
    /// Its latest tool calls by id, with who made them, the helper itself or
    /// a subagent of it, as its stream-json messages say: a permission call
    /// names only the id. The newest `CALLS`.
    calls: VecDeque<(String, crate::agents::AskSource)>,
    /// The CLI could not run or quit on an error before saying anything.
    error: Option<String>,
    /// The `error` that is its CLI's own text, and what kind of failure that
    /// was, which is all Luna's log says of it (`run::log_failed_end`). Of an
    /// `error` put in its place since, it says nothing.
    cli_error: Option<(String, String)>,
    /// Its last turn was stopped by the core going, not ended by the CLI:
    /// what the caller is told of it says so.
    cut_short: bool,
    /// The interrupted turn has already been reported as staying stopped.
    interruption_warned: bool,
    /// Its turn goes on by itself once Luna can tell whether it still may run
    /// unrestricted, or has waited long enough (`resume_each`).
    resume_waits: bool,
    /// Text that was queued behind a turn the core's going stopped: it never
    /// reached the CLI. Kept, across cores too, until a caller has been told
    /// (agents/ `undelivered_shown`) or a turn of `resume` has taken it.
    undelivered: Vec<Queued>,
    /// Its turn's processes are in a job tied to the core (procs/), so a core
    /// that dies takes them along. Saved: without it the next core cannot tell
    /// that a turn it did not stop is over.
    tied: bool,
    /// Taken up with nothing of the last core's turn left to overlap (`tied`, or
    /// that core stopped it itself): `resume` may start another.
    resumable: bool,
    /// Nothing says an earlier core's turn ended. Saved, or the next core would
    /// read the `cut_short` this core saves as that core having stopped it. Until
    /// that turn's CLI process is seen gone (`cli`, `settle_unsure`) or a later
    /// core's look says its tie saw it out (`LastTies`); no turn starts, nor is it
    /// opened as a chat, meanwhile: either would run the conversation beside it.
    unsure: bool,
    /// The latest turn's CLI process, by pid and start as the OS counts it
    /// (`procs::started_of`): kept past the turn and saved, what tells whether
    /// a turn a core went from while it ran is still running.
    cli: Option<(u32, u64)>,
    /// What its latest turn was started on, for as long as no turn has named
    /// its conversation: with nothing on disk to resume, that is all there is
    /// of a helper a core's going stops now.
    opening: Option<String>,
    /// The id of the line that carried it, kept with it: taken up again it is the
    /// same message, not a copy of whatever else holds it (`lone_opening`).
    opening_id: Option<String>,
    /// The job every turn's process is put in, the first one's made for it:
    /// what a turn leaves running is still the helper's between turns, holds
    /// the machine as a chat's would, and is ended with the helper. Tied to
    /// the core: a helper has no terminal whose going would end its CLI, and
    /// one left running by a core that died would run alongside the turn the
    /// next core starts on the same conversation (procs/).
    job: Option<std::sync::Arc<crate::procs::Job>>,
    /// An untied Windows job a keeper holds across an orderly core exit.
    #[cfg(windows)]
    kept_job: Option<JobHandoff>,
    /// Keepers from earlier handoffs of the same job. Any one can still
    /// hold a handle after the latest keeper lets go.
    #[cfg(windows)]
    prior_keepers: Vec<JobHandoff>,
    /// Its turns left something running in that job, when last looked: at the
    /// end of its turn and at every read of the records since (`lives`).
    /// Reading a job takes a process snapshot, too much for every
    /// `turn_state`, and not under the registry lock.
    left_running: bool,
    work: crate::procs::Work,
    walks: HashMap<(u32, u64), crate::procs::Work>,
    outside_names: Vec<String>,
    /// Its job would not list when last looked at between turns: what its
    /// turns left is not known, and its record counts that as active.
    left_unlisted: bool,
    /// Turns whose process could not be put in its job (`procs::adopt` or
    /// `join` refused), by the CLI's pid and the turn's start: what they
    /// started is in no job, and not known (active) until a walk below each
    /// by parent links finds nothing left (`procs::Work::below`).
    outside: Vec<(u32, u64)>,
    /// Its last job was confirmed empty or gone. This is saved separately
    /// from outstanding parent walks and cleared as a turn begins.
    left_seen_out: bool,
    /// What that is, process by process, as last read between turns: what
    /// `luna_session_get` names. Its record counts each as a shell running for
    /// as long as it is there.
    left: Vec<Leftover>,
    /// A stop between turns is ending what its turns left (`kill`): no turn
    /// starts meanwhile, as its CLI would land in the job being emptied; text
    /// sent queues, and starts the next turn once the stop is through.
    ending_left: bool,
    /// Being opened as a chat (`background_promote`), until the window says how
    /// its row came out: no turn starts meanwhile, as its conversation may be
    /// resumed in a terminal any moment, and its parent can neither stop nor
    /// delete it; text sent queues, and is told of as never delivered once the
    /// person has it (agents/handover.rs).
    promoting: bool,
    /// When `promoting` began, on the wall clock: what is saved of it, so the
    /// next core goes on counting (persist.rs).
    promoting_since: u64,
    /// The same on this core's monotonic clock, for PROMOTE_TIMEOUT_MS: a wall
    /// clock set forward (a sync, a resume from sleep) would lapse an opening
    /// at once.
    promoting_at: std::time::Instant,
    /// The window's id of the opening `promoting` is for (`background_promote_as`):
    /// a word that one opening failed undoes that one alone. None for one an
    /// older window began, or one a core took up from the last.
    promotion: Option<String>,
    /// The opening the window said failed before its word to begin it came (a
    /// word it gave up waiting on, still on its way): that word, when it comes,
    /// begins nothing.
    called_off: Option<String>,
    /// A delete is under way (`claim_delete`), until it has removed the helper or
    /// been refused: no turn starts, and it is not opened as a chat, meanwhile, so
    /// what the delete went by (whose it is, that it is idle) still
    /// holds when it removes it. Text sent queues, and goes with it.
    deleting: bool,
    /// The window's word that its row is made is being acted on (rows.rs
    /// `background_promoted`): a second word, a retry whose first answer was
    /// lost, hands nothing over again.
    handing: bool,
    /// Its next turn waits for a place on its line (places.rs), since this
    /// mark (`places::next_mark`): turns waiting start in the order of it.
    /// Cleared as a turn is claimed. Not saved: a core taking it up asks again.
    waits_since: Option<u64>,
    observed: Observed,
}

#[cfg(windows)]
struct JobHandoff {
    receipt: crate::procs::KeptJob,
    release: Option<crate::procs::KeeperRelease>,
}

#[cfg(windows)]
impl From<crate::procs::KeptJob> for JobHandoff {
    fn from(receipt: crate::procs::KeptJob) -> Self {
        Self { receipt, release: None }
    }
}

#[cfg(windows)]
impl Entry {
    fn has_keeper(&self) -> bool {
        self.kept_job.is_some() || !self.prior_keepers.is_empty()
    }

    fn hand_off_job(&mut self, receipt: crate::procs::KeptJob) {
        self.prior_keepers.extend(self.kept_job.replace(receipt.into()));
    }

    fn take_receipts(&mut self) -> Vec<crate::procs::KeptJob> {
        self.kept_job.take().into_iter().chain(self.prior_keepers.drain(..)).map(|keeper| keeper.receipt).collect()
    }
}

impl Entry {
    fn sandbox_history_interrupted(&self) -> bool {
        self.cut_short || self.observed.stopped.as_ref().is_some_and(|(turn, why)| *turn == self.turns_ended && why == INTERRUPTED)
    }

    fn codex_turn_folder(&self) -> &str {
        self.cwd
            .as_deref()
            .filter(|cwd| !crate::pty::same_dir(cwd, &self.spec.folder) && std::path::Path::new(cwd).is_dir())
            .unwrap_or(&self.spec.folder)
    }

    /// A desktop app may be idle for power yet still be affected by
    /// stopping, deleting or giving away the job.
    fn occupied(&self) -> bool {
        #[cfg(windows)]
        if self.job.as_ref().is_some_and(|job| job.occupied()) {
            return true;
        }
        self.left_running
    }

    /// Something has it held between turns: no turn starts until it lets go.
    fn held_back(&self) -> bool {
        self.promoting || self.deleting
    }

    /// Whether it is still `unsure`: cleared here once its last turn's CLI is
    /// seen gone, the pid no longer that process, on Windows as elsewhere.
    /// Nothing known of it, it stays.
    fn settle_unsure(&mut self) -> bool {
        if self.unsure && cli_gone(self.cli) {
            self.unsure = false;
        }
        self.unsure
    }

    /// Whether that turn may still be running, as far as the PC goes: `unsure`,
    /// but for one with no process on record to look for that an explicit stop
    /// took as gone (`settle_unlisted`), which would hold it for good.
    fn in_doubt(&self) -> bool {
        self.unsure && !(self.cli.is_none() && self.left_seen_out)
    }
}

/// Whether a turn's CLI (`Entry::cli`) is seen gone: the system says its pid
/// runs no process, or one started at another time, or that it exited
/// (`procs::gone`). False with nothing known of it, and for a look that failed:
/// a failed read is no exit.
fn cli_gone(cli: Option<(u32, u64)>) -> bool {
    cli.is_some_and(|(pid, started)| crate::procs::gone(pid, started))
}

/// What a helper `unsure` is told of a turn asked of it.
const UNSURE_TURN: &str = "its last turn may still be running from before Luna's core restarted, untied, on this same conversation, and a turn now would run beside it. Send again once that process has ended";

struct Registry {
    entries: HashMap<String, Entry>,
    next_serial: u64,
    /// Which helper each ask this core has given out went to, answered or not:
    /// an `askId` that was never one is told apart from one that has gone.
    asked: HashMap<u64, String>,
    /// The core is leaving (`stop_all`): no turn starts from here on.
    closed: bool,
    /// Which of the agents registry's parent changes each helper's
    /// `Spec::parent` was last set from (`set_parent`).
    parent_changes: HashMap<String, u64>,
    /// Places promised to spawns under way, by the agents' request, with the
    /// session that asked (places.rs `promise_place`): each counts on that
    /// session's line until its helper's first turn takes it over (`start_on`)
    /// or the spawn goes.
    promised: HashMap<u64, String>,
}

fn reg() -> &'static (Mutex<Registry>, Condvar) {
    static R: OnceLock<(Mutex<Registry>, Condvar)> = OnceLock::new();
    R.get_or_init(|| {
        (
            Mutex::new(Registry {
                entries: HashMap::new(),
                next_serial: 1,
                asked: HashMap::new(),
                closed: false,
                parent_changes: HashMap::new(),
                promised: HashMap::new(),
            }),
            Condvar::new(),
        )
    })
}

fn lock() -> std::sync::MutexGuard<'static, Registry> {
    reg().0.lock().unwrap_or_else(|e| e.into_inner())
}

fn ask_epoch() -> &'static str {
    static EPOCH: OnceLock<String> = OnceLock::new();
    EPOCH.get_or_init(|| format!("a{}-", crate::secret::random_hex(16)))
}

fn ask_id_of(serial: u64) -> String {
    format!("{}{serial}", ask_epoch())
}

/// A chat id like the window's own (chats.store `newId`), so a helper opened
/// as a chat later looks like any other.
pub fn mint_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let base36 = |mut n: u64| {
        let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
        let mut s = Vec::new();
        loop {
            s.push(digits[(n % 36) as usize]);
            n /= 36;
            if n == 0 {
                break;
            }
        }
        s.reverse();
        String::from_utf8(s).unwrap_or_default()
    };
    format!("c{}{}", base36(crate::throttle::now_ms()), base36(SEQ.fetch_add(1, Ordering::Relaxed) + 1000))
}

pub fn has(id: &str) -> bool {
    lock().entries.contains_key(id)
}

/// Every background helper's id, between turns too.
pub fn ids() -> Vec<String> {
    lock().entries.keys().cloned().collect()
}

/// Whether the person is opening helper `id` as a chat (`background_promote`).
pub fn promoting(id: &str) -> bool {
    lock().entries.get(id).is_some_and(|e| e.promoting)
}

/// How many helpers are active (`Life::active`): in a turn, or between turns
/// with what their turns left still in their job. What keeps the core, as a
/// running session does, for the core's going would end that work.
pub fn running() -> usize {
    running_counts().0
}

/// `running`, and how many of those are between turns, counted only for what
/// their turns left (ipc.rs `Welcome::left_only`): read together, under one
/// lock, so a helper that starts a turn meanwhile is never one of them.
pub fn running_counts() -> (usize, usize) {
    counts_of(lock().entries.values())
}

/// For a core asked to leave only if nothing but what helpers' turns left
/// runs in it (coreproc.rs `left_only_now`): closes the registry, as the
/// core's going does, unless a helper is in a turn, claimed or with a process.
/// Looked at and closed under one lock, so no turn starts after the look.
/// None if a helper is in a turn.
pub fn close_if_left_only() -> Option<Closed> {
    close_in(&mut lock())
}

fn close_in(r: &mut Registry) -> Option<Closed> {
    if !between_turns(r.entries.values()) {
        return None;
    }
    let closed = Closed(!r.closed);
    r.closed = true;
    Some(closed)
}

/// What `close_if_left_only` closed, taken back with `reopen` if the core
/// does not leave after all. One closed already (the core winding down for
/// the PC's shutdown) is left so.
#[must_use]
pub struct Closed(bool);

impl Closed {
    pub fn reopen(self) {
        if self.0 {
            lock().closed = false;
        }
    }
}

fn between_turns<'a>(mut entries: impl Iterator<Item = &'a Entry>) -> bool {
    entries.all(|e| e.run.is_none())
}

fn counts_of<'a>(entries: impl Iterator<Item = &'a Entry>) -> (usize, usize) {
    entries.filter(|e| life_of(e).active()).fold((0, 0), |(all, left), e| (all + 1, left + usize::from(e.run.is_none())))
}

/// Whether a helper runs on this account folder, between turns too: its next
/// turn starts there.
pub fn uses_account(account_path: &str) -> bool {
    lock().entries.values().any(|e| crate::pty::same_dir(&e.spec.account_path, account_path))
}

#[cfg(windows)]
pub(crate) fn known_account_paths() -> Vec<std::path::PathBuf> {
    lock().entries.values().filter(|e| !e.spec.account_path.is_empty()).map(|e| e.spec.account_path.as_str().into()).collect()
}

/// The core is leaving: every turn in progress is stopped with its process
/// tree, and none starts after.
pub fn stop_all(reason: crate::agents::Stop) {
    let stopped: Vec<String> = lock().entries.iter().filter(|(_, e)| e.run.is_some()).map(|(id, _)| id.clone()).collect();
    stop_turns(true);
    keep_unrecorded_ends(&stopped, STOP_RECORD_WAIT);
    let jobs: Vec<_> = lock()
        .entries
        .iter_mut()
        .filter_map(|(id, e)| {
            let job = e.job.clone()?;
            e.tied = false;
            e.left_seen_out = false;
            Some((id.clone(), job))
        })
        .collect();
    // A crash after clearing a Windows tie must never find a saved record
    // claiming the OS killed its members. Keep the kernel ties on failed writes.
    if !save_helpers() && cfg!(windows) {
        return;
    }
    #[cfg(windows)]
    let mut retired = Vec::new();
    let mut seen_out = Vec::new();
    for (id, job) in jobs {
        end_leftovers(&id, Some(&job));
        crate::procs::let_go(&job);
        #[cfg(windows)]
        if reason == crate::agents::Stop::Leaving {
            let kept = crate::procs::keep_job(&job);
            if let Err(error) = &kept {
                crate::log::warn(
                    "background",
                    &format!("{}: could not keep its job for the next core: {error}", crate::agents::label(&id)),
                );
            }
            if matches!(&kept, Ok(None)) {
                seen_out.push(id.clone());
            }
            let mut r = lock();
            if let Ok(Some(kept)) = kept {
                if let Some(e) = r.entries.get_mut(&id) {
                    e.hand_off_job(kept);
                } else {
                    retired.push(kept);
                }
            }
            continue;
        }
        if crate::procs::left_in(&job).is_some_and(|left| left.is_empty()) {
            seen_out.push(id.clone());
        }
    }
    for (id, e) in lock().entries.iter_mut() {
        e.left_seen_out = left_seen_out(e, seen_out.contains(id));
    }
    #[cfg(windows)]
    save_and_discard(retired);
    #[cfg(not(windows))]
    let _ = reason;
    #[cfg(not(windows))]
    save();
}

/// Whether the job was seen empty, under this core or a previous one.
/// The outside-job walks are recorded independently.
fn left_seen_out(e: &Entry, emptied: bool) -> bool {
    emptied || (e.job.is_none() && e.left_seen_out)
}

/// How long a core that leaves waits for the turns it stopped to be recorded
/// as over (`keep_unrecorded_ends`).
const STOP_RECORD_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Waits up to `wait` for each turn of `ids` the core stopped to be recorded as over
/// by its reader (`turn_over`), which names the background subagents it took
/// for whoever is owed an answer. Whatever is still unrecorded then, its
/// Claude Code subagents known so far not done are kept as lost to Luna's
/// stop, the turn's end that the next core counts (persist.rs `taken_up`):
/// its callers hear of them with its cut-short notice. A Codex turn's are
/// read from its rollouts only at `turn_over`, so one this cuts off names
/// none.
fn keep_unrecorded_ends(ids: &[String], wait: std::time::Duration) {
    let unrecorded =
        || -> Vec<String> { ids.iter().filter(|id| lock().entries.get(*id).is_some_and(|e| e.run.is_some())).cloned().collect() };
    let deadline = std::time::Instant::now() + wait;
    while std::time::Instant::now() < deadline && !unrecorded().is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let lost: Vec<(String, Vec<String>)> = unrecorded()
        .into_iter()
        .filter_map(|id| {
            let names = unfinished_subagents(lock().entries.get(&id)?.run.as_ref()?);
            Some((id, names))
        })
        .filter(|(_, names)| !names.is_empty())
        .collect();
    for (id, names) in lost {
        // The registry's lock goes before this one.
        let callers = crate::agents::callers_owed(&id);
        let mut r = lock();
        let Some(e) = r.entries.get_mut(&id) else { continue };
        let Some(run) = e.run.as_mut() else { continue };
        run.subagents.clear();
        crate::log::info(
            "background",
            // Counted: their descriptions are the model's words.
            &format!(
                "{}: its turn's end went unrecorded as the core left; {} background subagent(s) kept as lost",
                crate::agents::label(&id),
                names.len()
            ),
        );
        let turn = e.turns_ended + 1;
        record_loss(&mut e.observed, turn, StopCause::Ceiling, Some(LostBy::Stopped), names, callers);
    }
}

/// The core stays after all — a shutdown of the PC it had wound down for was
/// taken back. Every helper's job is tied to the core again, as `stop_all` let
/// them go for a core that leaves: a later turn joins that same job, and a core
/// dying then must still take its processes along, or the next core would read
/// the tie it saved and start a second turn beside them. Each helper this core
/// stopped is settled as a new core would have found it (`settle_stopped`), and
/// turns may start again.
pub fn reopen() {
    let jobs: Vec<(String, std::sync::Arc<crate::procs::Job>)> =
        lock().entries.iter().filter_map(|(id, e)| Some((id.clone(), e.job.clone()?))).collect();
    let ties = retie(&jobs);
    let reached = stopped_lines();
    let mut r = lock();
    for (id, tied) in ties {
        if let Some(e) = r.entries.get_mut(&id) {
            e.tied = tied;
            #[cfg(windows)]
            {
                e.tied &= !e.has_keeper() && e.outside.is_empty();
            }
        }
    }
    for (id, e) in r.entries.iter_mut() {
        settle_stopped(e, &|line| reached.get(&(id.clone(), line.to_string())).copied().flatten());
    }
    r.closed = false;
}

/// Ties each helper's job to the core again, and says for each whether it took.
/// Off the registry's lock: a tie is a kernel call, or a word to the keeper.
fn retie(jobs: &[(String, std::sync::Arc<crate::procs::Job>)]) -> Vec<(String, bool)> {
    jobs.iter().map(|(id, job)| (id.clone(), crate::procs::tie(job, id))).collect()
}

/// What the conversations say of the lines the stopped turns had on stdin (a
/// Codex turn's: sent to its server) — by helper and line, whether the
/// transcript or rollout holds it, None where that
/// cannot be read — gathered off the registry's lock, as `restore` reads them
/// before taking a saved helper up.
fn stopped_lines() -> HashMap<(String, String), Option<bool>> {
    let pending: Vec<(String, Provider, String, Option<String>, Vec<String>)> = lock()
        .entries
        .iter()
        .filter(|(_, e)| e.cut_short && e.run.is_none())
        .map(|(id, e)| {
            let stores = [&e.in_flight, &e.fed, &e.undelivered];
            let lines = stores.iter().flat_map(|store| store.iter().filter_map(|q| q.line.clone())).collect();
            (id.clone(), e.spec.provider, e.spec.account_path.clone(), e.session.clone(), lines)
        })
        .collect();
    let mut reached = HashMap::new();
    for (id, provider, account, session, lines) in pending {
        match provider {
            Provider::Claude => {
                let transcript = session.and_then(|sid| crate::claude::session::find_transcript(&account, &sid));
                for line in lines {
                    let took = transcript.as_deref().and_then(|path| crate::claude::session::took_line(path, &line));
                    reached.insert((id.clone(), line), took);
                }
            }
            // A Codex thread's messages by the id each went as (persist.rs
            // `settle_sent`).
            Provider::Codex => {
                let arrived = codex_sent(&account, session.as_deref());
                for line in lines {
                    let took = Some(arrived.contains(&line));
                    reached.insert((id.clone(), line), took);
                }
            }
        }
    }
    reached
}

/// Stops every turn in progress with its process tree and takes what was
/// queued off it, kept as undelivered; `close` also keeps any from starting
/// after. A turn claimed but not yet started is stopped too: it does not
/// start. Returns how many it stopped.
pub fn stop_turns(close: bool) -> usize {
    stop_turns_of(close, &|_, _| true).len()
}

/// `stop_turns` for the helpers `of` picks, by id and record. Returns each
/// turn it stopped, by helper and claim (`Run::claim`): a turn started after
/// it is another's.
fn stop_turns_of(close: bool, of: &dyn Fn(&str, &Entry) -> bool) -> Vec<(String, u64)> {
    let (processes, stopped, ids): (Vec<TurnProcess>, Vec<(String, u64)>, Vec<String>) = {
        let mut r = lock();
        r.closed |= close;
        let mut processes = Vec::new();
        let mut stopped = Vec::new();
        let mut ids = Vec::new();
        for (id, e) in r.entries.iter_mut().filter(|(id, e)| of(id, e)) {
            let pid = stop_for_luna(e);
            if let Some(run) = &e.run {
                stopped.push((id.clone(), run.claim));
            }
            if let Some(pid) = pid {
                processes.push(TurnProcess::of(e, pid));
                ids.push(id.clone());
            }
        }
        (processes, stopped, ids)
    };
    reg().1.notify_all();
    // Their turns' exits are Luna's doing, not their CLI versions'.
    for id in &ids {
        crate::cli::session_stopped(id);
    }
    for process in processes {
        process.end();
    }
    stopped
}

/// A turn's process to end once the registry's lock is let go, named under it
/// while the run still has it: what goes is that process and no other the pid
/// has gone to since.
struct TurnProcess {
    pid: u32,
    /// Held, the pid is given to nobody else.
    #[cfg(windows)]
    _pin: crate::procs::Pin,
    /// Off Windows nothing holds a pid once the process is reaped: another
    /// one's is told by when it started.
    #[cfg(not(windows))]
    started: Option<u64>,
}

impl TurnProcess {
    fn of(e: &Entry, pid: u32) -> TurnProcess {
        #[cfg(windows)]
        let _ = e;
        TurnProcess {
            pid,
            #[cfg(windows)]
            _pin: crate::procs::pin(pid),
            #[cfg(not(windows))]
            started: e.cli.filter(|(of, _)| *of == pid).map(|(_, started)| started),
        }
    }

    /// Ends it with its tree.
    fn end(&self) {
        #[cfg(windows)]
        crate::pty::kill_tree(Some(self.pid));
        #[cfg(not(windows))]
        crate::keeper::end_tree(self.pid, self.started);
    }
}

/// `stop`, for Luna's sake and not the agent's: not ended, as its caller hears,
/// and what was queued behind it, which `stop` drops, is kept for its sender.
fn stop_for_luna(e: &mut Entry) -> Option<u32> {
    e.cut_short |= e.run.is_some();
    let flying = std::mem::take(&mut e.in_flight);
    e.undelivered.extend(flying);
    let fed = std::mem::take(&mut e.fed);
    e.undelivered.extend(fed);
    let queued = e.queue.clone();
    e.undelivered.extend(queued);
    stop(e)
}

/// Takes a helper's turn off, under the lock: drops what was queued, counted
/// as a turn that ended (whoever queued it waits on its end, which will not
/// come now), lets a held question go, and marks a claimed turn with no
/// process yet stopped. What joined the turn goes with it, its senders waiting
/// on the end of this very turn. A Codex turn is asked to stop
/// (`turn/interrupt`, `Rpc::interrupting`), its stdin left open for the
/// server's end of it; any other's stdin is closed. Returns the pid left to
/// kill, should it not stop.
fn stop(e: &mut Entry) -> Option<u32> {
    e.in_flight.clear();
    // A Codex turn's steers that its model has not read go with its
    // interrupt (appserver.rs): kept for their senders, not dropped unsaid.
    if e.run.as_ref().is_some_and(|run| run.rpc.is_some()) {
        let fed = std::mem::take(&mut e.fed);
        e.undelivered.extend(fed);
    } else {
        e.fed.clear();
    }
    if !e.queue.is_empty() {
        e.queue.clear();
        e.turns_ended += 1;
    }
    e.held.clear();
    let run = e.run.as_mut()?;
    // A Codex server asked to stop (control.rs `ask_to_stop`) keeps its stdin
    // for its `turn/completed`; any other closes.
    if !run.rpc.as_ref().is_some_and(|rpc| rpc.interrupting) {
        run.feed = None;
    }
    run.luna_stopped = true;
    if run.pid.is_none() {
        run.stopped = true;
    }
    run.pid
}

/// What a helper is let to do and has done with it (agents/authority.rs).
pub(crate) struct Leave {
    /// It was let run unrestricted, by its parent's running so or by the
    /// operator.
    pub(crate) may_run_unrestricted: bool,
    /// The parent under which the operator let it.
    pub(crate) operator_under: Option<String>,
    /// Its turns run held only until Luna can tell whether it still may.
    pub(crate) held_for_now: bool,
    /// What its CLI last said of it: whether it runs so.
    pub(crate) ran_unrestricted: Option<bool>,
    /// It was spawned before Luna asked for leave: held to none.
    pub(crate) from_before: bool,
}

/// The helpers let run unrestricted, those held for now with them.
pub(crate) fn let_unrestricted() -> Vec<String> {
    let may = |e: &Entry| e.spec.unrestricted == Some(true) || e.spec.kept.is_some();
    lock().entries.iter().filter(|(_, e)| may(e)).map(|(id, _)| id.clone()).collect()
}

/// None for what is no background helper.
pub(crate) fn leave_of(id: &str) -> Option<Leave> {
    let r = lock();
    let e = r.entries.get(id)?;
    Some(Leave {
        may_run_unrestricted: e.spec.unrestricted == Some(true) || e.spec.kept.is_some(),
        operator_under: e.spec.kept.as_ref().map_or(&e.spec.operator_under, |kept| &kept.operator_under).clone(),
        held_for_now: e.spec.kept.is_some(),
        ran_unrestricted: e.observed.ran_unrestricted,
        from_before: e.spec.unrestricted.is_none(),
    })
}

/// Has helper `id` start in its CLI's own Auto from its next turn on, passed
/// explicitly, over whatever its spawn or its config said: for good, or with
/// `settings`, the registry's words for that mode, until `let_again`.
pub(crate) fn start_held(id: &str, settings: Option<Value>) -> Option<Provider> {
    let mut r = lock();
    let e = r.entries.get_mut(id)?;
    let s = &mut e.spec;
    let for_now = settings.is_some();
    s.kept = settings.map(|settings| {
        Box::new(KeptMode {
            mode: s.mode.clone(),
            own_mode: s.own_mode,
            approval: s.approval.clone(),
            reviewer: s.reviewer.clone(),
            old_reviewer: Default::default(),
            operator_under: s.operator_under.clone(),
            settings,
        })
    });
    s.unrestricted = Some(false);
    s.operator_under = None;
    s.own_mode = false;
    match s.provider {
        Provider::Claude => s.mode = crate::claude::defaults::LUNA_MODE.into(),
        Provider::Codex => {
            s.mode = crate::codex::defaults::HELPER_SANDBOX.into();
            s.approval = Some(crate::codex::defaults::HELPER_APPROVAL.into());
            s.reviewer = Some(crate::codex::defaults::HELPER_REVIEWER.into());
        }
    }
    e.observed.ran_unrestricted = None;
    let provider = s.provider;
    note(
        e,
        if for_now {
            "runs held for now: its parent has not said yet that it runs unrestricted"
        } else {
            "runs held from here on: its parent does not run unrestricted"
        },
    );
    Some(provider)
}

/// Helper `id`, held for now (`start_held`), may run as it was let to: its
/// mode is back from its next turn on. Returns the registry's words for it.
pub(crate) fn let_again(id: &str) -> Option<Value> {
    let mut r = lock();
    let e = r.entries.get_mut(id)?;
    let kept = *e.spec.kept.take()?;
    let s = &mut e.spec;
    (s.mode, s.own_mode, s.approval) = (kept.mode, kept.own_mode, kept.approval);
    s.reviewer = kept.reviewer;
    (s.unrestricted, s.operator_under) = (Some(true), kept.operator_under);
    // The held turns' word is not this mode's.
    e.observed.ran_unrestricted = None;
    note(e, "runs in its own mode again: its parent runs unrestricted");
    Some(kept.settings)
}

/// The turn of helper `id` running now allows nothing on its own word any
/// more, whatever its CLI says from here on.
pub(crate) fn says_nothing_more(id: &str) {
    if let Some(standing) = lock().entries.get_mut(id).and_then(|e| e.run.as_mut()).and_then(|run| run.standing.take()) {
        standing.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Set the parent for the helper's next turn after a session is deleted.
/// A later pass-up can reach this record first, so keep the newest change.
pub fn set_parent(id: &str, parent: Option<String>, change: u64) {
    let mut r = lock();
    let Registry { entries, parent_changes, .. } = &mut *r;
    let Some(e) = entries.get_mut(id) else { return };
    let last = parent_changes.entry(id.to_string()).or_default();
    if change < *last {
        return;
    }
    *last = change;
    e.spec.parent = parent;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A core asked to leave only if nothing but what helpers' turns left runs
    /// in it closes its registry to turns only if no helper is in one, claimed
    /// or running, as it looks: a turn claimed since the window's hello keeps
    /// it open, and the leave is refused. One closed already stays closed if the
    /// leave is taken back.
    #[test]
    fn a_leave_if_left_only_closes_only_with_no_helper_in_a_turn() {
        let registry = |entries: Vec<(&str, Entry)>, closed| Registry {
            entries: entries.into_iter().map(|(id, e)| (id.to_string(), e)).collect(),
            next_serial: 1,
            asked: HashMap::new(),
            closed,
            parent_changes: HashMap::new(),
            promised: HashMap::new(),
        };
        for provider in [Provider::Claude, Provider::Codex] {
            let left = || {
                let mut e = entry(provider);
                e.left_running = true;
                e
            };
            let mut claimed = entry(provider);
            claim(&mut claimed);
            let mut r = registry(vec![("left", left()), ("claimed-since", claimed)], false);
            assert!(close_in(&mut r).is_none() && !r.closed, "{provider:?}: a claim since the hello keeps it open");
            let mut r = registry(vec![("left", left()), ("idle", entry(provider))], false);
            assert!(close_in(&mut r).is_some_and(|c| c.0) && r.closed, "{provider:?}: closed by this look");
            let mut r = registry(vec![("left", left())], true);
            assert!(close_in(&mut r).is_some_and(|c| !c.0) && r.closed, "{provider:?}: closed already, left so");
        }
    }

    /// What a core says of its helpers to a window (ipc.rs `Welcome`): every
    /// one in a turn or with what its turns left still in its job counts, and of
    /// those, the ones between turns are what is left only. Claude Code's and
    /// Codex's alike.
    #[test]
    fn a_helper_counts_as_left_only_between_turns() {
        for provider in [Provider::Claude, Provider::Codex] {
            let mut turn = entry(provider);
            claim(&mut turn);
            let mut left = entry(provider);
            left.left_running = true;
            let mut both = entry(provider);
            both.left_running = true;
            claim(&mut both);
            let idle = entry(provider);
            assert_eq!(counts_of([&turn, &left, &both, &idle].into_iter()), (3, 1), "{provider:?}");
            assert_eq!(counts_of([&left].into_iter()), (1, 1), "{provider:?}");
            // Asked to leave only so (`close_if_left_only`): not with a turn,
            // claimed or running, whatever else is left.
            assert!(between_turns([&left, &idle].into_iter()), "{provider:?}");
            assert!(!between_turns([&left, &turn].into_iter()), "{provider:?}");
            assert!(!between_turns([&both].into_iter()), "{provider:?}");
        }
    }

    /// A turn's CLI counts as gone on the system's word alone: a pid that runs
    /// nothing, or another process than the one it was. One still running is
    /// not, nor one nothing is known of.
    #[test]
    fn only_the_systems_word_says_a_cli_is_gone() {
        let me = std::process::id();
        let started = crate::procs::started_of(me).expect("its own start");
        assert!(!cli_gone(Some((me, started))), "running");
        assert!(cli_gone(Some((me, started + 1))), "the pid another's");
        assert!(cli_gone(Some((0x3fff_fffc, started))), "no process of the pid");
        assert!(!cli_gone(None), "nothing known");
    }

    #[test]
    fn a_batch_on_its_way_is_kept_if_the_core_stops_it_and_goes_if_a_kill_does() {
        let mut e = entry(Provider::Codex);
        e.run = Some(Run::claimed(None, 0));
        e.in_flight = vec!["flying".into()];
        e.queue = vec!["behind it".into()];
        stop_for_luna(&mut e);
        assert_eq!(e.undelivered, ["flying", "behind it"]);
        assert!(e.in_flight.is_empty());

        let mut e = entry(Provider::Codex);
        e.in_flight = vec!["flying".into()];
        stop(&mut e);
        assert!(e.in_flight.is_empty() && e.undelivered.is_empty());
    }

    /// `stop_all` lets every job go, for a core that leaves. A core that stays
    /// on after a shutdown taken back ties them again, or its death later would
    /// leave the helpers' processes running on unowned, and the next core,
    /// trusting the tie it saved, would start a second turn beside them.
    #[cfg(windows)]
    #[test]
    fn reopening_ties_the_helpers_jobs_to_the_core_again() {
        use crate::procs::testkit::{ended_within, idler, job_of};
        let mut child = idler(30);
        let job = job_of(&child);
        assert!(crate::procs::tie(&job, "reopen-tie"));
        crate::procs::let_go(&job);
        assert_eq!(retie(&[("reopen-tie".to_string(), job.clone())]), [("reopen-tie".to_string(), true)]);
        let job = std::sync::Arc::try_unwrap(job).ok().expect("the one handle left");
        crate::procs::close_as_in_a_death(job);
        assert!(ended_within(&mut child, 3000), "tied again, the job ends what is in it when the core dies");
    }

    /// What `taken_up` does for a new core, done here for the same one: a turn this
    /// core stopped is over, so the helper may resume; the prompt of one with no
    /// conversation yet is what it is owed first; a doubt an older core left stands.
    /// On entries of its own: the registry is every test's.
    #[test]
    fn a_helper_this_core_stopped_may_resume_once_the_core_stays_on() {
        // Stopped as `stop_all` stops a turn; the process is reaped by its thread
        // before the fate of the shutdown is known, which none ran here to do.
        let stopped = |mut e: Entry| {
            stop_for_luna(&mut e);
            e.run = None;
            settle_stopped(&mut e, &|_| None);
            e
        };
        for provider in [Provider::Claude, Provider::Codex] {
            let mut e = entry(provider);
            e.session = Some("sid".into());
            e.run = Some(Run::claimed(None, 0));
            e.queue = vec!["behind it".into()];
            let e = stopped(e);
            assert!(e.cut_short && e.resumable && !e.unsure, "{}", provider.as_str());
            assert_eq!(e.undelivered, ["behind it"], "{}", provider.as_str());
        }
        let mut e = entry(Provider::Claude);
        e.run = Some(Run::claimed(None, 0));
        e.opening = Some("the prompt".into());
        e.opening_id = Some("line-1".into());
        let e = stopped(e);
        assert!(e.resumable && e.opening.is_none());
        assert_eq!(e.undelivered, ["the prompt"]);
        let mut e = taken_up(with_lines(false));
        settle_stopped(&mut e, &|_| None);
        assert!(e.cut_short && !e.resumable && e.unsure, "nothing says the older core's turn ended");
    }

    /// What a stopped Claude Code turn had on stdin goes by the conversation
    /// before the helper resumes, as it does for a new core: in it, the model has
    /// it and it is not sent again; not in it, with the turn over, it never got
    /// there; unreadable, its sender decides. Codex has no lines to settle.
    #[test]
    fn what_a_stopped_turn_had_on_stdin_is_settled_against_the_conversation_before_it_resumes() {
        let mut e = entry(Provider::Claude);
        e.session = Some("sid".into());
        e.run = Some(Run::claimed(None, 0));
        e.fed = vec![pending("told", "went in"), pending("missed", "not taken in")];
        e.queue = vec!["behind it".into()];
        stop_for_luna(&mut e);
        e.run = None;
        settle_stopped(&mut e, &|line| Some(line == "told"));
        assert_eq!(e.undelivered, ["not taken in", "behind it"], "the one the model has is off the books");
        assert!(e.undelivered.iter().all(|q| !q.maybe_reached && q.line.is_none()), "the turn is over: what is not there never got there");

        let mut e = entry(Provider::Claude);
        e.session = Some("sid".into());
        e.run = Some(Run::claimed(None, 0));
        e.fed = vec![pending("a", "joined")];
        stop_for_luna(&mut e);
        e.run = None;
        settle_stopped(&mut e, &|_| None);
        assert!(e.resumable && e.undelivered[0].maybe_reached, "unreadable: withheld, its sender's to decide");

        let mut e = entry(Provider::Codex);
        e.session = Some("thread".into());
        e.run = Some(Run::claimed(None, 0));
        e.in_flight = vec![pending("c", "flying")];
        stop_for_luna(&mut e);
        e.run = None;
        settle_stopped(&mut e, &|_| panic!("Codex has no such lines"));
        assert_eq!(e.undelivered, ["flying"]);
        assert!(!e.undelivered[0].maybe_reached);
    }

    /// A core that leaves records, for a turn it stopped whose end its reader
    /// has not recorded within the wait, the background subagents known not
    /// done as lost to Luna's stop, at the turn the next core counts; a turn
    /// whose reader got there first, or another helper's, is left alone.
    #[test]
    fn a_turn_stopped_as_the_core_leaves_keeps_its_unfinished_subagents() {
        let (id, other) = ("unrecorded", "unrecorded-other");
        let slice = format!("Implement slice {}", crate::secret::random_hex(6));
        for h in [id, other] {
            lock().entries.insert(h.into(), entry(Provider::Claude));
            lock().entries.get_mut(h).unwrap().run = Some(Run::claimed(None, 0));
            let started = serde_json::json!({ "type": "system", "subtype": "task_started", "task_id": "t1", "run_id": "r1",
                "description": slice, "is_backgrounded": true, "task_type": "local_agent" });
            claude_event_for_test(h, &started);
        }
        let at = std::time::Instant::now();
        keep_unrecorded_ends(&[id.to_string()], std::time::Duration::from_millis(200));
        assert!(at.elapsed() >= std::time::Duration::from_millis(200), "waited for its reader");
        let losses = |h: &str| lock().entries[h].observed.losses.clone();
        assert_eq!(losses(id).len(), 1);
        assert_eq!((losses(id)[0].turn, losses(id)[0].by, losses(id)[0].names.clone()), (1, Some(LostBy::Stopped), vec![slice.clone()]));
        assert_eq!(crate::agents::test_support::logged(&slice), Vec::<String>::new(), "the log counts them");
        assert!(losses(other).is_empty(), "not one this core stopped");
        // Its reader, late: the same turn, named once.
        turn_over(id, None);
        assert_eq!(losses(id).iter().map(|l| l.names.len()).collect::<Vec<_>>(), [1]);
        for h in [id, other] {
            lock().entries.remove(h);
        }
    }
}
