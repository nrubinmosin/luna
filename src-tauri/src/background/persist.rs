//! Helpers across cores: what is written to `<data>/helpers.json`, read back by the
//! next core and taken up again.

use super::*;

/// How often the helpers are written out, when they have changed.
const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// A helper as `<data>/helpers.json` keeps it, for the core started after
/// this one: between turns a helper is nothing but this and its
/// conversation, which the CLI keeps on disk. What it was told and said is
/// not here, only where to find it.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Saved {
    #[cfg(target_os = "linux")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) container_start: Option<String>,
    pub(super) id: String,
    pub(super) spec: Spec,
    pub(super) started_ms: u64,
    pub(super) session: Option<String>,
    pub(super) cwd: Option<String>,
    pub(super) turns_ended: u32,
    /// A turn ran as this was written: should the core go before the next
    /// write, it went mid-turn and stopped it.
    pub(super) running: bool,
    /// Text was queued behind that turn, which goes with it.
    pub(super) queued: bool,
    /// That text, word for word, for its sender to send again (a file an
    /// older core left has only `queued`).
    #[serde(default, deserialize_with = "read_saved_queue")]
    pub(super) queue: Option<Vec<Queued>>,
    /// See `Entry::in_flight`.
    #[serde(default, deserialize_with = "read_queue")]
    pub(super) in_flight: Vec<Queued>,
    /// See `Entry::fed`.
    #[serde(default, deserialize_with = "read_queue", skip_serializing_if = "Vec::is_empty")]
    pub(super) fed: Vec<Queued>,
    /// See `Entry::undelivered`.
    #[serde(default, deserialize_with = "read_queue")]
    pub(super) undelivered: Vec<Queued>,
    /// See `Entry::tied`.
    #[serde(default)]
    pub(super) tied: bool,
    /// See `Entry::left_seen_out`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) left_seen_out: bool,
    #[cfg(windows)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) kept_job: Option<crate::procs::KeptJob>,
    #[cfg(windows)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) prior_keepers: Vec<crate::procs::KeptJob>,
    /// The Windows boot and logon this snapshot describes, including an incomplete
    /// handoff for which there is no receipt yet.
    #[cfg(windows)]
    #[serde(flatten)]
    pub(super) job_session: crate::procs::JobSession,
    /// Parent walks still owed when a Windows job is reopened.
    #[cfg(windows)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) outside: Vec<(u32, u64)>,
    /// See `Entry::unsure`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) unsure: bool,
    /// See `Entry::cli`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) cli: Option<(u32, u64)>,
    /// That process is seen gone as this core takes the helper up (`restore`):
    /// its turn is over, whatever its tie did. Not saved.
    #[serde(skip)]
    pub(super) cli_gone: bool,
    /// See `Entry::opening`: written only while no turn has named the
    /// conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) opening: Option<String>,
    /// See `Entry::opening_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) opening_id: Option<String>,
    /// See `Entry::promoting`, since when: an opening the window had not settled
    /// as the core went. The next core holds the helper as this one did, with no
    /// turn starting or resuming, until the window says how its row came out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) promoting_since: Option<u64>,
    pub(super) cut_short: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) interruption_warned: bool,
    pub(super) ties: crate::agents::Ties,
    #[serde(default)]
    pub(super) observed: Observed,
    /// A lead's handoff a 0.19 core had under way (ADR-0030 removed it): read
    /// only to take the lead back to its conversation (`retire_handoff`),
    /// never written.
    #[serde(default, rename = "switch", skip_serializing)]
    pub(super) retired_switch: Option<RetiredSwitch>,
    /// Written by a core with no handoff (0.20 on): nothing in it is 0.19's
    /// handoff's to sort out (`retire_handoff`).
    #[serde(default)]
    pub(super) no_handoff: bool,
}

// A missing queue is the legacy format that recorded only whether text was queued.
fn read_saved_queue<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<Queued>>, D::Error> {
    read_queue(d).map(Some)
}

/// Drops marked context alarms saved with a notice by an earlier core.
fn read_queue<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Queued>, D::Error> {
    #[derive(Deserialize)]
    struct OldMark {
        line: String,
    }

    #[derive(Deserialize)]
    struct SavedText {
        #[serde(flatten)]
        queued: Queued,
        #[serde(default)]
        budget: Vec<OldMark>,
    }

    Ok(Vec::<SavedText>::deserialize(d)?
        .into_iter()
        .filter_map(|SavedText { mut queued, budget }| {
            if !budget.is_empty() {
                for mark in budget {
                    queued.text = queued.text.replace(&mark.line, "");
                }
                let text = queued.text.trim_end();
                if text.is_empty() || text == crate::agents::NOTICE_TAG {
                    return None;
                }
                queued.text.truncate(text.len());
            }
            Some(queued)
        })
        .collect())
}

/// What `retire_handoff` needs of 0.19's `LeadSwitch`: the conversation the
/// lead was leaving, and the id of the opening queued for the fresh one.
#[derive(Deserialize, Debug, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub(super) struct RetiredSwitch {
    #[serde(default)]
    pub(super) before: Option<String>,
    #[serde(default)]
    pub(super) opening_id: Option<String>,
}

/// A helper as 0.19 saved it goes on where it was, with nothing of the
/// handoff left (ADR-0030). Once 0.19 had let go of its conversation for the
/// fresh one (`switch.before` holding it, no `session` named yet), that
/// conversation is its own again, and the fresh one's opening, the one the
/// switch names (`openingId`), is dropped. Luna's own lines about the handoff
/// queued for it (an ask, a failure, as 0.19 wrote them) are dropped, and the
/// line a notice to it said of leads below it that handed off is taken out of
/// that notice: they point at a tool and a document there no longer are. A
/// file this core wrote (`no_handoff`) is left as it is.
fn retire_handoff(s: &mut Saved) {
    let switch = s.retired_switch.take();
    let opening = switch.as_ref().and_then(|w| w.opening_id.clone());
    if s.session.is_none() {
        s.session = switch.and_then(|w| w.before);
    }
    let legacy = !s.no_handoff;
    for store in s.queue.iter_mut().chain([&mut s.in_flight, &mut s.fed, &mut s.undelivered]) {
        store.retain_mut(|q| {
            if opening.as_deref() == Some(q.id.as_str()) {
                return false;
            }
            if !legacy || q.from.is_some() {
                return true;
            }
            if crate::agents::of_retired_handoff(&q.text) {
                return false;
            }
            match crate::agents::without_handed_off(&q.text) {
                Some(kept) => {
                    q.text = kept;
                    true
                }
                None => false,
            }
        });
    }
}

fn saved_file() -> std::path::PathBuf {
    crate::paths::data_dir().join("helpers.json")
}

/// Set once `restore` has read the file: before it, an empty registry is
/// not to be written over what the last core left.
static RESTORED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Writes the helpers out if they changed since the last write: every
/// SAVE_EVERY, and at once on what a core killed now must not undo (a spawn, a
/// delete, a question asked, a stop). Not to be called with the registry's lock or the
/// agent layer's held.
pub fn save() {
    #[cfg(test)]
    SAVES.set(SAVES.get() + 1);
    save_helpers();
}

#[cfg(test)]
thread_local! {
    /// How many saves this test's thread asked for.
    static SAVES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn saves_for_test() -> u32 {
    SAVES.get()
}

/// Whether the next core can read this snapshot as saved.
pub(super) fn save_helpers() -> bool {
    save_with(|_| {})
}

#[derive(Default)]
struct SavedState {
    bytes: Vec<u8>,
    #[cfg(windows)]
    retired: Vec<crate::procs::KeptJob>,
}

impl SavedState {
    /// Unlink receipts only after a snapshot no longer names them. Keep the
    /// pending work if writing that snapshot fails.
    fn publish(&mut self, bytes: Vec<u8>, write: impl FnOnce(&[u8]) -> std::io::Result<()>) -> std::io::Result<()> {
        if self.bytes != bytes {
            write(&bytes)?;
            self.bytes = bytes;
        }
        #[cfg(windows)]
        self.retired.drain(..).for_each(crate::procs::KeptJob::discard);
        Ok(())
    }
}

fn save_with(update: impl FnOnce(&mut SavedState)) -> bool {
    use std::sync::atomic::Ordering;
    static LAST: std::sync::LazyLock<Mutex<SavedState>> = std::sync::LazyLock::new(|| Mutex::new(SavedState::default()));
    // Held from before the reading: a save that read the registry ahead of a
    // delete and wrote behind that delete's own save would bring the helper
    // back, for a core killed before the next one.
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    update(&mut last);
    if !RESTORED.load(Ordering::SeqCst) {
        return false;
    }
    // The chats' ties go by the same beat, in a file of their own.
    crate::agents::save_chats();
    let Ok(bytes) = serde_json::to_vec_pretty(&snapshot()) else { return false };
    let path = saved_file();
    match last.publish(bytes, |bytes| crate::secret::write_private_synced(&path, bytes)) {
        Ok(()) => true,
        Err(e) => {
            crate::log::warn("background", &format!("could not save the helpers to {}: {e}", path.display()));
            false
        }
    }
}

/// The registry as `helpers.json` keeps it.
pub(super) fn snapshot() -> Vec<Saved> {
    #[cfg(windows)]
    let job_session = crate::procs::JobSession::current();
    let mut saved: Vec<Saved> = lock()
        .entries
        .iter()
        .map(|(id, e)| {
            snapshot_entry(
                id,
                e,
                #[cfg(windows)]
                job_session,
            )
        })
        .collect();
    // The agent layer's lock after this one is let go: it is the one taken
    // first where both are held. Every helper's ties in one hold of it.
    let ids: Vec<&str> = saved.iter().map(|s| s.id.as_str()).collect();
    let ties = crate::agents::ties_of_each(&ids);
    for (s, ties) in saved.iter_mut().zip(ties) {
        s.ties = ties.unwrap_or_default();
    }
    saved.sort_by_key(|s| s.started_ms);
    saved
}

fn snapshot_entry(id: &str, e: &Entry, #[cfg(windows)] job_session: crate::procs::JobSession) -> Saved {
    Saved {
        #[cfg(target_os = "linux")]
        container_start: crate::core_volume::root().and_then(|_| crate::keeper::container_start()),
        id: id.to_owned(),
        spec: e.spec.clone(),
        started_ms: e.started_ms,
        session: e.session.clone(),
        cwd: e.cwd.clone(),
        turns_ended: e.turns_ended,
        running: e.run.is_some(),
        queued: !e.queue.is_empty(),
        queue: Some(e.queue.clone()),
        in_flight: e.in_flight.clone(),
        fed: e.fed.clone(),
        undelivered: e.undelivered.clone(),
        tied: e.tied,
        left_seen_out: saved_left_seen_out(e),
        #[cfg(windows)]
        kept_job: e.kept_job.as_ref().map(|keeper| keeper.receipt.clone()),
        #[cfg(windows)]
        prior_keepers: e.prior_keepers.iter().map(|keeper| keeper.receipt.clone()).collect(),
        #[cfg(windows)]
        job_session,
        #[cfg(windows)]
        outside: e.outside.clone(),
        unsure: e.unsure,
        cli: e.cli,
        cli_gone: false,
        opening: e.opening.clone().filter(|_| e.session.is_none()),
        opening_id: e.opening_id.clone().filter(|_| e.session.is_none()),
        promoting_since: e.promoting.then_some(e.promoting_since),
        cut_short: e.cut_short,
        interruption_warned: e.interruption_warned,
        observed: e.observed.clone(),
        ties: Default::default(),
        retired_switch: None,
        no_handoff: true,
    }
}

fn saved_left_seen_out(e: &Entry) -> bool {
    // A helper for which adoption never succeeded has no job to recover.
    // Its pending parent walks account for that work independently.
    #[cfg(windows)]
    if e.job.is_none() && !e.left_unlisted && !e.has_keeper() {
        return true;
    }
    e.left_seen_out
}

#[cfg(target_os = "linux")]
mod recovery;
#[cfg(target_os = "linux")]
pub(crate) use recovery::{blocks_guest_account, retire_guest, Retired};

/// Takes up the helpers the last core left, and keeps them saved from here
/// on. A turn that core was in the middle of is over, stopped with it; the
/// caller owed its answer is told so, and given back what was queued behind
/// it. One spawned with `resumeOnRestart` goes on by itself (`resume_stopped`).
/// One stopped before any turn named its conversation is taken up all the
/// same: its next turn starts one, and what it was started on goes back to the
/// caller with the rest, or to that next turn if it resumes by itself.
pub fn restore(#[cfg(target_os = "linux")] mut retired: Option<Retired>) {
    let read = || -> Vec<Saved> {
        match std::fs::read(saved_file()) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                crate::log::warn("background", &format!("could not read helpers.json: {e}"));
                Vec::new()
            }),
            Err(_) => Vec::new(),
        }
    };
    #[cfg(target_os = "linux")]
    let saved = retired.as_mut().map(|r| std::mem::take(&mut r.saved)).unwrap_or_else(read);
    #[cfg(not(target_os = "linux"))]
    let saved = read();
    let restored = !saved.is_empty();
    let mut back = Vec::new();
    #[cfg(windows)]
    let mut picked_up = Vec::new();
    #[cfg(windows)]
    let job_session = crate::procs::JobSession::current();
    #[cfg(target_os = "linux")]
    let last_ties = retired.map(|r| r.ties).unwrap_or_else(crate::procs::end_last_ties);
    #[cfg(not(target_os = "linux"))]
    let last_ties = crate::procs::end_last_ties();
    for mut s in saved {
        #[cfg(windows)]
        picked_up.extend(settle_previous_session(&mut s, job_session));
        s.tied = s.tied && last_ties.held(&s.id);
        // Whether its turn ended is separate from the job's listing: the
        // turn's own CLI, gone, says its turn is over.
        s.cli_gone |= cli_gone(s.cli);
        s.unsure = s.unsure && !last_ties.confirmed(&s.id) && !s.cli_gone;
        let (account, session) = (s.spec.account_path.clone(), s.session.clone());
        settle_lines(&mut s, &|line| {
            let path = crate::claude::session::find_transcript(&account, session.as_deref()?)?;
            crate::claude::session::took_line(&path, line)
        });
        if s.spec.provider == Provider::Codex {
            let arrived = codex_sent(&account, session.as_deref());
            settle_sent([&mut s.in_flight, &mut s.fed, &mut s.undelivered], &|line| arrived.contains(line));
        }
        let ties = std::mem::take(&mut s.ties);
        // The agent layer's record of whose it is (`Known::parent`) is the one.
        s.spec.parent = ties.parent.clone();
        let token = crate::agents::tie_back(&s.id, s.spec.provider, &s.spec.folder, &s.spec.account_path, ties);
        let (id, seen_out) = (s.id.clone(), s.tied || s.left_seen_out);
        let mut e = taken_up(s);
        e.spec.token = token;
        seen_when_taken_up(&mut e, seen_out);
        #[cfg(windows)]
        {
            picked_up.extend(finish_job_handoff(&id, &mut e));
            if let Some(job) = e.job.as_deref() {
                let read = e.work.helper(job);
                note_left(&mut e, read);
            }
        }
        let stopped = e.cut_short;
        lock().entries.insert(id.clone(), e);
        if !stopped {
            keep_for_deleted(&id);
            back.push(crate::agents::label(&id));
        } else if !crate::agents::resumes_on_restart(&id) {
            warn_interrupted(&id, "automatic resume is off");
        }
    }
    RESTORED.store(true, std::sync::atomic::Ordering::SeqCst);
    if !back.is_empty() {
        crate::log::info("background", &format!("took up {} helper(s) the last core left: {}", back.len(), back.join(", ")));
    }
    if restored {
        changed();
    }
    #[cfg(windows)]
    save_and_discard(picked_up);
    #[cfg(not(windows))]
    save();
    let _ = std::thread::Builder::new().name("luna-bg-save".into()).spawn(|| loop {
        std::thread::sleep(SAVE_EVERY);
        save();
    });
}

#[cfg(windows)]
fn settle_previous_session(s: &mut Saved, current: crate::procs::JobSession) -> Vec<crate::procs::KeptJob> {
    if !s.job_session.ended_before(current) {
        return Vec::new();
    }
    s.left_seen_out = true;
    s.outside.clear();
    s.cli_gone = true;
    s.prior_keepers.extend(s.kept_job.take());
    std::mem::take(&mut s.prior_keepers)
}

#[cfg(windows)]
pub(super) fn save_and_discard(receipts: Vec<crate::procs::KeptJob>) {
    save_with(|saved| saved.retired.extend(receipts));
}

#[cfg(windows)]
fn poll_keeper(
    id: &str,
    e: &mut Entry,
    mut keeper: JobHandoff,
    newest: bool,
    retired: &mut Vec<crate::procs::KeptJob>,
) -> Option<JobHandoff> {
    use crate::procs::Pickup;
    if keeper.release.is_none() {
        match keeper.receipt.pickup() {
            Pickup::Open { job, release } => {
                if e.job.is_none() {
                    e.job = Some(std::sync::Arc::new(job));
                } else {
                    job.close_handle();
                }
                keeper.release = Some(release);
            }
            Pickup::Empty => {
                // An earlier keeper may have seen zero before subsequent
                // turns joined. Only the latest receipt can prove emptiness.
                if newest && e.job.is_none() {
                    seen_when_taken_up(e, true);
                }
            }
            Pickup::Unknown { keeper_alive: true } => return Some(keeper),
            Pickup::Unknown { keeper_alive: false } => {
                if newest && e.job.is_none() {
                    crate::log::warn("background", &format!("{id}: could not reopen its job from the last core"));
                }
            }
        }
    }
    if keeper.release.as_ref().is_some_and(|release| !release.finished()) {
        return Some(keeper);
    }
    retired.push(keeper.receipt);
    None
}

/// A later shutdown can start a new keeper before one already signaled
/// exits. Keep every outstanding receipt until its keeper is done.
#[cfg(windows)]
pub(super) fn finish_job_handoff(id: &str, e: &mut Entry) -> Vec<crate::procs::KeptJob> {
    let mut retired = Vec::new();
    if !e.has_keeper() {
        return retired;
    }
    e.kept_job = e.kept_job.take().and_then(|keeper| poll_keeper(id, e, keeper, true, &mut retired));
    e.prior_keepers =
        std::mem::take(&mut e.prior_keepers).into_iter().filter_map(|keeper| poll_keeper(id, e, keeper, false, &mut retired)).collect();
    if !e.has_keeper() {
        e.tied = e.job.as_deref().is_some_and(|job| crate::procs::tie(job, id)) && e.outside.is_empty();
    }
    retired
}

/// The helpers a core took up stopped mid-turn that were spawned with
/// `resumeOnRestart`: each starts its next turn by itself. Off this thread,
/// and only once the hub listens: a turn's MCP config names its port. One let
/// run unrestricted whose parent has yet to say that it does waits for that,
/// at most `PARENT_WAIT`. With the settings never read they wait on
/// (`hold_resumes`), and the first good read calls this again. How many it set
/// going.
pub fn resume_stopped() -> usize {
    let ids = hold_resumes();
    if ids.is_empty() || crate::settings::unread().is_some() {
        return 0;
    }
    let going = ids.len();
    let pending = ids.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("luna-bg-resume".into())
        .spawn(move || resume_each(pending, PARENT_WAIT, std::time::Duration::from_millis(500), resume))
    {
        for id in ids {
            set_resume_waits(&id, false);
            warn_interrupted(&id, &format!("could not start automatic resume: {e}"));
        }
        save();
        return 0;
    }
    going
}

/// Marks the helpers `resume_stopped` starts again as about to go on, and
/// names them: a notice of a turn cut short is not to go out for one of them.
/// What stopped with no turn to come is said in the log.
pub fn hold_resumes() -> Vec<String> {
    let candidates: Vec<_> = lock()
        .entries
        .iter()
        .filter(|(_, e)| e.cut_short && e.run.is_none())
        .map(|(id, e)| {
            #[cfg(target_os = "linux")]
            let blocked = blocks_guest_account(&e.spec.account_path);
            #[cfg(not(target_os = "linux"))]
            let blocked = false;
            (id.clone(), e.resumable, blocked)
        })
        .collect();
    let mut ids = Vec::new();
    let mut warned = false;
    for (id, resumable, blocked) in candidates {
        #[cfg(test)]
        if !crate::agents::sweep_includes(&id) {
            continue;
        }
        if !crate::agents::resumes_on_restart(&id) {
            warned |= warn_interrupted(&id, "automatic resume is off");
        } else if blocked || !resumable {
            warned |= warn_interrupted(&id, "a previous helper exit is unconfirmed");
        } else {
            ids.push(id);
        }
    }
    if warned {
        save();
    }
    ids.retain(|id| set_resume_waits(id, true));
    ids
}

/// How long an automatic resume waits for the parents of an unrestricted helper
/// to say which mode they run in: the window starts its chats' sessions over
/// within seconds of a new core. After it the turn runs held.
const PARENT_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Resumes each of `pending` as soon as Luna can tell which mode it may run in,
/// looking every `look`, and those left after `bound` as they are. A test
/// gives a `resume` of its own.
fn resume_each(mut pending: Vec<String>, bound: std::time::Duration, look: std::time::Duration, resume: impl Fn(&str)) {
    let until = std::time::Instant::now() + bound;
    loop {
        let over = std::time::Instant::now() >= until;
        let (waits, ready): (Vec<_>, Vec<_>) =
            pending.into_iter().partition(|id| !over && crate::agents::authority::not_known_yet(id) && set_resume_waits(id, true));
        for id in ready {
            resume(&id);
            // After it, as a resume that starts nothing leaves its senders to
            // be told.
            set_resume_waits(&id, false);
        }
        if waits.is_empty() {
            return;
        }
        pending = waits;
        std::thread::sleep(look);
    }
}

/// Marks it as `resume_waits`, or not. Whether its turn is still to go on: one
/// sent something meanwhile runs already.
fn set_resume_waits(id: &str, waits: bool) -> bool {
    let mut r = lock();
    let Some(e) = r.entries.get_mut(id) else { return false };
    e.resume_waits = waits && e.cut_short && e.run.is_none();
    e.resume_waits
}

/// Whether its turn, stopped by the core going, is about to go on by itself.
pub(crate) fn resume_waits(id: &str) -> bool {
    lock().entries.get(id).is_some_and(|e| e.resume_waits && e.cut_short && e.run.is_none())
}

fn mark_interruption(entry: &mut Entry) -> bool {
    entry.cut_short && entry.run.is_none() && !std::mem::replace(&mut entry.interruption_warned, true)
}

#[test]
fn an_interrupted_helper_warns_once_across_restores_until_another_turn() {
    let mut entry = taken_up(with_lines(true));
    assert!(mark_interruption(&mut entry));
    assert!(!mark_interruption(&mut entry));
    let saved = snapshot_entry(
        "helper",
        &entry,
        #[cfg(windows)]
        crate::procs::JobSession::current(),
    );
    let bytes = serde_json::to_vec(&saved).unwrap();
    assert!(!mark_interruption(&mut taken_up(serde_json::from_slice(&bytes).unwrap())));
    let mut saved: Saved = serde_json::from_slice(&bytes).unwrap();
    saved.running = true;
    assert!(mark_interruption(&mut taken_up(saved)));
    entry.cut_short = false;
    assert!(!mark_interruption(&mut entry));
}

pub(super) fn warn_interrupted(id: &str, why: &str) -> bool {
    if lock().entries.get_mut(id).is_some_and(mark_interruption) {
        crate::log::warn("background", &format!("{}: stopped mid-turn and did not resume: {why}", crate::agents::label(id)));
        keep_for_deleted(id);
        true
    } else {
        false
    }
}

/// Starts the turn that carries on from one a core's going stopped. Its
/// callers are owed the end of that turn, and told it is running. One that
/// cannot start ends as `run_turn` records it and leaves the helper cut short
/// with its text kept: the caller's notice is then the one for a helper that
/// did not go on. With the settings never read it is not tried, which would
/// count as a turn that failed: `resume_stopped` comes back to it.
pub(super) fn resume(id: &str) {
    if crate::settings::unread().is_some() {
        return;
    }
    let reserved = {
        let mut r = lock();
        // A turn like any: with no place free on its line it waits for one
        // (places.rs), the cap read as the settings say now.
        let room = room_for_turn(&r, id, false);
        let Some(e) = r.entries.get_mut(id) else { return };
        // Something got there first. No conversation to go on with and no
        // words of its first turn (a file from an older core): nothing to run.
        let unnamed = e.session.is_none();
        // What may have reached it stays with its sender to decide on.
        let (doubtful, sure): (Vec<Queued>, Vec<Queued>) = std::mem::take(&mut e.undelivered).into_iter().partition(|q| q.maybe_reached);
        // Or a turn it was sent meanwhile has gone on already, and been told.
        // Or it is being opened as a chat, which takes the conversation up.
        if e.run.is_some() || e.held_back() || !e.cut_short || !e.resumable {
            e.undelivered = [sure, doubtful].concat();
            return;
        }
        if unnamed && sure.is_empty() {
            e.undelivered = [sure, doubtful].concat();
            drop(r);
            warn_interrupted(id, "there is no saved conversation or opening message");
            save();
            return;
        }
        if !room {
            e.undelivered = [sure, doubtful].concat();
            wait_for_place(e);
            return;
        }
        claim(e);
        // This batch only: whatever is put by after this goes on being kept.
        e.in_flight = sure;
        e.undelivered = doubtful;
        stamp(&mut e.in_flight);
        // Never started, it is started now, on what it was given as it was.
        reservation_of(e, Some(unnamed))
    };
    // Its senders asked again, as for any batch (`settle_batch`).
    let Some(Batch { text, turns_ended: count, carried }) = settle_batch(id, reserved) else {
        warn_interrupted(id, "the resume batch could not start");
        save();
        return;
    };
    save();
    crate::agents::resumed(id, count);
    match run_turn(id, &text) {
        Ok(()) => {
            let resumed = lock().entries.get_mut(id).is_some_and(|e| {
                if e.cut_short {
                    return false;
                }
                note(e, "resumed by itself after a core stopped its turn");
                true
            });
            if resumed {
                crate::log::info(
                    "background",
                    &format!(
                        "{}: resumed by itself after a core stopped its turn, {carried} undelivered message(s) with it",
                        crate::agents::label(id)
                    ),
                );
            }
        }
        Err(why) => {
            warn_interrupted(id, &why);
            save();
        }
    }
    changed();
}

/// What a resumed helper is told: why its turn stopped, and what was queued
/// for it, word for word, as it would have come.
pub(crate) fn resume_text(queued: &[Queued]) -> String {
    let mut text = format!(
        "{} Luna's core restarted and stopped your last turn before it finished. Carry on where you left off.",
        crate::agents::NOTICE_TAG
    );
    if !queued.is_empty() {
        text.push_str("\n\nThese messages were sent to you while you worked and never reached you, oldest first:");
        for message in queued {
            text.push_str("\n\n");
            text.push_str(&message.text);
        }
    }
    text
}

/// A turn no core stopped ended only if its tie saw to it (`Entry::tied`) or
/// its CLI is seen gone (`Saved::cli_gone`).
fn turn_known_over(s: &Saved) -> bool {
    !s.unsure && (!s.running || s.cut_short || s.tied || s.cli_gone)
}

/// What the last core had on a Claude Code helper's stdin and heard nothing more
/// of, settled by what the conversation holds, before any of it is told of or
/// sent again: `reached` says whether a line is there, None if that cannot be
/// read. In it, the model has it, and it is off the books; not in it, with the
/// turn known to be over, it never got there; otherwise nobody can say, and its
/// sender is told that (`Queued::maybe_reached`) rather than it going out twice.
fn settle_lines(s: &mut Saved, reached: &dyn Fn(&str) -> Option<bool>) {
    if s.spec.provider != Provider::Claude {
        return;
    }
    let over = turn_known_over(s);
    settle_stores([&mut s.in_flight, &mut s.fed, &mut s.undelivered], over, reached);
}

/// `settle_lines` over the stores themselves, for a saved helper and for one of
/// this core's alike. Codex has no such lines: its server's answer to
/// `turn/start` or a steer takes text off the books (appserver.rs), and what
/// a core went before hearing it answered is handed back as undelivered, the
/// model having it or not.
fn settle_stores(stores: [&mut Vec<Queued>; 3], over: bool, reached: &dyn Fn(&str) -> Option<bool>) {
    let mut known: HashMap<String, Option<bool>> = HashMap::new();
    for store in stores {
        store.retain_mut(|q| {
            let Some(line) = q.line.take() else { return true };
            match *known.entry(line).or_insert_with_key(|line| reached(line)) {
                Some(true) => false,
                Some(false) if over => true,
                _ => {
                    q.maybe_reached = true;
                    true
                }
            }
        });
    }
}

/// The ids of the messages a Codex helper's thread holds (codex::session
/// `sent_ids`): none where it has no thread or rollout yet.
pub(super) fn codex_sent(account: &str, thread: Option<&str>) -> std::collections::HashSet<String> {
    thread
        .and_then(|t| crate::codex::session::rollout_of_thread(account, t))
        .map(|p| crate::codex::session::sent_ids(&p))
        .unwrap_or_default()
}

/// What a core gone has left of a Codex helper's texts that went to its server
/// (`Queued::sent`) with no word back that it took them: each in the thread
/// by the id it went as (`arrived` of its `line`) is the model's, off the
/// books; any other is handed back to its sender as one that may not have
/// arrived (`maybe_reached`), never sent again by Luna on its own. Texts only
/// queued are left as they are, to go as today.
pub(super) fn settle_sent(stores: [&mut Vec<Queued>; 3], arrived: &dyn Fn(&str) -> bool) {
    for store in stores {
        store.retain_mut(|q| {
            if !q.sent {
                return true;
            }
            if q.line.as_deref().is_some_and(arrived) {
                return false;
            }
            q.maybe_reached = true;
            true
        });
    }
}

/// What a helper stopped with no conversation yet was started on, as a message,
/// if nothing else holds it. A batch it was started on is kept already, with what
/// is known of its fate, and a second copy of it would go out as new. It goes under
/// the id it had. By its words in a file from before ids.
fn lone_opening(s: &mut Saved, stopped: bool) -> Option<Queued> {
    let text = s.opening.take().filter(|_| stopped && s.session.is_none())?;
    let id = s.opening_id.take();
    let kept = match &id {
        Some(id) => [&s.in_flight, &s.fed, &s.undelivered].iter().any(|store| store.iter().any(|q| q.id == *id)),
        None => !s.in_flight.is_empty() && joined(&s.in_flight) == text,
    };
    if kept {
        return None;
    }
    let mut q = Queued::new(None, text);
    if let Some(id) = id {
        q.id = id;
    }
    // A Codex server may have started a thread on it whose id Luna never
    // saved (an orphan thread): handed back, never started again by itself.
    q.maybe_reached = s.spec.provider == Provider::Codex;
    Some(q)
}

/// `taken_up` for a helper that stays with this core: it stopped the turn itself
/// (`stop_all`) and the process is reaped, so the turn is over and the helper may
/// resume — unless an older core left it in doubt (`unsure`), which only its next
/// turn settles. First what a Claude Code turn had on stdin is settled against
/// the conversation, as `restore` does with `settle_lines`: `reached` says of a
/// line whether the transcript holds it, read off the registry's lock
/// (`stopped_lines`), and what it holds is not sent again. One with no
/// conversation yet is owed its opening prompt first, as `lone_opening` gives it
/// to a new core, unless what was on its way holds it already: in this core every
/// opening has its id (run.rs `note_opening`), and what was on its way is in
/// `undelivered` by now (`stop_for_luna`).
pub(super) fn settle_stopped(e: &mut Entry, reached: &dyn Fn(&str) -> Option<bool>) {
    if e.run.is_some() || !e.cut_short {
        return;
    }
    e.resumable = !e.unsure;
    match e.spec.provider {
        Provider::Claude => settle_stores([&mut e.in_flight, &mut e.fed, &mut e.undelivered], !e.unsure, reached),
        Provider::Codex => settle_sent([&mut e.in_flight, &mut e.fed, &mut e.undelivered], &|line| reached(line) == Some(true)),
    }
    if e.session.is_some() {
        return;
    }
    let Some(text) = e.opening.take() else { return };
    let id = e.opening_id.take();
    let kept = match &id {
        Some(id) => e.undelivered.iter().any(|q| q.id == *id),
        None => e.undelivered.iter().any(|q| q.text == text),
    };
    if !kept {
        let mut q = Queued::new(None, text);
        if let Some(id) = id {
            q.id = id;
        }
        // As `lone_opening`: a Codex opening is handed back, not started again.
        q.maybe_reached = e.spec.provider == Provider::Codex;
        e.undelivered.insert(0, q);
    }
}

/// A saved helper as a registry entry, between turns: a turn that ran went
/// with the old core and counts as ended, and so does the text queued
/// behind it, which never reached the CLI (as `stop` counts them) and is kept
/// for its sender.
/// What its turns left under the last core is in no job this one has: gone
/// with that core's tie, or seen out as it left (`seen_out`), or not known.
/// The initial activity state before any retained job is opened. Known gone,
/// it stays so through later cores until a turn begins (queue.rs `claim`).
pub(super) fn seen_when_taken_up(e: &mut Entry, seen_out: bool) {
    e.left_unlisted = !seen_out && e.turns_ended > 0;
    e.left_seen_out = seen_out;
}

pub(super) fn taken_up(mut s: Saved) -> Entry {
    let queued = s.queued && s.queue.as_ref().is_none_or(|q| !q.is_empty());
    retire_handoff(&mut s);
    s.spec.carry_reviewer();
    let stopped = s.running || s.cut_short;
    let resumable = turn_known_over(&s);
    let first: Vec<Queued> = lone_opening(&mut s, stopped).into_iter().collect();
    let undelivered = [first, s.undelivered, s.in_flight, s.fed, s.queue.unwrap_or_default()].concat();
    let cwd = s.cwd.map(|c| home_of(&s.spec, c));
    let mut e = Entry {
        spec: s.spec,
        started_ms: s.started_ms,
        session: s.session,
        cwd,
        run: None,
        compaction: None,
        properties: None,
        mcp_servers: None,
        effective_mode: None,
        turns_ended: s.turns_ended + u32::from(s.running) + u32::from(queued),
        queue: Vec::new(),
        in_flight: Vec::new(),
        fed: Vec::new(),
        drained: Vec::new(),
        received: Default::default(),
        log: VecDeque::new(),
        held: VecDeque::new(),
        calls: VecDeque::new(),
        error: None,
        cli_error: None,
        cut_short: stopped,
        interruption_warned: s.interruption_warned && !s.running,
        resume_waits: false,
        undelivered,
        tied: false,
        resumable,
        unsure: !resumable,
        cli: s.cli,
        opening: None,
        opening_id: None,
        job: None,
        #[cfg(windows)]
        kept_job: s.kept_job.map(Into::into),
        #[cfg(windows)]
        prior_keepers: s.prior_keepers.into_iter().map(Into::into).collect(),
        left_running: false,
        left_unlisted: false,
        work: Default::default(),
        walks: Default::default(),
        outside_names: Vec::new(),
        #[cfg(not(windows))]
        outside: Vec::new(),
        #[cfg(windows)]
        outside: s.outside,
        left_seen_out: false,
        left: Vec::new(),
        ending_left: false,
        promoting: s.promoting_since.is_some(),
        promoting_since: s.promoting_since.unwrap_or(0),
        promoting_at: promoting_at(s.promoting_since),
        promotion: None,
        called_off: None,
        deleting: false,
        handing: false,
        waits_since: None,
        observed: s.observed,
    };
    take_legacy_stop(&mut e.observed);
    if s.running {
        note(&mut e, "Luna's core went mid-turn and stopped the turn");
        e.error = Some("Luna's core restarted mid-turn and stopped the turn".into());
    }
    if queued {
        note(&mut e, "what was queued behind it never reached it");
    }
    note(&mut e, "taken up by a new core");
    e
}

/// Where a helper works, from a cwd an older core saved after the CLI's shell
/// had moved it: the worktree it went into from the project, else the folder it
/// was sent to if it is in that (a folder of a worktree it was handed included).
/// An opening's start on this core's monotonic clock, from when the last core
/// saved it began on the wall clock: the time since counts on, at most as far as
/// PROMOTE_TIMEOUT_MS, and a clock set back since counts as none.
pub(super) fn promoting_at(since: Option<u64>) -> std::time::Instant {
    let now = std::time::Instant::now();
    let Some(since) = since else { return now };
    let gone = crate::throttle::now_ms().saturating_sub(since).min(PROMOTE_TIMEOUT_MS);
    now.checked_sub(std::time::Duration::from_millis(gone)).unwrap_or(now)
}

pub(super) fn home_of(spec: &Spec, cwd: String) -> String {
    // The saved cwd is what the CLI last said its shell was in: one that is no
    // plain absolute path, or on a share its folder is not on, is not looked
    // at, and the helper is taken back in its folder.
    if !crate::boundary::derived_ok(&cwd, &spec.folder) {
        return spec.folder.clone();
    }
    if let Some((root, _)) = crate::checkout::root_of(&cwd).filter(|_| crate::checkout::project_of(&spec.folder).is_none()) {
        return root;
    }
    let inside = std::path::Path::new(&cwd).ancestors().any(|dir| crate::pty::same_dir(&dir.to_string_lossy(), &spec.folder));
    if inside {
        spec.folder.clone()
    } else {
        cwd
    }
}

/// Whether its last turn was stopped by the core going rather than ended.
pub fn cut_short(id: &str) -> bool {
    lock().entries.get(id).is_some_and(|e| e.cut_short)
}

/// Whether some loss of its background work is still to be told to someone:
/// what the tests look at; a notice asks `untold_losses` for its caller.
#[cfg(test)]
pub fn background_stopped(id: &str) -> bool {
    lock().entries.get(id).is_some_and(|e| e.observed.losses.iter().any(|l| l.owed.iter().any(|c| !l.told.contains(c))))
}

/// The losses of its background work `caller` is to hear of: those it was
/// owed an answer at, not yet told, oldest first.
pub fn untold_losses(id: &str, caller: &str) -> Vec<Loss> {
    let r = lock();
    let Some(e) = r.entries.get(id) else { return Vec::new() };
    e.observed.losses.iter().filter(|l| l.owed.iter().any(|c| c == caller) && !l.told.iter().any(|c| c == caller)).cloned().collect()
}

/// Who still has loss news coming, even after their answers settled.
pub fn loss_recipients() -> Vec<(String, String)> {
    let r = lock();
    let publishing = publishing_requests().lock().unwrap_or_else(|e| e.into_inner());
    let mut pairs = std::collections::HashSet::new();
    for (id, e) in &r.entries {
        let callers = e.observed.losses.iter().flat_map(|l| l.owed.iter().filter(|c| !l.told.contains(c)));
        let senders =
            e.undelivered.iter().filter(|q| !publishing.contains(&q.id)).filter_map(|q| q.from.as_ref().or(e.spec.parent.as_ref()));
        for caller in callers.chain(senders) {
            pairs.insert((caller.clone(), id.clone()));
        }
    }
    pairs.into_iter().collect()
}

/// Whether what `caller` is told of it is to say that background work of its
/// was cut off (`untold_losses`): what the tests look at.
#[cfg(test)]
pub fn background_stopped_for(id: &str, caller: &str) -> bool {
    !untold_losses(id, caller).is_empty()
}

/// Records that the end of turn `turn` cut background work off, `names` the
/// subagents it took, with `callers` (those owed an answer then) to hear of
/// it. Said again of the same turn (the CLI's word on stderr, then the names
/// at its end) it is the same loss, named further. Losses everyone owed has
/// heard of go.
pub(super) fn record_loss(o: &mut Observed, turn: u32, cause: StopCause, by: Option<LostBy>, names: Vec<String>, callers: Vec<String>) {
    o.losses.retain(|l| l.turn == turn || l.owed.iter().any(|c| !l.told.contains(c)));
    let at = match o.losses.iter().position(|l| l.turn == turn) {
        Some(at) => at,
        None => {
            o.losses.push(Loss { turn, cause, by, ..Loss::default() });
            o.losses.len() - 1
        }
    };
    let loss = &mut o.losses[at];
    for name in names {
        if name.is_empty() || !loss.names.contains(&name) {
            loss.names.push(name);
        }
    }
    for c in callers {
        if !loss.owed.contains(&c) {
            loss.owed.push(c);
        }
    }
}

/// Whom the loss at the end of turn `turn` concerns: `callers`, those `id`
/// owed an answer as its CLI said it (agents `callers_owed`).
pub fn stop_owed_to(id: &str, turn: u32, callers: Vec<String>) {
    let mut r = lock();
    let Some(loss) = r.entries.get_mut(id).and_then(|e| e.observed.losses.iter_mut().find(|l| l.turn == turn)) else { return };
    for c in callers {
        if !loss.owed.contains(&c) {
            loss.owed.push(c);
        }
    }
}

/// The losses of `turns` have been said to `caller`, in what settled its
/// debt: not again, by this core or the next (the notifier saves).
/// Returns the turns this marked, for `losses_untold`.
pub fn losses_told(id: &str, caller: &str, turns: &[u32]) -> Vec<u32> {
    let mut r = lock();
    let Some(e) = r.entries.get_mut(id) else { return Vec::new() };
    let mut marked = Vec::new();
    for l in e.observed.losses.iter_mut().filter(|l| turns.contains(&l.turn)) {
        if l.owed.iter().any(|c| c == caller) && !l.told.iter().any(|c| c == caller) {
            l.told.push(caller.to_string());
            marked.push(l.turn);
        }
    }
    marked
}

/// Takes back what `losses_told` marked: the reply that said them to
/// `caller` never reached it. That caller alone, and those losses alone.
pub fn losses_untold(id: &str, caller: &str, turns: &[u32]) {
    let mut r = lock();
    let Some(e) = r.entries.get_mut(id) else { return };
    for l in e.observed.losses.iter_mut().filter(|l| turns.contains(&l.turn)) {
        l.told.retain(|c| c != caller);
    }
}

/// A stop 0.19 saved as one, read back as a loss with no names.
pub(super) fn take_legacy_stop(o: &mut Observed) {
    if std::mem::take(&mut o.background_stopped) && !o.losses.iter().any(|l| l.turn == o.stopped_turn) {
        let loss = Loss {
            turn: o.stopped_turn,
            cause: o.stop_cause,
            by: None,
            names: Vec::new(),
            owed: std::mem::take(&mut o.stop_owed),
            told: std::mem::take(&mut o.stop_told),
        };
        o.losses.push(loss);
    }
}

/// Whether a core's going stopped it before any turn named its conversation:
/// nothing it did can be carried on from.
pub fn never_started(id: &str) -> bool {
    lock().entries.get(id).is_some_and(|e| e.cut_short && e.session.is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_saved_helper_from_another_windows_boot_is_empty_without_a_receipt() {
        use crate::procs::JobSession;
        let mut s = with_lines(false);
        let before = JobSession { boot: Some(0), logon: Some(1) };
        s.job_session = before;
        s.outside.push((42, 1));
        s.unsure = true;
        assert!(settle_previous_session(&mut s, before).is_empty());
        assert!(!s.cli_gone && !s.left_seen_out && !s.outside.is_empty());

        assert!(settle_previous_session(&mut s, JobSession { boot: Some(1), logon: Some(1) }).is_empty());
        assert!(s.cli_gone && s.left_seen_out && s.outside.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn signing_out_empties_the_saved_job_even_without_a_boot_change_or_receipt() {
        use crate::procs::JobSession;
        let mut s = with_lines(false);
        let before = JobSession { boot: Some(42), logon: Some(9) };
        s.job_session = before;
        s.outside.push((123, 1));
        s.unsure = true;
        assert!(settle_previous_session(&mut s, before).is_empty());
        assert!(!s.cli_gone && !s.left_seen_out && !s.outside.is_empty());

        let after = JobSession { logon: Some(10), ..before };
        assert!(settle_previous_session(&mut s, after).is_empty(), "there was no keeper receipt");
        assert!(s.cli_gone && s.left_seen_out && s.outside.is_empty(), "sign-out ends the old user's processes");
    }

    #[cfg(windows)]
    #[test]
    fn a_reopened_windows_job_names_leftovers_and_clears_activity_for_both_providers() {
        use crate::procs::testkit::{idler, Kids};
        use std::time::{Duration, Instant};
        for provider in [Provider::Claude, Provider::Codex] {
            let mut kids = Kids(vec![idler(30), crate::procs::testkit::suspended_gui()]);
            let pid = kids.0[0].id();
            let job = crate::procs::adopt(pid).unwrap();
            assert!(crate::procs::join(&job, kids.0[1].id()));
            let kept = crate::procs::keep_job(&job).unwrap().unwrap();
            drop(job);

            let mut e = entry(provider);
            e.turns_ended = 1;
            seen_when_taken_up(&mut e, false);
            let without_handle = life_of(&e);
            assert!(without_handle.active() && without_handle.background.unlisted, "{provider:?}");
            e.hand_off_job(kept);
            wait_until(|| {
                finish_job_handoff("restored", &mut e).into_iter().for_each(crate::procs::KeptJob::discard);
                !e.has_keeper()
            });
            let read = e.work.helper(e.job.as_deref().unwrap());
            note_left(&mut e, read);

            let with_handle = life_of(&e);
            assert!(with_handle.active() && !with_handle.background.unlisted, "{provider:?}");
            let expected = format!("ping.exe (pid {pid})");
            assert_eq!(with_handle.background.names.len(), 1);
            assert!(with_handle.background.names[0].eq_ignore_ascii_case(&expected));
            kids.0[0].kill().unwrap();
            kids.0[0].wait().unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while life_of(&e).active() && Instant::now() < deadline {
                let read = e.work.helper(e.job.as_deref().unwrap());
                note_left(&mut e, read);
                std::thread::sleep(Duration::from_millis(25));
            }
            assert!(!life_of(&e).active(), "{provider:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn back_to_back_windows_restarts_wait_for_every_keeper_before_recording_a_tie() {
        use crate::procs::testkit::{idler, Kids};
        let kids = Kids(vec![idler(30)]);
        let pid = kids.0[0].id();
        let gate = crate::paths::data_dir().join(format!("keeper-exit-{}", crate::secret::random_hex(16)));
        let job = crate::procs::adopt(pid).unwrap();
        let old = crate::procs::KeptJob::with_exit_gate(&job, &gate);
        drop(job);

        let id = "back-to-back-windows-keepers";
        let mut second = entry(Provider::Claude);
        second.hand_off_job(old.clone());
        assert!(finish_job_handoff(id, &mut second).is_empty());
        assert!(second.kept_job.as_ref().unwrap().release.is_some(), "the second core asked the first keeper to leave");
        let new = crate::procs::keep_job(second.job.as_deref().unwrap()).unwrap().unwrap();
        second.hand_off_job(new.clone());
        let saved = round_trip_entry(id, second);
        assert_eq!(saved.prior_keepers.len(), 1, "the next core gets the first keeper's identity too");

        let mut third = taken_up(saved);
        wait_until(|| {
            finish_job_handoff(id, &mut third).into_iter().for_each(crate::procs::KeptJob::discard);
            third.kept_job.is_none()
        });
        assert!(!new.receipt_exists(), "the latest keeper has already exited");
        assert!(old.receipt_exists() && !third.tied, "the first keeper still pins the job");
        let job = third.job.as_deref().unwrap();
        assert!(crate::procs::left_in(job).unwrap().iter().any(|(p, _)| p.pid == pid));

        std::fs::write(&gate, b"exit").unwrap();
        wait_until(|| {
            finish_job_handoff(id, &mut third).into_iter().for_each(crate::procs::KeptJob::discard);
            third.tied
        });
        assert!(!third.has_keeper() && !old.receipt_exists(), "only now may the successor record the tie");
        std::fs::remove_file(gate).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_helper_that_never_had_a_job_settles_when_its_last_walk_ends() {
        let mut e = entry(Provider::Codex);
        e.turns_ended = 1;
        e.outside.push((42, 1));
        assert!(e.job.is_none() && !e.left_seen_out);
        let mut saved = round_trip_entry("outside-only-windows-helper", e);
        let session = saved.job_session;
        assert!(settle_previous_session(&mut saved, session).is_empty(), "same boot and logon");
        let seen_out = saved.left_seen_out;
        assert!(seen_out, "the snapshot separately records that there is no job to recover");
        let mut restored = taken_up(saved);
        seen_when_taken_up(&mut restored, seen_out);
        assert!(life_of(&restored).active(), "the outstanding walk still counts");
        assert!(see_outside(&mut restored, vec![((42, 1), Some(Vec::new()))]));
        assert!(!restored.left_unlisted && !life_of(&restored).active());
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_helper_save_keeps_receipt_cleanup_for_the_next_success() {
        use crate::procs::testkit::{idler, Kids};
        let kids = Kids(vec![idler(30)]);
        let job = crate::procs::adopt(kids.0[0].id()).unwrap();
        let kept = crate::procs::keep_job(&job).unwrap().unwrap();
        let crate::procs::Pickup::Open { job: copy, release } = kept.pickup() else { panic!("the test keeper must open") };
        copy.close_handle();
        wait_until(|| release.finished());
        let mut state = SavedState { bytes: serde_json::to_vec(&kept).unwrap(), retired: vec![kept.clone()] };

        let fail = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(state.publish(b"[]".to_vec(), |_| Err(fail)).is_err());
        assert_eq!(state.retired.len(), 1);
        assert!(kept.receipt_exists(), "the last written snapshot still names the receipt");

        state
            .publish(b"[]".to_vec(), |bytes| {
                assert_eq!(bytes, b"[]");
                Ok(())
            })
            .unwrap();
        assert!(state.retired.is_empty() && !kept.receipt_exists(), "the successful save drains the pending cleanup");
    }

    #[cfg(windows)]
    fn round_trip_entry(id: &str, e: Entry) -> Saved {
        let saved = snapshot_entry(id, &e, crate::procs::JobSession::current());
        serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap()
    }

    #[cfg(windows)]
    fn wait_until(mut ready: impl FnMut() -> bool) {
        use std::time::{Duration, Instant};
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready() {
            assert!(Instant::now() < deadline, "Windows keeper did not finish");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// A helper as an older core saved it, with the tokens and cost it counted
    /// then: it comes back all the same, with what is still kept.
    #[test]
    fn a_helper_saved_with_what_it_spent_comes_back() {
        let saved = json!([{
            "id": "c1", "spec": serde_json::to_value(&entry(Provider::Claude).spec).unwrap(), "startedMs": 5,
            "session": "sid", "turnsEnded": 3, "running": false, "queued": false, "cutShort": false,
            "ties": serde_json::to_value(crate::agents::Ties::default()).unwrap(),
            "observed": {
                "spend": {
                    "lastTurn": { "input": 2, "output": 4, "cacheRead": 30145, "cacheWrite": 479, "costUsd": 0.00039945 },
                    "session": { "input": 4, "output": 36, "cacheRead": 46707, "cacheWrite": 14062, "costUsd": 0.00329787 }
                },
                "model": "claude-haiku-5-5", "turnEndedMs": 7,
                "unreported": { "input": 0, "output": 9, "cacheRead": 0, "cacheWrite": 0 }, "answered": true
            }
        }]);
        let saved: Vec<Saved> = serde_json::from_value(saved).unwrap();
        let e = taken_up(saved.into_iter().next().unwrap());
        assert_eq!(
            (e.turns_ended, e.observed.model.as_deref(), e.observed.turn_ended_ms, e.observed.answered),
            (3, Some("claude-haiku-5-5"), 7, true)
        );
        assert!(e.observed.losses.is_empty(), "saved before it was kept: nothing stopped");
        let json = serde_json::to_value(&e.observed).unwrap();
        assert!(json.get("spend").is_none() && json.get("unreported").is_none(), "and is written without them");
    }

    /// A stop 0.19 saved, still to be told to one of its callers, comes back
    /// as a loss with no names; and what is written now is no stop to 0.19,
    /// whose `stopCause` knows only `ceiling` and `turnEnd`.
    #[test]
    fn a_stop_saved_by_0_19_comes_back_and_0_19_reads_what_is_saved_now() {
        let mut o: Observed = serde_json::from_value(json!({
            "backgroundStopped": true, "stoppedTurn": 4, "stopOwed": ["a", "b"], "stopTold": ["a"], "stopCause": "turnEnd"
        }))
        .unwrap();
        take_legacy_stop(&mut o);
        assert_eq!(
            o.losses,
            [Loss {
                turn: 4,
                cause: StopCause::TurnEnd,
                by: None,
                names: Vec::new(),
                owed: vec!["a".into(), "b".into()],
                told: vec!["a".into()]
            }]
        );
        o.losses[0].by = Some(LostBy::Stopped);
        let saved = serde_json::to_value(&o).unwrap();
        for old in ["backgroundStopped", "stoppedTurn", "stopOwed", "stopTold", "stopCause"] {
            assert!(saved.get(old).is_none(), "{old}: {saved}");
        }
        let later: Loss = serde_json::from_value(json!({ "turn": 1, "cause": "someday", "by": "otherwise" })).unwrap();
        assert_eq!((later.cause, later.by), (StopCause::Ceiling, Some(LostBy::Exited)), "values a later Luna adds");
    }

    #[test]
    fn a_helper_saved_mid_turn_comes_back_between_turns_with_that_turn_ended() {
        let mut spec = entry(Provider::Claude).spec;
        spec.token = Some("secret".into());
        let json = serde_json::to_value(&spec).unwrap();
        assert!(json.get("token").is_none(), "a token is never saved");
        let saved = |running, queued| Saved {
            #[cfg(target_os = "linux")]
            container_start: None,
            id: "c1".into(),
            spec: serde_json::from_value(json.clone()).unwrap(),
            started_ms: 5,
            session: Some("sid".into()),
            cwd: None,
            turns_ended: 3,
            running,
            queued,
            queue: Some(if queued { vec!["first".into(), "second".into()] } else { Vec::new() }),
            in_flight: Vec::new(),
            fed: Vec::new(),
            undelivered: Vec::new(),
            tied: false,
            left_seen_out: false,
            #[cfg(windows)]
            kept_job: None,
            #[cfg(windows)]
            prior_keepers: Vec::new(),
            #[cfg(windows)]
            job_session: Default::default(),
            #[cfg(windows)]
            outside: Vec::new(),
            unsure: false,
            cli: None,
            cli_gone: false,
            opening: None,
            opening_id: None,
            promoting_since: None,
            cut_short: false,
            interruption_warned: false,
            ties: Default::default(),
            observed: Default::default(),
            retired_switch: None,
            no_handoff: true,
        };

        let e = taken_up(saved(true, true));
        assert!(e.run.is_none() && e.spec.token.is_none());
        assert_eq!(e.turns_ended, 5, "the turn stopped and the text queued behind it");
        assert!(e.cut_short && e.error.is_some());
        assert_eq!(e.session.as_deref(), Some("sid"));
        assert_eq!(e.undelivered, ["first", "second"], "kept word for word, none of it queued for a turn");
        assert!(e.queue.is_empty());

        let e = taken_up(saved(false, false));
        assert_eq!(e.turns_ended, 3);
        assert!(!e.cut_short && e.error.is_none());

        // A batch a turn was claimed for and never got comes back in its place.
        let e = taken_up(Saved { in_flight: vec!["flying".into()], ..saved(true, true) });
        assert_eq!(e.undelivered, ["flying", "first", "second"]);

        // Being opened as a chat as the core went: held as it was, no turn and no
        // resume, until the window settles the row it may have made; through the file.
        let mut opening = taken_up(Saved { cut_short: true, tied: true, ..saved(false, false) });
        opening.promoting = true;
        opening.promoting_since = 42;
        lock().entries.insert("opening-across".into(), opening);
        let on_disk = snapshot().into_iter().find(|s| s.id == "opening-across").unwrap();
        assert_eq!(on_disk.promoting_since, Some(42));
        lock().entries.insert("opening-across".into(), taken_up(on_disk));
        assert!(lock().entries["opening-across"].promoting && lock().entries["opening-across"].promoting_since == 42);
        resume("opening-across");
        assert!(lock().entries["opening-across"].run.is_none(), "not resumed while it is opened");
        lock().entries.remove("opening-across");
        // Its lapse counts on from the wall time saved, on this core's monotonic
        // clock: as far as PROMOTE_TIMEOUT_MS at most, a clock set back as none.
        let now = std::time::Instant::now();
        let minute_ago = promoting_at(Some(crate::throttle::now_ms() - 60_000));
        assert!(now.duration_since(minute_ago) >= std::time::Duration::from_secs(59));
        let long_ago = promoting_at(Some(42));
        assert!(now.duration_since(long_ago) <= std::time::Duration::from_millis(PROMOTE_TIMEOUT_MS + 1000));
        assert!(promoting_at(Some(u64::MAX)) >= now, "a start in the future counts as now");

        // A turn no core stopped is over only if the OS saw to it.
        assert!(!taken_up(saved(true, false)).resumable, "no tie: its CLI may be running yet");
        assert!(taken_up(Saved { tied: true, ..saved(true, false) }).resumable);
        assert!(taken_up(Saved { cut_short: true, ..saved(true, false) }).resumable, "the last core stopped it itself");
        assert!(taken_up(saved(false, false)).resumable);

        // Not known to have ended stays so through the next core, which reads the
        // `cut_short` this one saved as if that core had stopped it, until its next
        // turn or a later look says.
        let first = taken_up(saved(true, false));
        assert!(first.unsure && first.cut_short && first.run.is_none());
        assert!(life_of(&first).background.unlisted, "shown as not known, and kept");
        lock().entries.insert("unsure-across".into(), first);
        let in_doubt = || lives_on(&Default::default()).into_iter().find(|(id, _, _)| id == "unsure-across").unwrap().2;
        assert!(in_doubt(), "a turn that may run on holds the PC");
        // Its CLI known, and seen gone (a pid no process has): let go.
        let unknown = lock().entries.get_mut("unsure-across").unwrap().cli.replace((3_999_999_555, 1));
        assert!(!in_doubt());
        {
            let mut r = lock();
            let e = r.entries.get_mut("unsure-across").unwrap();
            (e.cli, e.unsure) = (unknown, true);
        }
        let on_disk = snapshot().into_iter().find(|s| s.id == "unsure-across").unwrap();
        lock().entries.remove("unsure-across");
        assert!(on_disk.unsure && on_disk.cut_short && !on_disk.running && !on_disk.tied);
        let second = taken_up(on_disk);
        assert!(!second.resumable && second.unsure, "as it was");
        let cleared = taken_up(Saved { unsure: false, cut_short: true, ..saved(false, false) });
        assert!(cleared.resumable && !cleared.unsure);
        // A turn no tie saw out whose CLI is seen gone is over, on Windows too,
        // where no record of the job says so; one still running is not.
        let gone = taken_up(Saved { cli: Some((7, 1)), cli_gone: true, ..saved(true, false) });
        assert!(gone.resumable && !gone.unsure && gone.cli == Some((7, 1)));
        let running = taken_up(Saved { cli: Some((7, 1)), ..saved(true, false) });
        assert!(!running.resumable && running.unsure && running.cli == Some((7, 1)), "kept, to look at again");
        assert!(
            !serde_json::to_value(saved(false, false)).unwrap().as_object().unwrap().contains_key("unsure"),
            "and nothing in the file otherwise"
        );
    }

    #[test]
    fn a_resume_nobody_can_vouch_for_is_not_tried_and_one_takes_only_its_batch() {
        take_up_for_test("unsure", "C:\\luna-no-such-folder", 3, &["queued"], None);
        lock().entries.get_mut("unsure").unwrap().resumable = false;
        resume("unsure");
        let e = lock().entries.remove("unsure").unwrap();
        assert_eq!(e.turns_ended, 5, "no turn tried");
        assert_eq!(e.undelivered, ["queued"]);

        // What is put by while a turn is being started stays, behind what failed to go.
        take_up_for_test("batch", "C:\\luna-no-such-folder", 3, &["queued"], None);
        resume("batch");
        lock().entries.get_mut("batch").unwrap().undelivered.push("later".into());
        put_back("batch", vec!["queued again".into()]);
        let e = lock().entries.remove("batch").unwrap();
        assert_eq!(e.undelivered, ["queued again", "queued", "later"]);
    }

    #[test]
    fn a_file_an_older_core_left_still_reads() {
        let spec = serde_json::to_value(&entry(Provider::Codex).spec).unwrap();
        let s: Saved = serde_json::from_value(json!({
            "id": "c1", "spec": spec, "startedMs": 5, "session": "t", "cwd": null, "turnsEnded": 3,
            "running": true, "queued": true, "cutShort": false, "ties": {
                "parent": null, "name": null, "settings": {}, "tools": false, "borrowed": false, "autoDelete": false, "owed": [], "seen": [],
            },
        }))
        .unwrap();
        let e = taken_up(s);
        assert_eq!(e.turns_ended, 5, "what it queued is counted though its words are gone");
        assert!(e.undelivered.is_empty());
    }

    /// A lead 0.19 saved mid-handoff, and a chat's auto-handoff in its ties'
    /// settings: 0.20 has no handoff, and reads the rest as it was.
    #[test]
    fn a_helper_saved_with_a_handoff_still_reads() {
        let mut spec = serde_json::to_value(&entry(Provider::Claude).spec).unwrap();
        spec["tools"] = json!(true);
        let s: Saved = serde_json::from_value(json!({
            "id": "l1", "spec": spec, "startedMs": 5, "session": "old", "cwd": null, "turnsEnded": 2,
            "running": false, "queued": false, "cutShort": false,
            "switch": { "n": 1, "copy": "C:\\data\\handoffs\\l1\\1.md", "sha256": "h", "source": "C:\\w\\handoff.md",
                "phase": "scheduled", "before": "old" },
            "ties": {
                "parent": "p1", "name": null, "settings": { "handoff": 70 }, "tools": true, "borrowed": false, "autoDelete": false,
                "owed": [], "seen": [],
            },
        }))
        .expect("a 0.19 record reads");
        assert_eq!((s.session.as_deref(), s.turns_ended, s.ties.settings["handoff"].as_u64()), (Some("old"), 2, Some(70)));
        let e = taken_up(s);
        assert_eq!(e.session.as_deref(), Some("old"), "it goes on in the conversation it was on");
        assert!(!e.held_back(), "nothing holds its next turn back");
    }

    /// A lead 0.19 saved after letting go of its conversation for the fresh
    /// one and before that one's CLI named it: no `session`, the old one in
    /// `switch.before`, the fresh one's opening on its way. It goes on in the
    /// old conversation, and neither that opening nor Luna's handoff lines go
    /// in; what its parent sent does.
    #[test]
    fn a_lead_saved_between_its_conversations_goes_back_to_the_one_it_left() {
        let mut spec = serde_json::to_value(&entry(Provider::Claude).spec).unwrap();
        spec["tools"] = json!(true);
        let s: Saved = serde_json::from_value(json!({
            "id": "l2", "spec": spec, "startedMs": 5, "session": null, "cwd": null, "turnsEnded": 2,
            "running": true, "queued": true, "cutShort": false,
            "inFlight": [{ "from": null, "text": "[Luna handoff 1, not typed by the user] This is a new conversation of session l2, a lead.", "id": "op1" }],
            "queue": [
                { "from": null, "text": "[Luna notice, not typed by the user] Handoff 1 started no new conversation: it timed out.", "id": "q1" },
                { "from": "p1", "text": "[From session p1 via Luna] Keep going", "id": "q2" },
            ],
            "switch": { "n": 1, "copy": "C:\\data\\handoffs\\l2\\1.md", "sha256": "h", "source": "C:\\w\\handoff.md",
                "phase": "fresh", "before": "old", "openingId": "op1" },
            "ties": {
                "parent": "p1", "name": null, "settings": {}, "tools": true, "borrowed": false, "autoDelete": false,
                "owed": [], "seen": [],
            },
        }))
        .expect("a 0.19 record reads");
        let e = taken_up(s);
        assert_eq!(e.session.as_deref(), Some("old"), "back on the conversation it left");
        let texts: Vec<&str> = e.undelivered.iter().map(|q| q.text.as_str()).collect();
        assert_eq!(texts, ["[From session p1 via Luna] Keep going"], "nothing of the handoff");
        assert!(e.opening.is_none());
    }

    /// A helper whose opening reads like 0.19's lines ("Handoff 2FA …"), its
    /// conversation not named yet as the core went, keeps it, from a file of
    /// either core: only the opening a 0.19 switch names is dropped. A
    /// notice 0.19 queued for a lead loses only the line of leads that handed
    /// off.
    #[test]
    fn an_opening_is_dropped_only_where_a_0_19_switch_names_it() {
        for no_handoff in [false, true] {
            let mut s = unnamed("Handoff 2FA ownership to support", Some("op"));
            s.no_handoff = no_handoff;
            s.cut_short = true;
            let e = taken_up(s);
            let texts: Vec<&str> = e.undelivered.iter().map(|q| q.text.as_str()).collect();
            assert_eq!(texts, ["Handoff 2FA ownership to support"], "no_handoff {no_handoff}");
        }
        let notice = format!(
            "{} Your helper h1 answered. Lead l3 handed off (2): it goes on in a fresh conversation; its helpers stay with it.",
            crate::agents::NOTICE_TAG
        );
        let mut s = with_lines(false);
        s.queue = Some(vec![Queued::new(None, notice)]);
        let e = taken_up(s);
        let texts: Vec<String> = e.undelivered.iter().map(|q| q.text.clone()).collect();
        assert_eq!(texts, [format!("{} Your helper h1 answered.", crate::agents::NOTICE_TAG)]);
    }

    #[test]
    fn what_a_stopped_turn_had_queued_is_kept_and_counted() {
        let mut e = entry(Provider::Codex);
        e.run = Some(Run::claimed(None, 0));
        e.queue = vec!["one".into(), "two".into()];
        stop_for_luna(&mut e);
        assert_eq!(e.undelivered, ["one", "two"]);
        assert!(e.queue.is_empty() && e.cut_short);
        assert_eq!(e.turns_ended, 1, "whoever queued it waits on an end that will not come");
    }

    #[test]
    fn a_kill_drops_what_was_queued_as_it_did() {
        let mut e = entry(Provider::Codex);
        e.run = Some(Run::claimed(None, 0));
        e.queue = vec!["one".into()];
        assert_eq!(stop(&mut e), None);
        assert!(e.queue.is_empty() && e.undelivered.is_empty() && !e.cut_short, "the agent's own stop, not Luna's");
    }

    #[test]
    fn a_helper_stopped_before_it_named_its_conversation_keeps_what_it_was_given() {
        // Saved as such only while no turn has named it.
        let mut e = entry(Provider::Claude);
        e.opening = Some("the prompt".into());
        lock().entries.insert("unnamed".into(), e);
        let saved = |id: &str| snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(saved("unnamed").opening.as_deref(), Some("the prompt"));
        on_claude_event(lock().entries.get_mut("unnamed").unwrap(), &json!({ "type": "system", "subtype": "init", "session_id": "s-1" }));
        assert_eq!(saved("unnamed").opening, None, "the conversation holds it now");
        lock().entries.remove("unnamed");

        take_up_for_test("never", "C:\\luna-no-such-folder", 0, &["then this"], Some("the prompt"));
        assert!(never_started("never"));
        assert_eq!(undelivered_for("never", "its parent", true), ["the prompt", "then this"], "what it was started on goes first");
        // A first turn again: no conversation to resume, its words as they were.
        let (args, _, _, _) = command_for(lock().entries.get("never").unwrap(), "never").unwrap();
        assert!(!args.contains(&"--resume".to_string()));
        resume("never");
        let e = lock().entries.remove("never").unwrap();
        assert_eq!(e.undelivered, ["the prompt", "then this"], "it could not start: kept");
        assert!(e.cut_short);

        // Stopped by nothing: a first turn that failed by itself has lost nothing to the core.
        let s = serde_json::from_value::<Saved>(json!({
            "id": "c1", "spec": serde_json::to_value(&entry(Provider::Claude).spec).unwrap(), "startedMs": 5, "session": null, "cwd": null,
            "turnsEnded": 1, "running": false, "queued": false, "opening": "the prompt", "cutShort": false, "ties": {
                "parent": null, "name": null, "settings": {}, "tools": false, "borrowed": false, "autoDelete": false, "owed": [], "seen": [],
            },
        }))
        .unwrap();
        let e = taken_up(s);
        assert!(e.undelivered.is_empty() && !e.cut_short);
    }

    #[test]
    fn a_resumed_turn_is_told_why_and_given_what_was_queued() {
        let text = resume_text(&[]);
        assert!(text.starts_with(crate::agents::NOTICE_TAG) && text.contains("Carry on where you left off"));
        assert!(!text.contains("never reached you"));
        let text = resume_text(&["fix the test\nand push".into(), "also the docs".into()]);
        let (first, second) = (text.find("fix the test\nand push").unwrap(), text.find("also the docs").unwrap());
        assert!(text.contains("never reached you") && first < second, "word for word, oldest first: {text}");
    }

    #[test]
    fn a_resume_finds_a_turn_sent_meanwhile_has_gone_on_already() {
        take_up_for_test("resume-late", "C:\\luna-no-such-folder", 3, &[], None);
        lock().entries.get_mut("resume-late").unwrap().cut_short = false;
        resume("resume-late");
        let e = lock().entries.remove("resume-late").unwrap();
        assert_eq!(e.turns_ended, 4, "no second turn tried");
    }

    /// What lets go of a helper (an opening as a chat that failed, a delete
    /// refused) has it go on, which settings never read put off: no turn is
    /// counted and no error kept.
    #[test]
    fn a_resume_waits_for_settings_never_read() {
        use crate::settings::OwnSettings;
        let own = OwnSettings::new("resume", Some(OwnSettings::CUT));
        let id = "resume-unread";
        take_up_for_test(id, "C:\\luna-no-such-folder", 3, &["queued"], None);
        let resumes = serde_json::json!({ "background": true, "resumeOnRestart": true });
        crate::agents::register(id, Provider::Claude, "C:\\p", "C:\\acc", None, false, resumes);
        let before = {
            let r = lock();
            (r.entries[id].turns_ended, r.entries[id].error.clone())
        };
        go_on(id);
        {
            let r = lock();
            let e = &r.entries[id];
            assert_eq!((e.turns_ended, e.error.clone()), before);
            assert!(e.cut_short && e.run.is_none());
            assert_eq!(e.undelivered, ["queued"]);
        }
        own.write("{}");
        go_on(id);
        assert!(lock().entries.remove(id).unwrap().turns_ended > before.0, "tried now");
        crate::agents::forget(id);
    }

    #[test]
    fn a_resume_that_cannot_start_leaves_the_helper_cut_short_with_its_text() {
        take_up_for_test("resume-fail", "C:\\luna-no-such-folder", 3, &["queued"], None);
        resume("resume-fail");
        let e = lock().entries.remove("resume-fail").unwrap();
        assert!(e.run.is_none() && e.cut_short && e.error.is_some());
        assert_eq!(e.undelivered, ["queued"], "still the caller's to resend");
        assert_eq!(e.turns_ended, 6, "the stopped turn, what was queued behind it, the turn that could not start");
    }

    /// A helper seen out by one core, then taken up by cores that each leave
    /// before it has another turn: each knows nothing of it runs on, and none
    /// reads it as not known.
    #[test]
    fn a_helper_seen_out_stays_so_through_cores_with_no_turn() {
        let mut e = entry(Provider::Claude);
        e.turns_ended = 3;
        // The first core leaves, its job listed empty.
        assert!(left_seen_out(&e, true));
        let mut seen = true;
        for core in 2..=4 {
            let mut next = entry_like(&e);
            next.turns_ended = e.turns_ended;
            seen_when_taken_up(&mut next, seen);
            assert!(!next.left_unlisted && !life_of(&next).active(), "core {core}: known gone");
            // This core leaves with no job of it: no turn ran.
            assert!(next.job.is_none());
            seen = left_seen_out(&next, false);
            e = next;
        }
        assert!(seen);
        // A turn in no job is accounted for separately.
        e.outside.push((1, 2));
        assert!(left_seen_out(&e, true));
        seen_when_taken_up(&mut e, true);
        assert!(life_of(&e).active());
        assert!(see_outside(&mut e, vec![((1, 2), Some(Vec::new()))]));
        assert!(!life_of(&e).active());
    }

    #[test]
    fn a_core_after_this_runs_a_helper_as_it_was_spawned() {
        // Through the file: what `save` writes and `restore` reads.
        let through_a_core = |mut e: Entry, session: Option<&str>| {
            e.session = session.map(str::to_owned);
            let spec: Spec = serde_json::from_slice(&serde_json::to_vec(&e.spec).unwrap()).unwrap();
            taken_up(Saved {
                #[cfg(target_os = "linux")]
                container_start: None,
                id: "x".into(),
                spec,
                started_ms: 0,
                session: e.session.clone(),
                cwd: None,
                turns_ended: 1,
                running: true,
                queued: false,
                queue: Some(Vec::new()),
                in_flight: Vec::new(),
                fed: Vec::new(),
                undelivered: Vec::new(),
                tied: true,
                left_seen_out: false,
                #[cfg(windows)]
                kept_job: None,
                #[cfg(windows)]
                prior_keepers: Vec::new(),
                #[cfg(windows)]
                job_session: Default::default(),
                #[cfg(windows)]
                outside: Vec::new(),
                unsure: false,
                cli: None,
                cli_gone: false,
                opening: Some("the prompt".into()),
                opening_id: None,
                promoting_since: None,
                cut_short: false,
                interruption_warned: false,
                observed: Default::default(),
                ties: Default::default(),
                retired_switch: None,
                no_handoff: true,
            })
        };
        let mut claude = entry(Provider::Claude);
        claude.spec.read_only = true;
        claude.spec.agent = Some("checker".into());
        claude.spec.parent = Some("p-1".into());
        claude.spec.constraints = vec![crate::agents::Constraint { from: "p-1".into(), text: "No network.".into() }];
        let mut codex = entry(Provider::Codex);
        codex.spec.mode = crate::codex::launch::READ_ONLY_NET.into();
        codex.spec.parent = Some("p-1".into());
        // One that goes on and one that never got started alike.
        for session in [Some("0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b"), None] {
            let e = through_a_core(entry_like(&claude), session);
            let (args, _, envs, _) = command_for(&e, "x").unwrap();
            assert_eq!(value_of(&args, "--agent"), Some("checker"));
            assert_eq!(value_of(&args, "--disallowedTools"), Some("Edit,Write,NotebookEdit"));
            assert_eq!(value_of(&args, "--resume"), session);
            assert!(args.windows(2).any(|w| w[0] == "--add-dir" && w[1].contains("hooks")), "its role layers: {args:?}");
            assert_eq!(e.spec.constraints, claude.spec.constraints, "kept as spawned");
            assert!(envs.iter().any(|(k, v)| *k == "LUNA_PARENT_ID" && v == "p-1"));

            let e = through_a_core(entry_like(&codex), session);
            let (args, _, envs, _) = command_for(&e, "x").unwrap();
            assert!(args.iter().any(|a| a.starts_with("default_permissions=\"luna-")), "{args:?}");
            let open = command_and_open(&e, "x", &crate::library::role_texts(role_of(&e.spec)), None).unwrap().1.unwrap();
            assert_eq!(open["method"] == "thread/resume", session.is_some());
            assert!(envs.iter().any(|(k, v)| *k == "LUNA_PARENT_ID" && v == "p-1"));
            // The caller gets back what it asked, the note going on as that turn starts.
            if session.is_none() {
                assert_eq!(e.undelivered, ["the prompt"]);
                assert_eq!(stdin_text(&e, &e.undelivered[0].text).matches("[A note, not part of the task: ").count(), 1);
            }
        }
    }

    #[test]
    fn saved_context_alarms_are_removed_without_losing_other_notice_text() {
        let tag = crate::agents::NOTICE_TAG;
        let alarm = "Your helper kid has used 90% of its context window.";
        let mut value = serde_json::to_value(with_lines(true)).unwrap();
        let alarm_only = json!({ "text": format!("{tag} {alarm}"), "budget": [{"id": "kid", "line": alarm}] });
        let mixed = json!({ "text": format!("{tag} Your helper answered. {alarm}"), "budget": [{"id": "kid", "line": alarm}] });
        for store in ["queue", "inFlight", "fed", "undelivered"] {
            value[store] = json!([alarm_only, mixed, { "from": "parent", "text": alarm }]);
        }
        value["budgetsLanded"] = json!(["kid"]);
        let saved: Saved = serde_json::from_value(value.clone()).unwrap();
        for queue in [saved.queue.as_ref().unwrap(), &saved.in_flight, &saved.fed, &saved.undelivered] {
            assert_eq!(queue.len(), 2);
            assert_eq!(queue[0].text, format!("{tag} Your helper answered."));
            assert_eq!(queue[1].text, alarm);
        }
        assert!(serde_json::to_value(saved).unwrap().get("budgetsLanded").is_none());

        value["queued"] = json!(true);
        value["queue"] = json!([alarm_only]);
        let saved: Saved = serde_json::from_value(value.clone()).unwrap();
        let ended = saved.turns_ended + u32::from(saved.running);
        let resumed = taken_up(saved);
        assert_eq!(resumed.turns_ended, ended, "a retired alarm would not have started a turn");
        assert!(!resumed.log.iter().any(|line| line.contains("queued behind")));
        value.as_object_mut().unwrap().remove("queue");
        let saved: Saved = serde_json::from_value(value).unwrap();
        assert_eq!(taken_up(saved).turns_ended, ended + 1, "a legacy queued flag still counts");
    }

    /// In the transcript it is the model's, whatever Luna had time to note: not
    /// given back, not sent again.
    #[test]
    fn a_core_gone_before_noting_the_clis_word_goes_by_the_transcript() {
        let mut s = with_lines(true);
        s.in_flight = vec![pending("batch", "started on"), Queued { line: Some("batch".into()), ..pending("second", "with it") }];
        s.fed = vec![pending("folded", "taken in"), pending("missed", "not taken in")];
        settle_lines(&mut s, &|line| Some(line != "missed"));
        assert!(s.in_flight.is_empty(), "a batch goes by its line");
        assert_eq!(s.fed, ["not taken in"]);
        assert!(!s.fed[0].maybe_reached, "the turn is over and it is not there: it never got there");
        assert!(s.fed[0].line.is_none());
        let e = taken_up(s);
        assert_eq!(e.undelivered, ["not taken in"]);
    }

    #[test]
    fn what_cannot_be_established_is_said_so_and_not_sent_again() {
        // The transcript cannot be read.
        let mut s = with_lines(true);
        s.fed = vec![pending("a", "joined")];
        settle_lines(&mut s, &|_| None);
        assert!(s.fed[0].maybe_reached);
        // Or nothing says the turn is over, so the CLI may yet take it.
        let mut s = with_lines(false);
        s.in_flight = vec![pending("b", "flying")];
        settle_lines(&mut s, &|_| Some(false));
        assert!(s.in_flight[0].maybe_reached);

        let mut e = taken_up(s);
        e.resumable = true;
        e.undelivered.push(Queued::new(Some("x".into()), "plainly lost".into()));
        e.session = Some("sid".into());
        e.spec.folder = "C:\\luna-no-such-folder".into();
        lock().entries.insert("doubt".into(), e);
        let told = undelivered_for("doubt", "x", false);
        assert!(told[0].contains("MAY have reached it") && told[0].ends_with("flying"), "{told:?}");
        assert_eq!(told[1], "plainly lost");
        resume("doubt");
        let e = lock().entries.remove("doubt").unwrap();
        assert_eq!(e.undelivered.iter().filter(|q| q.maybe_reached).count(), 1, "still its sender's to decide");
        assert!(e.undelivered.iter().filter(|q| q.maybe_reached).all(|q| q.text == "flying"));
    }

    /// The automatic resume of an unrestricted helper waits for its chat to say
    /// that it still runs so, and goes on held where that takes too long.
    #[test]
    fn an_automatic_resume_waits_for_the_parents_mode_but_not_for_long() {
        use crate::agents::authority::{chat_reports, hold_to_parent, unproven_for_test};
        use crate::agents::{forget, register};
        use std::cell::Cell;
        use std::time::{Duration, Instant};
        let (top, id) = ("resume-mode-top", "resume-mode-kid");
        let look = Duration::from_millis(5);
        for provider in [Provider::Claude, Provider::Codex] {
            // Whether its chat says its mode while the resume waits.
            for says in [false, true] {
                register(top, Provider::Claude, "C:/p", "C:/acc", None, true, json!({ "permissionMode": "bypassPermissions" }));
                unproven_for_test(top);
                register(id, provider, "C:/p", "C:/acc", Some(top), false, json!({ "background": true, "resumeOnRestart": true }));
                let_for_test(id, provider, Some(true), None, Some(true));
                cut_for_test(id);
                let bound = if says { Duration::from_secs(60) } else { Duration::from_millis(100) };
                let began = Instant::now();
                let waited = Cell::new(false);
                std::thread::scope(|s| {
                    if says {
                        s.spawn(|| {
                            while !resume_waits(id) {
                                std::thread::sleep(look);
                            }
                            std::thread::sleep(5 * look);
                            assert!(resume_waits(id), "nothing has been said yet");
                            chat_reports(top, "bypassPermissions");
                        });
                    }
                    // As a turn's start judges it.
                    resume_each(vec![id.into()], bound, look, |id| {
                        waited.set(resume_waits(id));
                        hold_to_parent(id);
                    });
                });
                assert!(waited.get() && !resume_waits(id), "{provider:?}");
                assert_eq!(began.elapsed() >= bound, !says, "{provider:?}");
                let leave = leave_of(id).unwrap();
                assert!(leave.may_run_unrestricted, "its mode is not lost");
                assert_eq!(leave.held_for_now, !says, "{provider:?}");
                for id in [id, top] {
                    lock().entries.remove(id);
                    forget(id);
                }
            }
            // One a message has started meanwhile is not waited for.
            let_for_test(id, provider, Some(true), None, Some(true));
            cut_for_test(id);
            claim(lock().entries.get_mut(id).unwrap());
            assert!(!set_resume_waits(id, true) && !resume_waits(id));
            lock().entries.remove(id);
        }
    }

    /// What a stop put by, and a core's save, go the same way.
    #[test]
    fn what_a_stop_put_by_on_stdin_is_settled_too_and_what_never_went_is_not() {
        let mut s = with_lines(true);
        s.running = false;
        s.cut_short = true;
        s.undelivered = vec![pending("told", "went in"), "never on stdin".into()];
        settle_lines(&mut s, &|line| {
            assert_eq!(line, "told");
            Some(true)
        });
        assert_eq!(s.undelivered, ["never on stdin"]);
    }

    #[test]
    fn a_codex_helpers_text_is_left_as_it_was() {
        let mut s = with_lines(true);
        s.spec.provider = Provider::Codex;
        s.in_flight = vec![pending("a", "flying")];
        settle_lines(&mut s, &|_| panic!("Codex has no such lines"));
        assert!(!s.in_flight[0].maybe_reached);
    }

    /// Started on a tracked batch with no conversation named yet, and the core goes:
    /// one message, with what is known of it, and no sure copy for a resume to send.
    #[test]
    fn a_tracked_opening_is_not_rebuilt_as_a_fresh_copy() {
        let mut s = unnamed("do A", Some("a-id"));
        s.in_flight = vec![pending("a-id", "do A")];
        settle_lines(&mut s, &|_| None);
        let mut e = taken_up(s);
        assert_eq!(e.undelivered, ["do A"]);
        assert!(e.undelivered[0].maybe_reached, "the one there is says so");

        e.resumable = true;
        e.spec.folder = "C:\\luna-no-such-folder".into();
        let before = e.turns_ended;
        lock().entries.insert("one-copy".into(), e);
        resume("one-copy");
        let e = lock().entries.remove("one-copy").unwrap();
        assert!(e.run.is_none() && e.turns_ended == before, "nothing sure to go on with: a turn tried would have counted");
        assert_eq!(e.undelivered.len(), 1);

        // The same when a stop has put it by.
        let mut s = unnamed("do A", Some("a-id"));
        s.undelivered = vec![pending("a-id", "do A")];
        assert_eq!(taken_up(s).undelivered, ["do A"]);
        // And in a file from before ids, by its words.
        let mut s = unnamed("do A", None);
        s.in_flight = vec!["do A".into()];
        assert_eq!(taken_up(s).undelivered, ["do A"]);
    }

    #[test]
    fn an_opening_nothing_holds_comes_back_under_the_id_it_had() {
        let e = taken_up(unnamed("do A", Some("a-id")));
        assert_eq!(e.undelivered, ["do A"]);
        assert_eq!(e.undelivered[0].id, "a-id");
        assert!(!e.undelivered[0].maybe_reached, "as ever: it goes on by itself");

        // A batch claimed behind an opening that failed is another message.
        let mut s = unnamed("do A", Some("a-id"));
        s.in_flight = vec![pending("b-id", "then B")];
        assert_eq!(taken_up(s).undelivered, ["do A", "then B"]);
    }

    /// A Codex text that went to the server (`sent`) with no word back is
    /// settled by the thread alone: by the id it went as, there and so the
    /// model's, or handed back as one that may not have arrived; never sent
    /// again by Luna. What was only queued goes on as ever.
    #[test]
    fn a_codex_helpers_unconfirmed_text_is_settled_by_its_thread_and_never_sent_again() {
        let sent = |id: &str, text: &str| Queued { sent: true, ..pending(id, text) };
        let codex_saved = |in_flight: Vec<Queued>, fed: Vec<Queued>, queue: Vec<Queued>| {
            let mut s = with_lines(true);
            s.spec = entry(Provider::Codex).spec;
            (s.in_flight, s.fed, s.queue) = (in_flight, fed, Some(queue));
            s
        };
        let settled = |mut s: Saved, arrived: &[&str]| {
            settle_sent([&mut s.in_flight, &mut s.fed, &mut s.undelivered], &|line| arrived.contains(&line));
            taken_up(s)
        };
        let doubtful = |e: &Entry| e.undelivered.iter().filter(|q| q.maybe_reached).map(|q| q.text.clone()).collect::<Vec<_>>();
        let sure = |e: &Entry| e.undelivered.iter().filter(|q| !q.maybe_reached).map(|q| q.text.clone()).collect::<Vec<_>>();
        // A delivered (its turn/start's message is in the thread), B only queued.
        let e = settled(codex_saved(vec![sent("a", "A")], vec![], vec![Queued::from("B")]), &["a"]);
        assert_eq!((doubtful(&e), sure(&e)), (Vec::<String>::new(), vec!["B".to_string()]), "A is the model's, B goes on");
        // A steered, the core gone before its item retired it, B queued.
        let e = settled(codex_saved(vec![], vec![sent("s", "A")], vec![Queued::from("B")]), &["s"]);
        assert_eq!((doubtful(&e), sure(&e)), (Vec::<String>::new(), vec!["B".to_string()]));
        // Nothing of it in the thread: handed back, not resent; B still goes on.
        let e = settled(codex_saved(vec![sent("a", "A")], vec![sent("s", "S")], vec![Queued::from("B")]), &[]);
        assert_eq!((doubtful(&e), sure(&e)), (vec!["A".to_string(), "S".to_string()], vec!["B".to_string()]));
        // A batch went as one message: each of it by that message's id, no other's.
        let mut b2 = sent("b2", "B2");
        b2.line = Some("b1".into());
        let e = settled(codex_saved(vec![sent("b1", "B1"), b2], vec![], vec![]), &["b1"]);
        assert!(e.undelivered.is_empty(), "{:?}", e.undelivered);
        // Claimed and never sent: not the thread's to settle; it goes as queued.
        let e = settled(codex_saved(vec![pending("c", "C")], vec![], vec![]), &[]);
        assert_eq!(sure(&e), ["C"]);
    }

    /// The rollout keeps each message's `clientUserMessageId` as the
    /// `client_id` of its `UserMessage` item (0.169.0, the line as seen).
    #[test]
    fn a_rollout_names_the_messages_by_the_id_they_went_as() {
        let line = r#"{"timestamp":"t","type":"event_msg","payload":{"type":"item_completed","thread_id":"t","turn_id":"u","item":{"type":"UserMessage","id":"i","client_id":"luna-s1","content":[{"type":"text","text":"The word is MANGO.","text_elements":[]}]}}}"#;
        let other =
            r#"{"timestamp":"t","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","client_id":"no"}}}"#;
        let ids = crate::codex::session::sent_ids_in(&format!("{line}\n{other}\nnot json\n"));
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), ["luna-s1"]);
    }

    /// A Codex helper's opening, with no thread saved for it, is handed back
    /// rather than started again in a new thread (its server may have made
    /// one Luna never heard of).
    #[test]
    fn a_codex_opening_with_no_thread_saved_is_handed_back_not_replayed() {
        let mut s = unnamed("do A", Some("a-id"));
        s.spec = entry(Provider::Codex).spec;
        let e = taken_up(s);
        assert_eq!(e.undelivered, ["do A"]);
        assert!(e.undelivered[0].maybe_reached, "its sender decides");
    }

    /// A Codex helper's text that starts a turn is kept until the server has
    /// it: a refused `turn/start` hands it back, not losing it.
    #[test]
    fn a_codex_send_that_starts_a_turn_is_kept_until_the_server_takes_it() {
        let mut e = entry(Provider::Codex);
        assert_eq!(place(&mut e, "do B".into(), true, true), Placed::Started);
        assert_eq!(e.in_flight, ["do B"]);
        assert_eq!(e.in_flight[0].line.as_deref(), Some(e.in_flight[0].id.as_str()), "the id it goes as");
        e.run = None;
        sort_out_untaken(&mut e);
        assert_eq!(e.undelivered, ["do B"], "the server never took it: back to its sender");
    }
}
