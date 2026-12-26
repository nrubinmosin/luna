//! Text for a helper: queued for its next turn, joined to the one running, or
//! reserved for a batch until its senders are settled, and what never reached it.

use super::*;

/// A batch as one prompt, as the turn gets it.
pub(crate) fn joined(batch: &[Queued]) -> String {
    batch.iter().map(|q| q.text.as_str()).collect::<Vec<_>>().join("\n\n")
}

/// A batch goes as one line of stdin, named for its first message.
pub(super) fn stamp(batch: &mut [Queued]) {
    let line = batch.first().map(|q| q.id.clone());
    for q in batch {
        q.line = line.clone();
    }
}

/// A batch claimed for the next turn, its senders still to be asked
/// (`settle_batch`): what it holds, by id, and the text in it a CLI would read
/// as a command (`/`, `!`), by (id, sender, text), and the claim it is on.
/// A claim made since (the helper deleted and made again, a turn begun) has
/// taken the batch over; with its own claim still there and the batch moved
/// by a stop, the claim is the reservation's to give back.
pub(crate) struct Reservation {
    claim: u64,
    ids: Vec<String>,
    screen: Vec<(String, String, String)>,
    /// A `resume`'s batch, which runs as `resume_text` has it even with none
    /// of its text left; `Some(true)`: a helper that never named its
    /// conversation, which runs on its text alone.
    resume: Option<bool>,
}

pub(super) fn reservation_of(e: &Entry, resume: Option<bool>) -> Reservation {
    let claim = e.run.as_ref().map_or(0, |run| run.claim);
    let ids = e.in_flight.iter().map(|q| q.id.clone()).collect();
    let screen = e
        .in_flight
        .iter()
        .filter(|q| crate::agents::command_prefix(&q.text).is_some())
        .filter_map(|q| Some((q.id.clone(), q.from.clone()?, q.text.clone())))
        .collect();
    Reservation { claim, ids, screen, resume }
}

/// What is queued becomes the batch of the turn about to start, on a run the
/// caller has claimed; on disk as `in_flight` while its senders are asked.
pub(super) fn reserve(e: &mut Entry) -> Reservation {
    e.in_flight = std::mem::take(&mut e.queue);
    stamp(&mut e.in_flight);
    reservation_of(e, None)
}

/// The turn a settled batch starts.
pub(super) struct Batch {
    pub(super) text: String,
    pub(super) turns_ended: u32,
    pub(super) carried: usize,
}

/// Asks, with no lock held, whether each sender of text a CLI would read as a
/// command may still send it (agents/admission.rs `command_reach_now`): it may have been
/// deleted since it was taken. Then,
/// with the reservation still standing, drops what is refused and gives the
/// batch that is left; with none left, the next queued batch is asked about
/// the same way, or the claim is given back and no turn starts. A refusal is
/// told to its sender, or the helper's parent if the sender is gone, by a
/// notice; it is not kept as undelivered, which a resume would type in.
/// Luna's own text (no sender) was checked when it was made.
pub(super) fn settle_batch(id: &str, mut res: Reservation) -> Option<Batch> {
    enum Step {
        Run(Batch),
        Again(Reservation),
        Idle,
        Released,
        Lost,
    }
    loop {
        let refused: Vec<(String, String, String)> = res
            .screen
            .iter()
            .filter_map(|(qid, from, text)| {
                crate::agents::command_reach_now(from, id, text).err().map(|why| (qid.clone(), from.clone(), why))
            })
            .collect();
        // Whether the refused text was dropped here, and so is to be told of.
        let mut dropped = false;
        let step = {
            let mut r = refresh_in_flight(id);
            let ours = |e: &Entry| e.run.as_ref().is_some_and(|run| run.claim == res.claim && run.pid.is_none());
            let stopped =
                |e: &Entry| e.run.as_ref().is_some_and(|run| run.stopped) || !e.in_flight.iter().map(|q| &q.id).eq(res.ids.iter());
            match r.entries.get_mut(id) {
                // A stop came while its senders were asked: the batch went with
                // it, and the claim, which no process will take up now, goes
                // back, the turn it was for counted as ended (as `run_turn`
                // counts one that could not start). What was sent meanwhile,
                // queued behind that claim, is the next turn's, as after any
                // turn: reserved and asked about the same way. Not while a stop
                // is still ending what was left running, or the helper is being
                // opened as a chat or deleted (`held_back`): each takes the queue
                // up itself once the claim has gone.
                Some(e) if ours(e) && stopped(e) => {
                    e.run = None;
                    e.turns_ended += 1;
                    note(e, "stopped before its turn began");
                    if !e.queue.is_empty() && !e.ending_left && !e.held_back() {
                        claim(e);
                        Step::Again(reserve(e))
                    } else {
                        Step::Released
                    }
                }
                Some(e) if ours(e) => {
                    dropped = true;
                    e.in_flight.retain(|q| !refused.iter().any(|(qid, _, _)| *qid == q.id));
                    stamp(&mut e.in_flight);
                    let carried = e.in_flight.len();
                    match res.resume {
                        Some(false) => Step::Run(Batch { text: resume_text(&e.in_flight), turns_ended: e.turns_ended, carried }),
                        _ if carried > 0 => Step::Run(Batch { text: joined(&e.in_flight), turns_ended: e.turns_ended, carried }),
                        _ if !e.queue.is_empty() => Step::Again(reserve(e)),
                        _ => {
                            e.run = None;
                            Step::Idle
                        }
                    }
                }
                _ => Step::Lost,
            }
        };
        // Taken over or stopped meanwhile: nothing of it was dropped here.
        if dropped {
            for (_, from, why) in &refused {
                crate::log::warn("background", &format!("{}: dropped text queued by {from}: {why}", crate::agents::label(id)));
            }
            let told: Vec<(String, String)> = refused.into_iter().map(|(_, from, why)| (from, why)).collect();
            crate::agents::queued_refused(id, &told);
        }
        match step {
            Step::Run(batch) => return Some(batch),
            Step::Again(next) => res = next,
            Step::Idle | Step::Released => {
                reg().1.notify_all();
                changed();
                return None;
            }
            Step::Lost => return None,
        }
    }
}

/// Takes the helper's run for a turn about to start, under the same lock that
/// found it free: text that arrives before the process is up queues behind
/// it rather than starting a second process on the same conversation. A turn
/// beginning is activity: a power-off's quiet window starts over (the
/// activity lock is taken under the registry's, never the other way round).
/// Every claim but the first turn's (`start_on`) and one taken again for a
/// claim given back in the same hold has passed its line's places first
/// (places.rs `room_for_turn`).
pub(super) fn claim(e: &mut Entry) {
    e.run = Some(Run::claimed(None, crate::throttle::now_ms()));
    e.left_seen_out = false;
    e.waits_since = None;
    crate::activity::touch();
}

/// Where text sent to a helper went.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Placed {
    /// It starts a turn.
    Started,
    /// It waits for the turn after the one running.
    Queued,
    /// It is on the stdin of the turn running, which ends once that has answered
    /// it (Claude Code, at its next tool boundary), or of a lead's CLI kept up
    /// past its answer by its own background tasks (events.rs `listening`),
    /// which answers it in a turn of its own as it takes it in.
    Joined,
    /// It is queued for a turn that waits for a place on its line (places.rs):
    /// none is running, and the next to start is the one on it.
    Waits,
}

/// Onto the stdin of the turn running, if that still takes text and nothing
/// waits ahead of it: what came first goes first. `q` is back if it cannot go.
// The error is the caller's own message handed back whole, to be queued
// instead; boxing it would only move it to the heap and out again.
#[allow(clippy::result_large_err)]
fn join(e: &mut Entry, q: Queued) -> Result<(), Queued> {
    if !e.queue.is_empty() {
        return Err(q);
    }
    write_line(e, q)
}

/// `q` as a line on its stdin, if that is still open, kept in `fed` until
/// the CLI takes it in: Claude Code's stream-json message, or a Codex
/// server's `turn/steer` once its turn has an id and is not being stopped
/// (appserver.rs). `q` is back if it cannot go.
#[allow(clippy::result_large_err)]
pub(super) fn write_line(e: &mut Entry, mut q: Queued) -> Result<(), Queued> {
    let Some(run) = e.run.as_ref() else { return Err(q) };
    let Some(feed) = run.feed.as_ref() else { return Err(q) };
    let line = match &run.rpc {
        None => user_line(&q.id, &q.text),
        Some(rpc) => match (rpc.thread.as_deref(), rpc.steerable()) {
            (Some(thread), Some(turn)) => {
                q.sent = true;
                steer_line(thread, turn, &q)
            }
            _ => return Err(q),
        },
    };
    q.line = Some(q.id.clone());
    if feed.send(line).is_err() {
        q.line = None;
        return Err(q);
    }
    note(e, &format!("joined the turn: {}", one_line(&q.text)));
    e.fed.push(q);
    // At work on a turn again, as the CLI is once it has the line: nothing
    // closes this stdin under it before that turn's own `result`.
    if let Some(run) = e.run.as_mut().filter(|run| run.listening_since.is_some()) {
        run.after_result = false;
    }
    Ok(())
}

/// Puts text where it goes: on the turn running if it may `join` that, behind it,
/// or for the turn now claimed, if `room` (places.rs `room_for_turn`), else for
/// the turn that waits for a place. Text the turn now claimed starts on is
/// `in_flight` until the CLI takes it. A turn the start gate refuses
/// (`crate::starts`) queues it again rather than fail its sender
/// (run.rs `requeue_refused`).
pub(super) fn place(e: &mut Entry, q: Queued, may_join: bool, room: bool) -> Placed {
    if e.run.is_some() || e.ending_left || e.held_back() {
        let q = if may_join {
            match join(e, q) {
                Ok(()) => return Placed::Joined,
                Err(q) => q,
            }
        } else {
            q
        };
        note(e, &format!("queued: {}", one_line(&q.text)));
        e.queue.push(q);
        return Placed::Queued;
    }
    // Behind what already waits for a place, in its order: `wake` starts it
    // with that.
    if !room || !e.queue.is_empty() {
        note(e, &format!("queued: {}", one_line(&q.text)));
        e.queue.push(q);
        wait_for_place(e);
        return Placed::Waits;
    }
    claim(e);
    // A Codex turn's text, too, is kept until the server has it: what a core
    // gone meanwhile, or a refused `turn/start`, hands back.
    e.in_flight.push(q);
    stamp(&mut e.in_flight);
    Placed::Started
}

/// `send_tracked` without the id, for the tests.
#[cfg(test)]
pub fn send(id: &str, text: &str, from: Option<&str>) -> Result<Placed, String> {
    send_tracked(id, Queued::new(from.map(str::to_owned), text.to_string())).map(|(placed, _)| placed)
}

/// Text for the helper: the next turn now, into the one running, or after it.
/// With the text's own id (`Queued::id`): what tells whether text queued went
/// onto the running process's stdin after all (events.rs `moved_onto_stdin_at`).
pub fn send_tracked(id: &str, q: Queued) -> Result<(Placed, String), String> {
    let qid = q.id.clone();
    send_as(id, q, true).map(|(placed, _)| (placed, qid))
}

/// A send's placement can start or feed a turn before the agent registry
/// knows the request's baseline. A failed turn can already keep the message,
/// but its sender cannot collect the loss until the debt is published.
pub struct PublishingRequest(String);

pub(super) fn publishing_requests() -> &'static Mutex<std::collections::HashSet<String>> {
    static IDS: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    IDS.get_or_init(Default::default)
}

impl PublishingRequest {
    pub fn begin(q: &Queued) -> Self {
        publishing_requests().lock().unwrap_or_else(|e| e.into_inner()).insert(q.id.clone());
        Self(q.id.clone())
    }
}

impl Drop for PublishingRequest {
    fn drop(&mut self) {
        publishing_requests().lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// A notice aimed at a helper found
/// idle, and if a turn has begun since, it waits for that turn's end: what it
/// reports is what the next turn is to act on, and it starts one by itself.
/// Or at a lead found taking notices on stdin while its own background tasks
/// run (events.rs `listening`), which it joins while it still does. With
/// where it went, whether it was queued for a stdin kept open so (events.rs
/// `keeps_listening`): one its CLI's next `result` takes it onto, within the
/// process running (events.rs `feed_queued`), unless that goes first.
/// Its job footers (`jobs`) are brought up to date as it is written, now or
/// from the queue (control.rs `refresh_jobs`).
pub fn send_notice(id: &str, text: &str, jobs: Vec<JobFooter>) -> Result<(Placed, bool), String> {
    send_as(id, Queued { jobs, ..Queued::new(None, text.to_string()) }, false)
}

/// The text a helper may have waiting for it, in bytes, before more is
/// refused: each send is at most the hub's 4 MB, but how many come is up
/// to its callers, and every one is kept in memory and in
/// `helpers.json`, written whole at each change.
pub(super) const QUEUED_MAX: usize = 16 * 1024 * 1024;

/// What Luna's own notices may have past that: a lead whose queue others have
/// filled still hears that its helpers are done.
const NOTICES_MAX: usize = QUEUED_MAX + 1024 * 1024;

/// Whether `text` may join what waits for helper `id`: refused, with the
/// reason, past `most`. What waits is all of its text Luna still keeps:
/// its queue, the batch its next turn is started on, what joined its
/// running turn on stdin that its CLI has not taken in yet (`Entry::fed`,
/// let go as the CLI echoes it), and what never reached it and its senders have
/// not been told of (`Entry::undelivered`). Text only moves between those, so
/// a CLI that stopped reading its stdin, or one that goes before taking
/// anything at every start, holds no more than this. Text when nothing waits
/// always may.
pub(super) fn room_for(id: &str, e: &Entry, text: &str, most: usize) -> Result<(), String> {
    let bytes = |store: &[Queued]| store.iter().map(|q| q.text.len()).sum::<usize>();
    let queued = bytes(&e.queue) + bytes(&e.in_flight) + bytes(&e.fed);
    let lost = bytes(&e.undelivered);
    if queued + lost == 0 || queued + lost + text.len() <= most {
        return Ok(());
    }
    let (queued, lost) = (queued / 1024, lost / 1024);
    crate::log::warn("background", &format!("refused text for {id}: {queued} KB queued for it already, {lost} KB never delivered"));
    if lost == 0 {
        return Err(format!("helper {id} has {queued} KB of text queued already; send again once its turns have taken some of it"));
    }
    Err(format!(
        "helper {id} has {queued} KB of text queued already, and {lost} KB that never reached it wait for their senders. This text was not \
         taken. Read yours with luna_message_list, which lets it go, then send again what still matters. What others sent goes once they \
         have read it, or with the helper if its parent deletes it"
    ))
}

pub(super) fn check_send_sandbox(id: &str) -> Result<(), String> {
    if crate::codex::environment::needs_preflight() {
        let (spec, cwd, resume, pending) = {
            let r = lock();
            let e = r.entries.get(id).ok_or("no such helper")?;
            let pending = e.sandbox_history_interrupted() || (e.run.is_some() && e.session.is_none());
            (e.spec.clone(), e.codex_turn_folder().to_owned(), e.session.clone(), pending)
        };
        return spec.check_environment_sandbox(&cwd, resume.as_deref(), pending);
    }
    Ok(())
}

fn send_as(id: &str, mut q: Queued, may_join: bool) -> Result<(Placed, bool), String> {
    check_send_sandbox(id)?;
    let qid = q.id.clone();
    let (placed, kept_open, text) = {
        let mut r = refresh_notice(&mut q);
        let text = q.text.clone();
        // The one check a turn passes for its place, in the hold that claims it.
        let room = room_for_turn(&r, id, q.from.is_none());
        let e = r.entries.get_mut(id).ok_or("no such helper")?;
        if !e.held.is_empty() {
            return Err(format!("helper {id} is waiting on a question or permission: answer it with luna_session_answer"));
        }
        // No turn of its own beside one a core went from that may run on.
        if e.settle_unsure() {
            return Err(format!("helper {id}: {UNSURE_TURN}"));
        }
        room_for(id, e, &q.text, if q.from.is_none() { NOTICES_MAX } else { QUEUED_MAX })?;
        // Onto a running process's stdin only while the start gate is open:
        // closed, it waits in the queue, which an update's stop keeps for its
        // sender (`crate::starts`).
        let may_join = (may_join || listening(e)) && crate::starts::open(id);
        let placed = place(e, q, may_join, room);
        let kept_open = e.run.as_ref().is_some_and(|run| run.feed.is_some() && run.listening_since.is_some());
        (placed, placed == Placed::Queued && kept_open, text)
    };
    if placed != Placed::Started {
        // At once: a core that goes hard (power, a crash) writes nothing more.
        save();
    }
    if placed == Placed::Started {
        run_turn_for(id, &text, Some(&qid))?;
    }
    changed();
    Ok((placed, kept_open))
}

/// What never reached it that `caller` is to hear of (`Entry::undelivered`):
/// what it sent, and for its parent what no session did.
pub fn undelivered_for(id: &str, caller: &str, parent: bool) -> Vec<String> {
    undelivered_snapshot(id, caller, parent).into_iter().map(|(_, text)| text).collect()
}

pub fn undelivered_snapshot(id: &str, caller: &str, parent: bool) -> Vec<(String, String)> {
    let mine = |q: &Queued| q.from.as_deref().map_or(parent, |f| f == caller);
    let r = lock();
    let publishing = publishing_requests().lock().unwrap_or_else(|e| e.into_inner());
    r.entries
        .get(id)
        .map(|e| e.undelivered.iter().filter(|q| mine(q) && !publishing.contains(&q.id)).map(|q| (q.id.clone(), q.told())).collect())
        .unwrap_or_default()
}

/// Takes it off, `caller` having been told: `put_back` undoes that.
pub fn take_undelivered_for(id: &str, caller: &str, parent: bool, ids: Option<&[String]>) -> Vec<Queued> {
    let mut r = lock();
    let Some(e) = r.entries.get_mut(id) else { return Vec::new() };
    let publishing = publishing_requests().lock().unwrap_or_else(|e| e.into_inner());
    let (taken, left) = std::mem::take(&mut e.undelivered).into_iter().partition(|q: &Queued| {
        q.from.as_deref().map_or(parent, |f| f == caller) && ids.is_none_or(|ids| ids.contains(&q.id)) && !publishing.contains(&q.id)
    });
    e.undelivered = left;
    taken
}

/// `sender` is deleted: nobody will ask for what it sent that never reaches a
/// helper. What still waits for one goes to it as ever, marked in case it does
/// not get there.
pub fn sender_gone(sender: &str) {
    let mut of_it = Vec::new();
    for (id, e) in &mut lock().entries {
        let stores = [&mut e.queue, &mut e.in_flight, &mut e.fed, &mut e.undelivered];
        let mut any = false;
        for q in stores.into_iter().flatten().filter(|q| q.from.as_deref() == Some(sender)) {
            (q.sender_deleted, any) = (true, true);
        }
        if any {
            of_it.push(id.clone());
        }
    }
    of_it.iter().for_each(|id| keep_for_deleted(id));
}

/// What deleted sessions sent helper `id` that will not reach it goes to a file
/// the log names, and is let go once it is there. Not while a turn a core cut
/// short may yet go on with it (persist.rs `resume`).
pub(super) fn keep_for_deleted(id: &str) {
    keep_with(id, &crate::agents::undelivered_left);
}

fn keep_with(id: &str, keep: &dyn Fn(&str, &[Queued]) -> bool) {
    let lost: Vec<Queued> = {
        let r = lock();
        let Some(e) = r.entries.get(id).filter(|e| !e.cut_short || e.interruption_warned) else { return };
        e.undelivered.iter().filter(|q| q.sender_deleted).cloned().collect()
    };
    if lost.is_empty() || !keep(id, &lost) {
        return;
    }
    if let Some(e) = lock().entries.get_mut(id) {
        e.undelivered.retain(|q| !lost.iter().any(|kept| kept.id == q.id));
    }
    save();
}

pub fn put_back(id: &str, taken: Vec<Queued>) {
    if let Some(e) = lock().entries.get_mut(id) {
        let left = std::mem::take(&mut e.undelivered);
        e.undelivered = [taken, left].concat();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text past what a helper may have queued is refused, saying why; into
    /// an empty queue any text goes.
    #[test]
    fn text_past_the_queue_bound_is_refused_with_the_reason() {
        let mut e = entry(Provider::Claude);
        let room_for = |id: &str, e: &Entry, text: &str| room_for(id, e, text, QUEUED_MAX);
        assert!(room_for("bq-room", &e, &"x".repeat(QUEUED_MAX + 1)).is_ok(), "an empty queue takes it");
        e.queue.push("y".repeat(QUEUED_MAX - 1).as_str().into());
        assert!(room_for("bq-room", &e, "z").is_ok(), "up to the bound");
        e.queue.push("z".into());
        let refused = room_for("bq-room", &e, "w").unwrap_err();
        assert!(refused.contains("queued already"), "{refused}");
        // Luna's own words have a little room past what others may fill.
        assert!(super::room_for("bq-room", &e, "w", NOTICES_MAX).is_ok());
        e.queue.push("n".repeat(NOTICES_MAX - QUEUED_MAX).as_str().into());
        assert!(super::room_for("bq-room", &e, "w", NOTICES_MAX).is_err(), "and no more than that");
    }

    /// Text that joined a running turn on a stdin its CLI does not read
    /// counts until the CLI takes it: past the bound a send is refused, and
    /// once the CLI has taken it in there is room again.
    #[test]
    fn text_joined_on_a_stdin_never_read_counts_against_the_bound() {
        let room_for = |id: &str, e: &Entry, text: &str| room_for(id, e, text, QUEUED_MAX);
        let mut e = entry(Provider::Claude);
        let _unread = feeding(&mut e);
        let big = "j".repeat(QUEUED_MAX / 2);
        for _ in 0..2 {
            room_for("bq-fed", &e, &big).unwrap();
            assert_eq!(place(&mut e, big.as_str().into(), true, true), Placed::Joined);
        }
        assert!(e.queue.is_empty() && e.fed.len() == 2);
        assert!(room_for("bq-fed", &e, "one more").unwrap_err().contains("queued already"));
        e.fed.clear();
        assert!(room_for("bq-fed", &e, "one more").is_ok(), "taken in: room again");
    }

    /// A CLI that goes before taking anything, again and again: what it never
    /// took counts until its senders have been told of it, so the failures
    /// add up to the bound and no further, and none of the text is dropped.
    #[test]
    fn text_that_never_reached_it_counts_against_the_bound_until_it_is_collected() {
        let id = "bq-lost";
        let room_for = |id: &str, e: &Entry, text: &str| room_for(id, e, text, QUEUED_MAX);
        let mut e = entry(Provider::Claude);
        let big = "u".repeat(QUEUED_MAX / 4);
        let mut taken = 0;
        while room_for(id, &e, &big).is_ok() {
            taken += 1;
            assert!(taken <= 4, "failed starts grow without end");
            claim(&mut e);
            e.in_flight.push(Queued::new(Some("bq-sender".into()), big.clone()));
            assert!(room_for(id, &e, &"v".repeat(QUEUED_MAX)).is_err(), "a batch on its way counts too");
            sort_out_untaken(&mut e);
            e.run = None;
        }
        assert_eq!((taken, e.undelivered.len()), (4, 4), "all that was taken is kept");
        let refused = room_for(id, &e, &big).unwrap_err();
        assert!(refused.contains("never reached it") && refused.contains("luna_message_list"), "{refused}");
        lock().entries.insert(id.into(), e);
        let first = undelivered_snapshot(id, "bq-sender", false)[0].0.clone();
        assert_eq!(take_undelivered_for(id, "bq-sender", false, Some(&[first])).len(), 1);
        let e = lock().entries.remove(id).unwrap();
        assert!(room_for(id, &e, &big).is_ok(), "collected: room again");
    }

    /// Nobody collects what a deleted session sent: it leaves the helper for a
    /// file, and stays where none could be written.
    #[test]
    fn a_deleted_senders_undelivered_text_leaves_the_helper_only_once_kept() {
        let id = "bq-heir";
        let mut e = entry(Provider::Claude);
        let theirs = Queued { sender_deleted: true, ..Queued::new(Some("bq-gone".into()), "its words".into()) };
        e.undelivered = vec![theirs, Queued::new(Some("bq-here".into()), "others".into())];
        lock().entries.insert(id.into(), e);
        keep_with(id, &|_, _| false);
        assert_eq!(lock().entries[id].undelivered, ["its words", "others"]);
        keep_with(id, &|of, lost| {
            assert_eq!((of, lost.len(), lost[0].text.as_str()), (id, 1, "its words"));
            true
        });
        assert_eq!(lock().entries.remove(id).unwrap().undelivered, ["others"]);
    }

    /// Everything Luna wrote for nobody in `notes`.
    fn left_in(notes: &std::path::Path) -> String {
        let files = std::fs::read_dir(notes.join(crate::paths::id_file_name(""))).into_iter().flatten().flatten();
        files.map(|f| std::fs::read_to_string(f.path()).unwrap()).collect()
    }

    /// Text still on its way when its sender is deleted goes to the helper all
    /// the same; it goes to the file once a CLI that went first has it
    /// undelivered.
    #[test]
    fn a_deleted_senders_text_is_kept_when_it_turns_out_undelivered_later() {
        let id = "bq-late";
        let tmp = tempfile::tempdir().unwrap();
        let notes = tmp.path().join("agents");
        let mut e = entry(Provider::Claude);
        claim(&mut e);
        e.in_flight = vec![Queued::new(Some("bq-late-sender".into()), "read me later".into())];
        e.queue = vec![Queued::new(Some("bq-late-sender".into()), "the next".into())];
        lock().entries.insert(id.into(), e);
        crate::agents::with_notes_at(&notes, || {
            sender_gone("bq-late-sender");
            assert_eq!((lock().entries[id].in_flight.len(), left_in(&notes)), (1, String::new()), "still on its way");
            let mut next = String::new();
            turn_over_with(id, Some(1), |_, text| {
                next = text.into();
                Ok(())
            });
            assert_eq!(next, "the next", "what waited goes to it");
        });
        assert!(lock().entries.remove(id).unwrap().undelivered.is_empty());
        let left = left_in(&notes);
        assert!(left.contains("read me later") && !left.contains("the next"), "{left}");
    }

    /// A send that goes in only after its sender is deleted is no different.
    #[test]
    fn text_sent_as_its_sender_is_deleted_is_kept_too() {
        let (sender, id) = ("bq-leaving", "bq-stays");
        let none = serde_json::json!({});
        crate::agents::register(sender, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, none.clone());
        crate::agents::register(id, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some(sender), false, none);
        let mut e = entry(Provider::Claude);
        claim(&mut e);
        lock().entries.insert(id.into(), e);
        let marked = |text: &str| lock().entries[id].queue.iter().find(|q| q.text.ends_with(text)).expect("queued").sender_deleted;
        crate::agents::send(sender, id, "sent in time", false, None, true).unwrap();
        assert!(!marked("sent in time"));
        let stop = crate::agents::test_support::stop_at("send cleared", sender);
        let sending = std::thread::spawn(move || drop(crate::agents::send(sender, id, "under way", false, None, true)));
        stop.wait();
        crate::agents::forget(sender);
        stop.go();
        sending.join().unwrap();
        assert!(marked("sent in time") && marked("under way"));
        lock().entries.remove(id);
        crate::agents::forget(id);
    }

    /// A turn a core cut short goes on with what it had not taken in, whether
    /// its sender is still there or not; the file has it once no turn will.
    #[test]
    fn a_helper_about_to_go_on_keeps_a_deleted_senders_text() {
        let id = "bq-resumes";
        let tmp = tempfile::tempdir().unwrap();
        let notes = tmp.path().join("agents");
        let mut e = entry(Provider::Claude);
        (e.cut_short, e.resumable) = (true, true);
        e.undelivered = vec![Queued::new(Some("bq-resumes-sender".into()), "part of the task".into())];
        lock().entries.insert(id.into(), e);
        crate::agents::with_notes_at(&notes, || {
            sender_gone("bq-resumes-sender");
            assert_eq!(lock().entries[id].undelivered, ["part of the task"], "its next turn starts on it");
            assert_eq!(left_in(&notes), "");
            assert!(warn_interrupted(id, "automatic resume is off"));
        });
        assert!(lock().entries.remove(id).unwrap().undelivered.is_empty());
        assert!(left_in(&notes).contains("part of the task"));
    }

    #[test]
    fn text_joins_a_turn_with_its_stdin_open_and_goes_first_come_first_served() {
        let mut e = entry(Provider::Claude);
        let lines = feeding(&mut e);
        assert_eq!(place(&mut e, "stop at the next commit".into(), true, true), Placed::Joined);
        let line: Value = serde_json::from_str(&lines.try_recv().unwrap()).unwrap();
        assert_eq!(line["message"]["content"].as_str(), Some("stop at the next commit"));
        assert_eq!(line["uuid"].as_str(), Some(e.fed[0].id.as_str()));
        assert_eq!(e.fed[0].line.as_deref(), Some(e.fed[0].id.as_str()));
        assert!(e.queue.is_empty());

        // Something waits already: it goes behind that, not past it.
        e.queue.push("cancel the commit".into());
        assert_eq!(place(&mut e, "and this".into(), true, true), Placed::Queued);
        assert_eq!(e.queue, ["cancel the commit", "and this"]);
        assert!(lines.try_recv().is_err());
    }

    /// A turn claimed has no stdin yet: what comes then queues, and what comes
    /// once it has one must not overtake that.
    #[test]
    fn what_comes_as_a_turn_starts_is_not_overtaken_once_it_has_started() {
        let mut e = entry(Provider::Claude);
        claim(&mut e);
        assert_eq!(place(&mut e, "do A".into(), true, true), Placed::Queued, "no stdin yet");
        let lines = feeding(&mut e);
        assert_eq!(place(&mut e, "cancel A".into(), true, true), Placed::Queued);
        assert_eq!(e.queue, ["do A", "cancel A"]);
        assert!(lines.try_recv().is_err() && e.fed.is_empty());
    }

    #[test]
    fn a_notice_a_codex_turn_not_yet_started_and_a_closed_stdin_all_queue() {
        let mut e = entry(Provider::Claude);
        let _lines = feeding(&mut e);
        assert_eq!(place(&mut e, "a notice".into(), false, true), Placed::Queued, "aimed at an idle helper");
        // A Codex turn whose `turn/start` has not answered has no id to steer.
        let mut e = entry(Provider::Codex);
        let _lines = feeding(&mut e);
        e.session = Some("t".into());
        e.run.as_mut().unwrap().rpc = Some(Rpc::new(Value::Null, "the task".into(), String::new(), "c".into(), false));
        assert_eq!(place(&mut e, "text".into(), true, true), Placed::Queued);
        let mut e = entry(Provider::Claude);
        let lines = feeding(&mut e);
        drop(lines);
        assert_eq!(place(&mut e, "its writer is gone".into(), true, true), Placed::Queued);
        assert!(e.fed.is_empty() && e.queue[0].line.is_none());
    }

    /// A stop puts the text by a moment before the last of what the CLI said is read.
    #[test]
    fn its_word_arriving_after_a_stop_takes_the_text_back_off_the_undelivered() {
        let mut e = entry(Provider::Claude);
        let _lines = feeding(&mut e);
        assert_eq!(place(&mut e, "joined".into(), true, true), Placed::Joined);
        let uuid = e.fed[0].id.clone();
        stop_for_luna(&mut e);
        assert_eq!(e.undelivered, ["joined"]);
        assert!(on_claude_event(&mut e, &json!({ "type": "user", "isReplay": true, "uuid": uuid })));
        assert!(e.undelivered.is_empty());
    }

    #[test]
    fn a_stop_for_lunas_sake_keeps_what_joined_and_counts_no_turn_for_it_and_a_kill_drops_it() {
        let mut e = entry(Provider::Claude);
        let _lines = feeding(&mut e);
        assert_eq!(place(&mut e, "joined".into(), true, true), Placed::Joined);
        e.queue.push("behind it".into());
        e.turns_ended = 3;
        stop_for_luna(&mut e);
        assert_eq!(e.undelivered, ["joined", "behind it"]);
        assert!(e.fed.is_empty() && e.run.as_ref().unwrap().feed.is_none());
        assert_eq!(e.turns_ended, 4, "the one for what was queued, none for what joined");

        let mut e = entry(Provider::Claude);
        let _lines = feeding(&mut e);
        assert_eq!(place(&mut e, "joined".into(), true, true), Placed::Joined);
        e.turns_ended = 3;
        stop(&mut e);
        assert!(e.fed.is_empty() && e.undelivered.is_empty());
        assert_eq!(e.turns_ended, 3, "its sender waits on this turn's end");
    }

    /// One try more, under the same id, and then back to who sent it: a CLI that
    /// keeps going before it takes anything does not loop.
    #[test]
    fn what_a_cli_went_without_starts_the_next_turn_once() {
        let mut e = entry(Provider::Claude);
        let _lines = feeding(&mut e);
        assert_eq!(place(&mut e, "joined".into(), true, true), Placed::Joined);
        let uuid = e.fed[0].id.clone();
        e.queue.push("behind it".into());
        assert_eq!(sort_out_untaken(&mut e), ["joined"]);
        assert_eq!(e.queue, ["joined", "behind it"], "in the order they came");
        assert!(e.fed.is_empty() && e.undelivered.is_empty());

        // The next process is started on it. Its pipe taking the line retires nothing.
        reserve(&mut e);
        assert_eq!(joined(&e.in_flight), "joined\n\nbehind it");
        assert_eq!(e.in_flight[0].id, uuid, "the id it had");
        assert_eq!(e.in_flight[1].line.as_deref(), Some(uuid.as_str()), "the batch goes by the first's");

        // That one goes too.
        assert!(sort_out_untaken(&mut e).is_empty());
        assert!(e.in_flight.is_empty() && e.queue.is_empty());
        assert_eq!(e.undelivered, ["joined", "behind it"]);
    }

    #[test]
    fn what_joined_behind_a_batch_never_taken_is_not_sent_past_it() {
        let mut e = entry(Provider::Claude);
        e.in_flight = vec!["the batch".into()];
        stamp(&mut e.in_flight);
        let _lines = feeding(&mut e);
        assert_eq!(place(&mut e, "joined".into(), true, true), Placed::Joined);
        assert!(sort_out_untaken(&mut e).is_empty());
        assert_eq!(e.undelivered, ["the batch", "joined"]);
        assert!(e.queue.is_empty());
    }

    #[test]
    fn a_turn_over_takes_up_what_missed_it_and_what_the_cli_took_is_done() {
        let mut e = entry(Provider::Claude);
        let _lines = feeding(&mut e);
        assert_eq!(place(&mut e, "joined".into(), true, true), Placed::Joined);
        lock().entries.insert("missed".into(), e);
        // No spawn gets far: the folder is not there.
        lock().entries.get_mut("missed").unwrap().spec.folder = "C:\\luna-no-such-folder".into();
        turn_over("missed", Some(1));
        let e = lock().entries.remove("missed").unwrap();
        assert_eq!(e.turns_ended, 2, "the turn, and the next that could not start");
        assert_eq!(e.undelivered, ["joined"], "not dropped with the turn that could not start");
    }

    #[test]
    fn stable_ids_cross_a_core_and_an_older_file_gets_them() {
        let mut e = entry(Provider::Claude);
        let _lines = feeding(&mut e);
        assert_eq!(place(&mut e, "joined".into(), true, true), Placed::Joined);
        let uuid = e.fed[0].id.clone();
        lock().entries.insert("carried".into(), e);
        let bytes = serde_json::to_vec(&snapshot().into_iter().filter(|s| s.id == "carried").collect::<Vec<Saved>>()).unwrap();
        lock().entries.remove("carried");
        let saved: Vec<Saved> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(saved[0].fed[0].id, uuid);
        assert_eq!(saved[0].fed[0].line.as_deref(), Some(uuid.as_str()));
        let e = taken_up(saved.into_iter().next().unwrap());
        assert_eq!(e.undelivered, ["joined"]);
        assert_eq!(e.turns_ended, 1, "the turn; none for what joined it");

        let old: Queued = serde_json::from_value(json!({ "from": null, "text": "older" })).unwrap();
        assert_eq!(old.id.len(), 36);
        assert!(old.line.is_none() && !old.maybe_reached);
    }

    #[test]
    fn queued_text_a_cli_reads_as_a_command_is_asked_about_again_when_its_turn_comes() {
        use crate::agents::{forget, news_for, register};
        let mode = |m: &str| serde_json::json!({ "permissionMode": m });
        register("bq-top", Provider::Claude, "C:/p", "C:/acc/one", None, true, mode("bypassPermissions"));
        register("bq-full", Provider::Claude, "C:/p", "C:/acc/one", Some("bq-top"), true, mode("bypassPermissions"));
        register("bq-kid", Provider::Claude, "C:/p", "C:/acc/one", Some("bq-full"), false, mode("default"));
        let queued = |from: &str, text: &str| Queued::new(Some(from.to_string()), text.to_string());
        lock().entries.insert("bq-kid".into(), entry(Provider::Claude));
        // As a turn's end has it: claimed and reserved under the lock, its
        // senders asked with the lock let go.
        let reserved = |items: Vec<Queued>| {
            let mut r = lock();
            let e = r.entries.get_mut("bq-kid").unwrap();
            e.run = None;
            e.queue.extend(items);
            claim(e);
            reserve(e)
        };
        let take = |items: Vec<Queued>| settle_batch("bq-kid", reserved(items)).map(|b| b.text);

        // Taken while the helper was its sender's, and still so: it goes.
        assert_eq!(take(vec![queued("bq-full", "/project-command")]), Some("/project-command".into()));
        assert!(news_for("bq-full").is_empty());

        // Queued by a session the helper is no longer under:
        // all of it refused, whatever mode the sender runs in, no turn, the
        // claim given back, nothing kept for a resume to type in.
        register("bq-other", Provider::Claude, "C:/p", "C:/acc/one", None, true, mode("bypassPermissions"));
        assert_eq!(take(vec![queued("bq-other", "/project-command"), queued("bq-other", "! make")]), None);
        {
            let r = lock();
            let e = &r.entries["bq-kid"];
            assert!(e.run.is_none() && e.in_flight.is_empty() && e.queue.is_empty() && e.undelivered.is_empty());
        }
        // The sender hears of each, as it was told the text was taken.
        let told = news_for("bq-other");
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(told.iter().all(|l| l.contains("Text you sent to helper bq-kid did not go in")), "{told:?}");

        // Mixed: only what may go goes.
        assert_eq!(take(vec![queued("bq-other", "/project-command"), queued("bq-other", "plain words")]), Some("plain words".into()));
        forget("bq-other");

        // Its sender gone: the helper's parent now hears, without the text. Luna's own goes.
        forget("bq-full");
        assert_eq!(take(vec![queued("bq-full", "! whoami"), Queued::new(None, "a notice".into())]), Some("a notice".into()));
        let top = news_for("bq-top");
        assert_eq!(top.len(), 1, "{top:?}");
        assert!(top[0].contains("bq-full, since gone") && !top[0].contains("whoami"), "{top:?}");

        // Stopped while its senders were asked: no turn, the claim given back,
        // nobody told of a drop that did not happen.
        let res = reserved(vec![queued("bq-gone", "/x")]);
        stop(lock().entries.get_mut("bq-kid").unwrap());
        assert!(settle_batch("bq-kid", res).is_none());
        assert!(lock().entries["bq-kid"].run.is_none(), "no processless claim left behind");
        assert_eq!(news_for("bq-top").len(), 1);

        lock().entries.remove("bq-kid");
        forget("bq-kid");
        forget("bq-top");
    }

    #[test]
    fn what_lands_between_a_batch_reserved_and_its_senders_asked_is_taken_into_account() {
        let id = "rw-kid";
        let fresh = || {
            let mut e = entry(Provider::Claude);
            e.queue.push(Queued::new(None, "first".into()));
            lock().entries.insert(id.into(), e);
            let mut r = lock();
            let e = r.entries.get_mut(id).unwrap();
            claim(e);
            reserve(e)
        };

        // Killed meanwhile: the batch went with the stop, the claim goes back,
        // its turn counted as ended, and the next text is not stuck behind it.
        let res = fresh();
        let ended = lock().entries[id].turns_ended;
        stop(lock().entries.get_mut(id).unwrap());
        assert!(settle_batch(id, res).is_none());
        {
            let r = lock();
            let e = &r.entries[id];
            assert!(e.run.is_none(), "no processless claim left behind");
            assert_eq!(e.turns_ended, ended + 1);
        }

        // Killed, then sent text, which queues behind the stopped claim: that
        // turn counts as ended and the text starts the next, as after any turn.
        let res = fresh();
        let ended = lock().entries[id].turns_ended;
        stop(lock().entries.get_mut(id).unwrap());
        lock().entries.get_mut(id).unwrap().queue.push(Queued::new(None, "after the kill".into()));
        let next = settle_batch(id, res).expect("the queued text starts a turn");
        assert_eq!(next.text, "after the kill");
        {
            let r = lock();
            let e = &r.entries[id];
            assert_eq!(e.turns_ended, ended + 1, "the stopped turn is counted, the new one not yet");
            assert!(e.run.as_ref().is_some_and(|run| run.pid.is_none() && !run.stopped), "claimed afresh for it");
            assert!(e.queue.is_empty() && e.in_flight.len() == 1);
        }
        // The same while the kill is still ending what was left running: the
        // claim goes back and the queue waits for the kill to take it up.
        let res = fresh();
        {
            let mut r = lock();
            let e = r.entries.get_mut(id).unwrap();
            stop(e);
            e.ending_left = true;
            e.queue.push(Queued::new(None, "after the kill".into()));
        }
        assert!(settle_batch(id, res).is_none());
        {
            let r = lock();
            assert!(r.entries[id].run.is_none() && r.entries[id].queue.len() == 1);
        }

        // Text sent meanwhile is queued behind the claim: the batch runs, it waits.
        let res = fresh();
        lock().entries.get_mut(id).unwrap().queue.push(Queued::new(None, "later".into()));
        assert_eq!(settle_batch(id, res).map(|b| b.text).as_deref(), Some("first"));
        assert_eq!(lock().entries[id].queue, ["later"]);

        // Deleted meanwhile: nothing to settle, nothing made again.
        let res = fresh();
        lock().entries.remove(id);
        assert!(settle_batch(id, res).is_none());
        assert!(!lock().entries.contains_key(id));

        // Deleted and made again, with a claim of its own: that one is not touched.
        let res = fresh();
        lock().entries.remove(id);
        let mut e = entry(Provider::Claude);
        claim(&mut e);
        lock().entries.insert(id.into(), e);
        assert!(settle_batch(id, res).is_none());
        assert!(lock().entries[id].run.is_some(), "the new claim stays");

        lock().entries.remove(id);
    }
}
