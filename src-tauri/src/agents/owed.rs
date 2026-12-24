//! Answers owed. A caller that spawned a session or typed into it is owed the
//! turn that answers it (`Owed`), until a tool response shows it one past the
//! question (`shown`, `hand_over`) or a notice tells it.

use crate::agents::lost::{put_undelivered_back, take_undelivered_ids};
use crate::agents::read::{transcript_end, SendCursor};
use crate::agents::registry::{is_descendant, is_dev, parent_of, reg, stands, waits_on_helpers_in, Registry};
use crate::agents::said::{replies_since, request_head, Request, Status};
use crate::throttle::now_ms;
use std::collections::HashMap;

/// Text typed into a chat's terminal mid-turn is the CLI's to place: into
/// the turn that runs, or a turn of its own right after it. A turn end
/// counts as the answer to it once no turn has started this long after —
/// more than one activity sample.
pub(super) const QUEUED_GRACE_MS: u64 = 8_000;

/// Allow a few notifier samples for the transcript writer to catch up.
const LATE_TRANSCRIPT_MS: u64 = 8_000;

#[derive(Clone, Copy, Debug)]
pub(super) struct Owed {
    /// Turns over when the caller asked; the answer ends a later one.
    pub(super) baseline: u32,
    /// The caller has been told the session is stopped on a prompt.
    pub(super) told_waiting: bool,
    /// The question the caller was last told the session asks beside its
    /// work, by hash (0: none).
    pub(super) told_ask: u64,
    /// The turn count at which the answer was first seen in but held back,
    /// and when: processes still at work (BACKGROUND_GRACE_MS), no reply yet
    /// (REPLY_GRACE_MS), a turn yet to start on queued text (QUEUED_GRACE_MS).
    pub(super) held: Option<(u32, u64)>,
    /// When the notifier first found the answer in while a `wait` was out
    /// for it (see WAIT_HOLD_MS).
    pub(super) ready_at: Option<u64>,
    /// Where the session's transcript ended when the caller asked (the first
    /// of its questions still unanswered): what it said from there on is the
    /// answer, however many turns it took.
    pub(super) cursor: u64,
    /// The open request matched before a pending reply advanced the cursor.
    pub(super) request_match: Option<u32>,
    /// Asked by text typed into a chat's terminal mid-turn (see
    /// QUEUED_GRACE_MS).
    pub(super) queued: bool,
    /// Asked by text Luna held (`Held`) and typed in later: the `turnsEnded`
    /// the caller got with `held` is older than the question.
    pub(super) late: bool,
    /// A core's going stopped its turn and it has gone on by itself
    /// (`resumeOnRestart`); the caller has yet to hear.
    pub(super) resumed: bool,
    /// Identifies the interruption notice when another resume races delivery.
    pub(super) restart_rev: u64,
    /// A chat's turn asked about went with a core (`restore_chats`): it did
    /// not finish, and the caller hears so.
    pub(super) cut_short: bool,
    /// Told it is not done under a core since gone: on Windows what it had running
    /// went with that core, and its own helpers' answers come as ever.
    pub(super) job_went: bool,
    /// Text was going in as a core went, and nothing can tell whether it arrived
    /// (`went_in`): not typed again, and the caller is told.
    pub(super) unsure: bool,
    /// The caller has been told the session is not done yet. It hears again
    /// when that ends or a turn no notice started does, not of every turn; a
    /// question asked since is a new debt.
    pub(super) told_pending: bool,
    /// The turn count during which the caller was told the turn has gone quiet
    /// (QUIET_TURN_MS): once per turn.
    pub(super) told_quiet: Option<u32>,
    /// The same for a helper's turn that has answered and only waits on its
    /// background work (lines.rs `background_wait_line`): told apart, so a
    /// plain quiet notice earlier in the turn does not stand for it.
    pub(super) told_background_wait: Option<u32>,
    pub(super) wake: WakeState,
    /// Every send it stands for asked for no reply (`expectReply: false`): a turn
    /// that answers them only wakes for a status, ask, or failure.
    pub(super) no_reply: bool,
    /// Which debt this is, whatever its numbers: asked again with nothing
    /// moved since, a new one has the same baseline and cursor as the old, and
    /// what was decided about the old is not to touch it.
    pub(super) rev: u64,
    /// Generation of the transcript these offsets belong to.
    pub(super) transcript_rev: u64,
    /// Invalidates evidence about input that the CLI will retry.
    pub(super) delivery_rev: u64,
    /// Last numbered request that existed when this revision was made.
    pub(super) upto: u32,
    /// Where a lead's transcript ended at its last turn held back from the
    /// caller while its delegates worked (notifier `Settled::Skip`): what it
    /// wrote up to there waits in its report, and is no word on their end
    /// (lines.rs `wake_lead`).
    pub(super) held_to: Option<u64>,
    /// The count it was put past before its text, queued for a background
    /// helper, went onto the stdin of the process running instead
    /// (`moved_onto_stdin`): a wait going by that count, as the send
    /// returned it, goes by `baseline` (wait.rs).
    pub(super) moved_from: Option<u32>,
    /// For each of the debts this one took in, the last `SINCE_KEPT`, oldest
    /// first: the asks that came after that debt stood (`Since::rev`), which a
    /// notice built on it may be telling of as they come (`owe`). Once that
    /// one is told, these are all that is left of it (`told_before`).
    pub(super) since: [Option<Since>; SINCE_KEPT],
}

/// Notice state, independent of the cursor a caller reads its answer from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct WakeState {
    pub(super) status: Option<Status>,
    /// The last turn covered by a PLAN for the idle stall.
    pub(super) plan_through: Option<u32>,
    /// The last task (request number, or zero for a legacy debt) told
    /// about the 30-minute quiet condition.
    pub(super) quiet_task: Option<u32>,
    pub(super) task: Option<u32>,
    /// The latest turn skipped while work was still running.
    pub(super) skipped: Option<u32>,
    /// Latest ended turn before an open request's prompt was taken.
    pub(super) unused_turn: Option<u32>,
    /// A turn-end look can outrun the transcript writer. Reconsider that
    /// unused turn if more of its transcript arrives.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) unused_to: Option<(u32, u64)>,
    /// A silent or skipped turn, checked through this byte at this time.
    #[serde(skip)]
    pub(super) late_check: Option<(u32, u64, u64)>,
    /// Transcript boundary of a late status found but still to be told.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) late_status_to: Option<u64>,
    /// The older turn a merged send must still let the notifier consider.
    pub(super) after: Option<u32>,
    /// A settled idle answer, left readable from its original cursor.
    pub(super) silent: Option<u32>,
    pub(super) unread_since: Option<u64>,
    /// Transcript end of the unread text, when observed before delivery.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) unread_to: Option<u64>,
    /// The confirmed notice's text boundary, even if a pending request or
    /// a canceled read still needs an earlier transcript cursor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) reported_to: Option<u64>,
    /// Delivery expired while the caller was away. Keep the report's record
    /// through its unread deadline, including while a read can be canceled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) delivery_expired: Option<u64>,
    /// An ended turn may still have a partial transcript line when delivery
    /// expires. Hold the report until the observer can reconcile it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) reconciling: bool,
    /// Work of the session itself that a core restart would cut off.
    pub(super) job_running: bool,
}

impl WakeState {
    pub(super) fn reported(&mut self, status: Status, turn: u32) {
        if status.lasting() {
            self.status = Some(status);
            self.plan_through = None;
        } else if self.status.is_none_or(|last| !last.lasting()) {
            self.plan_through = Some(turn);
        }
    }
}

/// The debts taken in that `Owed::since` keeps what came after: a notice is
/// built on the debt as it stands, and asks merging in while it goes in take
/// seconds each.
pub(super) const SINCE_KEPT: usize = 4;

/// What a debt owes of its own past an earlier one it took in (`Owed::since`):
/// from where the first ask after that one's was asked, and whether every
/// such ask wanted no reply.
#[derive(Clone, Copy, Debug)]
pub(super) struct Since {
    rev: u64,
    cursor: u64,
    no_reply: bool,
    /// The last of the caller's requests the earlier debt covered.
    upto: u32,
}

pub(super) fn next_rev() -> u64 {
    static NEXT_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT_REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Owed {
    pub(super) fn from(baseline: u32, cursor: u64) -> Owed {
        Owed {
            rev: next_rev(),
            transcript_rev: 0,
            delivery_rev: 0,
            upto: 0,
            baseline,
            told_waiting: false,
            told_ask: 0,
            held: None,
            ready_at: None,
            cursor,
            request_match: None,
            queued: false,
            late: false,
            resumed: false,
            restart_rev: 0,
            cut_short: false,
            job_went: false,
            unsure: false,
            told_pending: false,
            told_quiet: None,
            told_background_wait: None,
            wake: WakeState::default(),
            no_reply: false,
            held_to: None,
            moved_from: None,
            since: [None; SINCE_KEPT],
        }
    }

    /// The session went on in another transcript (read.rs `moved_to`): what
    /// came after each debt taken in is read there from `from`.
    pub(super) fn rebase_since(&mut self, from: u64, generation: u64) {
        self.transcript_rev = generation;
        self.wake.unread_to = None;
        self.wake.reported_to = None;
        self.wake.late_check = None;
        self.wake.late_status_to = None;
        if self.wake.unused_to.take().is_some_and(|(ended, _)| self.wake.unused_turn == Some(ended)) {
            self.wake.unused_turn = None;
        }
        for s in self.since.iter_mut().flatten() {
            s.cursor = from;
        }
    }

    pub(super) fn active(self) -> bool {
        self.wake.delivery_expired.is_none() && self.wake.silent.is_none()
    }

    pub(super) fn watches_later_turns(self) -> bool {
        self.wake.delivery_expired.is_none() && (self.wake.plan_through.is_some() || self.cut_short || self.resumed || self.job_went)
    }

    pub(super) fn notice_baseline(self) -> u32 {
        self.wake
            .after
            .unwrap_or(self.baseline)
            .max(self.wake.skipped.unwrap_or(0))
            .max(self.wake.silent.unwrap_or(0))
            .max(self.wake.unused_turn.unwrap_or(0))
    }

    pub(super) fn with_late_transcript(mut self, ended: u32, transcript_end: impl FnOnce() -> u64) -> Self {
        if self.unused_observation().is_some_and(|(turn, checked_to)| turn == ended && transcript_end() > checked_to) {
            self.wake.unused_turn = None;
        }
        self
    }

    fn unused_observation(self) -> Option<(u32, u64)> {
        self.wake.unused_to.filter(|(turn, _)| self.wake.unused_turn == Some(*turn))
    }

    pub(super) fn note_transcript_check(&mut self, ended: u32, to: u64) {
        let (to, at) = self
            .wake
            .late_check
            .filter(|(turn, _, _)| *turn == ended)
            .map_or_else(|| (to, now_ms()), |(_, checked, at)| (checked.max(to), at));
        self.wake.late_check = Some((ended, to, at));
    }

    pub(super) fn late_transcript_cursor(self) -> Option<(u32, u64)> {
        let (turn, to, at) = self.wake.late_check?;
        (self.wake.delivery_expired.is_none()
            && (self.wake.silent == Some(turn) || self.wake.skipped == Some(turn))
            && now_ms().saturating_sub(at) < LATE_TRANSCRIPT_MS)
            .then(|| (turn, to.max(self.notice_cursor())))
    }

    pub(super) fn notice_cursor(self) -> u64 {
        self.cursor.max(self.wake.reported_to.unwrap_or(0))
    }

    pub(super) fn legacy_can_stall(self) -> bool {
        !self.no_reply && self.wake.status.is_none_or(|status| !status.lasting())
    }

    pub(super) fn quiet_target(self) -> Option<u32> {
        (!self.no_reply).then_some(self.wake.task.unwrap_or(0))
    }

    pub(super) fn cursor_after(self, rev: u64) -> Option<u64> {
        self.since.iter().flatten().find(|s| s.rev == rev).map(|s| s.cursor)
    }

    /// What is left of a debt once the caller has heard it is not done yet.
    pub(super) fn pending(baseline: u32, cursor: u64) -> Owed {
        Owed { told_pending: true, ..Owed::from(baseline, cursor) }
    }
}

/// `caller` has been handed the answer `id` gave by `turns_ended`: a turn past
/// what it asked about settles what it was owed. It has seen that count too
/// (see `seen`).
pub(super) fn shown(caller: &str, id: &str, turns_ended: u32) {
    let key = (caller.to_string(), id.to_string());
    let goes_on = take_debt(&mut reg().lock().unwrap_or_else(|e| e.into_inner()), &key, turns_ended, None);
    owed_on(key, turns_ended, goes_on);
    seen(caller, id, turns_ended);
}

/// Takes what `caller` is owed by `id` if it has been handed the answer: a turn
/// past what it asked about, or, `job_debt` being this very debt, the end of a
/// job it was told of. In one hold of the lock, so that a question asked a
/// moment later is a debt that stands. Returns whether what the session goes on
/// to say is owed on (`owed_on`), with the old debt and whether the caller
/// is above the session now, as it must still be when that debt is put in.
fn take_debt(r: &mut Registry, key: &(String, String), turns_ended: u32, job_debt: Option<u64>) -> Option<(bool, Owed, bool)> {
    let o = *r.owed.get(key)?;
    if turns_ended <= o.baseline && o.wake.silent != Some(turns_ended) && job_debt != Some(o.rev) {
        return None;
    }
    r.owed.remove(key);
    let waits = waits_on_helpers_in(r, &key.1, &key.0);
    (waits || o.resumed || o.job_went).then(|| (is_descendant(r, &key.0, &key.1), o, waits))
}

/// What a session says once its own helpers have answered it is what it was
/// asked for: still owed, past what the caller has now, as a notice's "not
/// done" leaves it. Off the lock, as this reads the transcript's length, and so
/// behind a question asked meanwhile, whose debt covers that too.
fn owed_on(key: (String, String), turns_ended: u32, goes_on: Option<(bool, Owed, bool)>) {
    owed_on_for(key, turns_ended, goes_on, None);
}

/// `owed_on` by a hand-over of the debt of rev `taken`: the one put in is said
/// to the receipt that stands for that debt in the same hold (`Receipt::put_in`),
/// so a hand-over coming in next finds them tied. Returns the one put in, by
/// `rev`: none when a question since stands there already, or when the caller
/// was above the session as its debt was taken and is not now.
fn owed_on_for(key: (String, String), turns_ended: u32, goes_on: Option<(bool, Owed, bool)>, taken: Option<u64>) -> Option<u64> {
    let (above, before, waits) = goes_on?;
    #[cfg(test)]
    super::test_support::reached("owed on", &key.0);
    let (provider, requests) = {
        let r = reg().lock().unwrap_or_else(|e| e.into_inner());
        if r.owed.contains_key(&key) {
            return None;
        }
        (r.known.get(&key.1).map(|k| k.provider), r.requests.get(&key).map(|q| q.open.clone()).unwrap_or_default())
    };
    let request_match = if let Some(provider) = provider.filter(|_| requests.len() > 1) {
        replies_since(crate::pty::manager(), &key.1, provider, before.cursor, true)
            .asked_after(requests, before.request_match)
            .last_request()
            .or(before.request_match)
    } else {
        requests.first().map(|q| q.n)
    };
    let cursor = transcript_end(&key.1);
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let r = &mut *r;
    // The person may have opened the helper as a chat since the debt was taken.
    if above && !is_descendant(r, &key.0, &key.1) {
        return None;
    }
    let rev = match r.owed.entry(key.clone()) {
        std::collections::hash_map::Entry::Vacant(v) => {
            v.insert(Owed {
                request_match,
                wake: WakeState {
                    after: None,
                    skipped: None,
                    silent: (!waits).then_some(turns_ended),
                    unread_since: None,
                    unread_to: None,
                    late_status_to: None,
                    ..before.wake
                },
                no_reply: before.no_reply,
                resumed: before.resumed,
                restart_rev: before.restart_rev,
                job_went: before.job_went,
                transcript_rev: before.transcript_rev,
                upto: before.upto,
                delivery_rev: before.delivery_rev,
                ..if waits { Owed::pending(turns_ended, cursor) } else { Owed::from(turns_ended, cursor) }
            })
            .rev
        }
        std::collections::hash_map::Entry::Occupied(_) => return None,
    };
    if let Some(x) = r.receipts.get_mut(&key).filter(|x| taken.is_some() && x.stands_for.map(|(o, _)| o.rev) == taken) {
        x.put_in = Some(rev);
    }
    Some(rev)
}

#[derive(Debug, Clone)]
pub(super) struct AnswerScope {
    debt: Owed,
    covered: Vec<u32>,
}

impl AnswerScope {
    pub(super) fn read(caller: &str, id: &str, debt: Owed, provider: crate::provider::Provider, ended: u32, to: Option<u64>) -> Self {
        let pty = crate::pty::manager();
        let requests = requests_through(caller, id, debt, ended);
        let (said, end) = super::said::written_range(pty, id, provider, debt.cursor);
        if to.is_some_and(|to| end > to) {
            return Self { debt, covered: Vec::new() };
        }
        Self::from_said(id, debt, ended, &said.asked_after(requests, debt.request_match))
    }

    pub(super) fn from_said(id: &str, debt: Owed, ended: u32, said: &super::said::Said) -> Self {
        let covered = said
            .notice_requests()
            .0
            .into_iter()
            .filter(|q| {
                q.taken
                    && (q.baseline < ended
                        || q.delivery
                            .as_deref()
                            .is_some_and(|qid| crate::background::delivery_turn(id, qid).is_some_and(|turn| turn < ended)))
            })
            .map(|q| q.n)
            .collect();
        Self { debt, covered }
    }
}

pub(super) fn hand_over_scope(
    caller: &str,
    id: &str,
    ended: u32,
    job_debt: Option<u64>,
    scope: Option<AnswerScope>,
    lost: Vec<String>,
    said: Vec<u32>,
) -> Option<impl FnOnce() + Send + 'static> {
    hand_over_of(caller, id, ended, job_debt, Some((scope, lost)), said)
}

/// The latest answer handed over to a caller about a session (`hand_over`).
#[derive(Default)]
pub(super) struct Receipt {
    n: u64,
    /// The debt it stands for, and since when: the one it took, or, taking none,
    /// the one a response just before it took, which that response's cancel may
    /// still come for (mcp.rs LATE_CANCEL) and find this one in its place.
    stands_for: Option<(Owed, std::time::Instant)>,
    /// Requests from that whole debt in case a partial undo made a new debt.
    requests: Vec<Request>,
    /// The debt of "not done yet" a hand-over put in that one's place
    /// (`owed_on`), by `rev`: what an undo takes back out.
    put_in: Option<u64>,
    /// Partial responses each own the request IDs they collected.
    partials: HashMap<u64, (std::time::Instant, Vec<Request>)>,
}

/// `shown`, for a tool response the client may yet drop unread (a cancel
/// that crosses it): returns what puts the debt and the count seen back as
/// they were. Whatever a later call has recorded meanwhile stands, and a later
/// call that handed the answer over too has delivered it: this one's response
/// being dropped then owes nothing. It says no loss of background work.
#[cfg(test)]
pub(super) fn hand_over(caller: &str, id: &str, turns_ended: u32, job_debt: Option<u64>) -> impl FnOnce() + Send + 'static {
    hand_over_said(caller, id, turns_ended, job_debt, Vec::new())
}

/// `hand_over` of a response that said the losses of turns `said` of the
/// helper's background work (`background_stopped_note`): those, and only
/// those, `caller` has had, a loss recorded since the note was made staying
/// to be said.
#[cfg(test)]
pub(super) fn hand_over_said(
    caller: &str,
    id: &str,
    turns_ended: u32,
    job_debt: Option<u64>,
    said: Vec<u32>,
) -> impl FnOnce() + Send + 'static {
    let undo = hand_over_of(caller, id, turns_ended, job_debt, None, said);
    move || {
        if let Some(undo) = undo {
            undo();
        }
    }
}

fn hand_over_of(
    caller: &str,
    id: &str,
    turns_ended: u32,
    job_debt: Option<u64>,
    expected: Option<(Option<AnswerScope>, Vec<String>)>,
    said: Vec<u32>,
) -> Option<impl FnOnce() + Send + 'static> {
    let key = (caller.to_string(), id.to_string());
    let (scope, lost) = expected.map_or((None, None), |(scope, lost)| (Some(scope), Some(lost)));
    let (taken, seen_before, receipt, goes_on, partial) = {
        let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
        let current = r.owed.get(&key).copied();
        let mut partial = None;
        if let Some(scope) = scope {
            match (scope, current) {
                (None, None) => {}
                (Some(mut scope), Some(now))
                    if scope.debt.transcript_rev == now.transcript_rev && scope.debt.delivery_rev == now.delivery_rev =>
                {
                    if let Some(lost) = &lost {
                        if let Some(qs) = r.requests.get(&key) {
                            scope.covered.extend(
                                qs.open
                                    .iter()
                                    .filter(|q| q.n <= scope.debt.upto && q.delivery.as_ref().is_some_and(|id| lost.contains(id)))
                                    .map(|q| q.n),
                            );
                        }
                    }
                    let uncovered = r.requests.get(&key).is_some_and(|qs| qs.open.iter().any(|q| !scope.covered.contains(&q.n)));
                    if now.rev != scope.debt.rev || uncovered {
                        let matches = r.requests.get(&key).is_some_and(|qs| qs.open.iter().any(|q| scope.covered.contains(&q.n)));
                        if !matches {
                            return None;
                        }
                        partial = Some((scope, now));
                    }
                    // A moved legacy debt has no request identity to collect.
                }
                _ => return None,
            }
        }
        // A call whose token no longer names its caller (a helper handed over
        // to the person since it began) takes nothing: what it read is still
        // owed to the chat the caller has become, whose notice brings it.
        if !stands(&r, caller) {
            return None;
        }
        let (now, seen_before) = (r.owed.get(&key).copied(), r.seen.get(&key).copied());
        let (n, taken, goes_on, partial) = match partial {
            Some((scope, before)) => {
                let removed = settle_requests(&mut r, &key, scope.debt, &scope.covered, turns_ended);
                if removed.is_empty() {
                    return None;
                }
                let n = next_rev();
                let receipt = r.receipts.entry(key.clone()).or_default();
                receipt.partials.retain(|_, (at, _)| at.elapsed() < crate::mcp::LATE_CANCEL);
                receipt.partials.insert(n, (std::time::Instant::now(), removed));
                (n, None, None, Some(before))
            }
            None => {
                let requests = r.requests.get(&key).map(|qs| qs.open.clone()).unwrap_or_default();
                let receipt = r.receipts.entry(key.clone()).or_default();
                receipt.n += 1;
                // Two whole responses can carry the same answer. The later
                // one's cancel takes back what the earlier response took.
                let recent = receipt.stands_for.is_some_and(|(_, at)| at.elapsed() < crate::mcp::LATE_CANCEL);
                if !(recent && now.is_none_or(|o| receipt.put_in == Some(o.rev))) {
                    receipt.stands_for = now.map(|o| (o, std::time::Instant::now()));
                    receipt.requests = requests;
                    receipt.put_in = None;
                }
                let (n, taken) = (receipt.n, receipt.stands_for.map(|(o, _)| o.rev));
                (n, taken, take_debt(&mut r, &key, turns_ended, job_debt), None)
            }
        };
        (taken, seen_before, n, goes_on, partial)
    };
    owed_on_for(key.clone(), turns_ended, goes_on, taken);
    seen(caller, id, turns_ended);
    // What never reached it goes with this response alone: any later one no
    // longer finds it, so the receipt below says nothing of it.
    let parent = parent_of(id).as_deref() == Some(caller);
    let taken = take_undelivered_ids(id, caller, parent, lost.as_deref());
    let stop_told = crate::background::losses_told(id, caller, &said);
    let id = id.to_string();
    Some(move || {
        put_undelivered_back(&id, taken);
        // Whatever the receipt below says: a later reply found the caller told
        // and did not say it again.
        crate::background::losses_untold(&id, &key.0, &stop_told);
        crate::background::save();
        let mut registry = reg().lock().unwrap_or_else(|e| e.into_inner());
        let r = &mut *registry;
        let transcript_rev = r.transcript_generations.get(&key.1).map_or(0, |(rev, _)| *rev);
        let Some(record) = r.receipts.get_mut(&key) else { return };
        if let Some(before) = partial {
            let Some((_, removed)) = record.partials.remove(&receipt) else { return };
            let current = r.owed.get(&key).copied();
            if transcript_rev == before.transcript_rev
                && current.is_none_or(|o| o.transcript_rev == before.transcript_rev)
                && !removed.is_empty()
            {
                let qs = r.requests.entry(key.clone()).or_default();
                if current.is_none() {
                    qs.open.clear();
                }
                let o = r.owed.entry(key.clone()).or_insert(before);
                restore_requests(o, before, qs, removed);
            }
        } else if record.n != receipt {
            return;
        } else if let Some(o) = record.stands_for.map(|(o, _)| o).filter(|o| transcript_rev == o.transcript_rev) {
            let put_in = record.put_in;
            let restored = std::mem::take(&mut record.requests);
            let current = r.owed.get(&key).copied();
            if current.is_some_and(|now| now.transcript_rev != o.transcript_rev) || o.upto != 0 && restored.is_empty() {
                return;
            }
            let now = r.owed.entry(key.clone()).or_insert(o);
            // What was put in the place of the debt it stands for
            // (`owed_on`) goes, and that debt is back as it was.
            if Some(now.rev) == put_in && now.delivery_rev == o.delivery_rev {
                *now = Owed { resumed: now.resumed, restart_rev: now.restart_rev, job_went: now.job_went, ..o };
            }
            if restored.is_empty() {
                now.cursor = now.cursor.min(o.cursor);
            } else {
                let qs = r.requests.entry(key.clone()).or_default();
                if current.is_none() {
                    qs.open.clear();
                }
                restore_requests(now, o, qs, restored);
            }
        }
        if r.seen.get(&key) == Some(&turns_ended) {
            match seen_before {
                Some(n) => r.seen.insert(key, n),
                None => r.seen.remove(&key),
            };
        }
        drop(registry);
        crate::background::save();
    })
}

pub(super) fn restore_requests(now: &mut Owed, before: Owed, qs: &mut Requests, mut restored: Vec<Request>) {
    restored.retain(|q| !qs.open.iter().any(|open| open.n == q.n));
    let Some(cursor) = restored.iter().map(|q| q.cursor).min() else { return };
    let baseline = restored.iter().map(|q| q.baseline).min().unwrap();
    qs.open.extend(restored);
    qs.open.sort_by_key(|q| q.n);
    now.cursor = now.cursor.min(before.cursor.max(cursor));
    now.baseline = qs.open.iter().map(|q| q.baseline).max().unwrap();
    now.upto = now.upto.max(before.upto);
    now.no_reply = qs.open.iter().all(|q| !q.reply);
    now.queued = qs.open.iter().any(|q| q.queued);
    now.wake.task = qs.open.iter().rev().find(|q| q.reply).map(|q| q.n);
    // Reopen the earlier answer without replaying a turn already reported
    // before the canceled response. A later FYI has no wake state of its own.
    let after = now.wake.after.unwrap_or(now.baseline);
    now.wake.after = Some(after.min(baseline.max(before.notice_baseline())));
    now.wake.unused_turn = now.wake.unused_turn.min(before.wake.unused_turn);
    now.wake.skipped = now.wake.skipped.min(before.wake.skipped);
    now.wake.silent = now.wake.silent.min(before.wake.silent);
    now.wake.status = now.wake.status.or(before.wake.status);
    now.wake.plan_through = now.wake.plan_through.max(before.wake.plan_through);
    now.wake.unread_since = now.wake.unread_since.or(before.wake.unread_since);
    now.wake.unread_to = now.wake.unread_to.max(before.wake.unread_to);
    now.wake.reported_to = now.wake.reported_to.max(before.wake.reported_to);
}

/// The callers `id` owes an answer, whatever turn each is owed.
pub(super) fn callers_on(r: &Registry, id: &str) -> Vec<String> {
    r.owed.iter().filter(|((_, s), o)| s == id && o.active()).map(|((c, _), _)| c.clone()).collect()
}

/// `callers_on`, for the moment helper `id`'s CLI says it stopped its
/// background work: who is to hear of that (background `stop_owed_to`).
pub fn callers_owed(id: &str) -> Vec<String> {
    callers_on(&reg().lock().unwrap_or_else(|e| e.into_inner()), id)
}

/// What a reply handed over to `caller` (a wait, read or report) says of
/// background work of helper `id`'s that was cut off, while it owes `caller`
/// an answer and that is still to be said to it (notifier lines.rs
/// `background_stopped_line`), and the turns of the losses it says: what
/// `hand_over_said` acknowledges, and nothing that came after.
pub(super) fn background_stopped_note(caller: &str, id: &str) -> (Option<String>, Vec<u32>) {
    match crate::agents::notifier::lines::background_stopped_line(id, caller) {
        Some((line, turns)) => (Some(line.trim().to_string()), turns),
        None => (None, Vec::new()),
    }
}

/// Records the turn count a tool answer showed `caller` of `id`, settling
/// nothing: the default `afterTurn` of its next `wait` once nothing is owed.
pub(super) fn seen(caller: &str, id: &str, turns_ended: u32) {
    reg().lock().unwrap_or_else(|e| e.into_inner()).seen.insert((caller.to_string(), id.to_string()), turns_ended);
    looked(id);
}

/// A full report was read from a silently settled answer. Restore the unread
/// hold if the client cancels this response and the debt is still the same.
pub(super) fn read_silent(caller: &str, id: &str, rev: u64, transcript_rev: u64) -> Option<impl FnOnce() + Send + 'static> {
    let key = (caller.to_string(), id.to_string());
    let unread_since = reg()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .owed
        .get_mut(&key)
        .filter(|o| o.rev == rev && o.transcript_rev == transcript_rev && !o.active())?
        .wake
        .unread_since
        .take()?;
    crate::background::save();
    Some(move || {
        if let Some(o) = reg()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .owed
            .get_mut(&key)
            .filter(|o| o.rev == rev && o.transcript_rev == transcript_rev && !o.active())
        {
            o.wake.unread_since.get_or_insert(unread_since);
        }
        crate::background::save();
    })
}

/// Somebody has looked at `id`, so an `autoDelete` helper counts its idle
/// time from now.
pub(super) fn looked(id: &str) {
    if let Some(a) = reg().lock().unwrap_or_else(|e| e.into_inner()).auto.get_mut(id) {
        a.idle_since = None;
    }
}

/// `caller` has asked `id` something; the answer ends a turn past `baseline`
/// and is what the session says from `cursor` on, where its transcript ended
/// before the question went in (0 for a session just spawned, whose whole
/// transcript answers its opening prompt). Asked again before an earlier
/// answer reached it, the caller is owed that one too: the cursor stays the
/// earlier one. The dev caller has no terminal to be told in.
pub(super) fn owe_from(caller: &str, id: &str, baseline: u32, cursor: u64) {
    owe(caller, id, baseline, cursor, None, None);
}

/// What a caller asked, for the debt it makes: the text (to tell later which
/// turn it started), the `requestKey` it came with, and whether it wants a reply.
pub(super) struct Asked<'a> {
    pub(super) text: &'a str,
    pub(super) key: Option<&'a str>,
    pub(super) reply: bool,
}

/// `owe_from` for a spawn's prompt or a send's text, `asked`: numbered among the
/// caller's requests to `id` (`Requests`).
pub(super) fn owe_asked(caller: &str, id: &str, baseline: u32, cursor: u64, asked: &Asked) {
    owe(caller, id, baseline, cursor, None, Some(asked));
}

#[cfg(test)]
impl From<u64> for SendCursor {
    fn from(offset: u64) -> Self {
        Self { generation: 0, offset }
    }
}

pub(super) fn owe_sent(
    caller: &str,
    id: &str,
    baseline: u32,
    cursor: SendCursor,
    handovers: Option<u64>,
    asked: &Asked,
    placement: (bool, Option<String>, bool),
) -> bool {
    super::read::transcript_path(crate::pty::manager(), id);
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let offset = r.transcript_generations.get(id).filter(|(rev, _)| *rev != cursor.generation).map_or(cursor.offset, |(_, from)| *from);
    if !owe_in(&mut r, caller, id, baseline, offset, handovers, Some(asked)) {
        return false;
    }
    let key = (caller.to_string(), id.to_string());
    let (queued, delivery, taken) = placement;
    if let Some(o) = r.owed.get_mut(&key) {
        o.queued = queued;
    }
    if let Some(q) = r.requests.get_mut(&key).and_then(|qs| qs.open.last_mut()) {
        q.queued = queued;
        q.delivery = delivery;
        q.taken = taken;
    }
    drop(r);
    crate::background::save();
    true
}

/// `owe_asked` for text a send put into a helper's queue, `handovers` being the
/// count (handover.rs `handovers_of`) taken before it went in: none if the person
/// has taken the helper over since, which took that text back out and told its
/// sender, so nothing of the chat it is now is owed; none either if it was
/// deleted since. False then.
#[cfg(test)]
pub(super) fn owe_from_at(caller: &str, id: &str, baseline: u32, cursor: u64, handovers: u64, asked: &Asked) -> bool {
    owe(caller, id, baseline, cursor, Some(handovers), Some(asked))
}

/// A caller's requests to one session, by (caller, session): how many it has
/// made, a spawn being the first, and those the debt that stands now covers,
/// oldest first. What answers which is read off them (said.rs `Said::asked`).
/// Saved with the session's ties.
#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
pub(super) struct Requests {
    pub(super) made: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) open: Vec<Request>,
}

/// The requests the debt of `caller` on `id` covers now, when one stands.
pub(super) fn requests_through(caller: &str, id: &str, owed: Owed, ended: u32) -> Vec<Request> {
    let mut requests = requests_of(caller, id);
    requests.retain(|q| q.n <= owed.upto);
    for q in &mut requests {
        q.taken |=
            q.delivery.as_deref().is_some_and(|qid| crate::background::delivery_turn(id, qid).is_some_and(|baseline| baseline < ended));
    }
    requests
}

pub(super) fn requests_of(caller: &str, id: &str) -> Vec<Request> {
    let r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let key = (caller.to_string(), id.to_string());
    if !r.owed.contains_key(&key) {
        return Vec::new();
    }
    r.requests.get(&key).map(|q| q.open.clone()).unwrap_or_default()
}

fn owe(caller: &str, id: &str, baseline: u32, cursor: u64, handovers: Option<u64>, asked: Option<&Asked>) -> bool {
    if is_dev(caller) {
        return true;
    }
    let owed = owe_in(&mut reg().lock().unwrap_or_else(|e| e.into_inner()), caller, id, baseline, cursor, handovers, asked);
    // A spawn's or a question's: a core killed now must not forget either.
    if owed {
        crate::background::save();
    }
    owed
}

pub(super) fn owe_in(
    r: &mut Registry,
    caller: &str,
    id: &str,
    baseline: u32,
    cursor: u64,
    handovers: Option<u64>,
    asked: Option<&Asked>,
) -> bool {
    if is_dev(caller) {
        return true;
    }
    // Deleted since, its count went with it (teardown.rs `forget`).
    if handovers.is_some_and(|n| !r.known.contains_key(id) || r.handovers.get(id).copied().unwrap_or(0) != n) {
        return false;
    }
    let key = (caller.to_string(), id.to_string());
    let before = r.owed.get(&key).copied();
    let asked_from = cursor;
    // A new turn answers this one; that the last was cut short has yet to be
    // said all the same.
    let (cursor, resumed) = before.map_or((cursor, false), |o| (o.cursor.min(cursor), o.resumed || o.cut_short));
    // Asked for a reply once, a debt wants one.
    let own_no_reply = asked.is_some_and(|a| !a.reply);
    let no_reply = own_no_reply && before.is_none_or(|o| o.no_reply);
    // Text can miss its turn before the send that placed it gets here (`retry_deliveries`).
    let floor = r.delivery_floors.get(&key).copied().unwrap_or(0);
    let mut wake = before.map_or_else(WakeState::default, |o| o.wake);
    if wake.delivery_expired.take().is_some() {
        wake.plan_through = None;
        wake.reconciling = false;
    }
    if !own_no_reply && asked.is_none() {
        wake.status = None;
        wake.plan_through = None;
    }
    wake.after = before.filter(|o| o.active()).map(|mut o| {
        // Merging inputs cannot make a transcript observation a permanent
        // floor. The next look still gets to check for the earlier prompt.
        if o.unused_observation().is_some() {
            o.wake.unused_turn = None;
        }
        o.notice_baseline().min(baseline.max(floor))
    });
    wake.skipped = None;
    wake.silent = None;
    wake.late_check = None;
    // The debt before may be told this very moment, by a notice that settles
    // it only as it was (notifier `settle_told`): what this ask owes of its own
    // is kept, to be all that is left once that one is told.
    // Whichever of the debts before that notice is of: the one standing now,
    // or one it took in.
    let made = r.requests.get(&key).map_or(0, |q| q.made);
    if !own_no_reply {
        wake.task = asked.map(|_| made + 1);
    }
    let mut since = [None; SINCE_KEPT];
    if let Some(o) = before {
        let mine = Since { rev: o.rev, cursor: asked_from, no_reply: own_no_reply, upto: made };
        let mut kept: Vec<Since> = o.since.iter().flatten().map(|s| Since { no_reply: s.no_reply && own_no_reply, ..*s }).collect();
        kept.push(mine);
        let over = kept.len().saturating_sub(SINCE_KEPT);
        for (slot, s) in since.iter_mut().zip(kept.into_iter().skip(over)) {
            *slot = Some(s);
        }
    }
    let request_match = before.and_then(|o| o.request_match);
    r.owed.insert(
        key.clone(),
        Owed {
            resumed,
            restart_rev: before.map_or(0, |o| o.restart_rev),
            no_reply,
            wake,
            since,
            upto: made + u32::from(asked.is_some() && (before.is_none() || r.requests.contains_key(&key))),
            told_quiet: before.and_then(|o| o.told_quiet),
            told_background_wait: before.and_then(|o| o.told_background_wait),
            request_match,
            transcript_rev: r.transcript_generations.get(id).map_or_else(|| before.map_or(0, |o| o.transcript_rev), |(rev, _)| *rev),
            job_went: before.is_some_and(|o| o.job_went),
            delivery_rev: before.map_or(0, |o| o.delivery_rev),
            ..Owed::from(baseline.max(floor), cursor)
        },
    );
    let requests = if before.is_none() {
        // What earlier debts covered has been answered.
        let requests = r.requests.entry(key).or_default();
        requests.open.clear();
        Some(requests)
    } else {
        // Older saves can have a debt with no request history. Keep that
        // whole debt unnumbered rather than assign a new number partway in.
        r.requests.get_mut(&key)
    };
    if let (Some(a), Some(requests)) = (asked, requests) {
        requests.made += 1;
        requests.open.push(Request {
            baseline: baseline.max(floor),
            cursor: asked_from,
            ..Request::new(requests.made, a.key.map(str::to_owned), request_head(a.text), a.reply)
        });
    }
    true
}

/// A notice told `caller`'s debt `told` (by `rev`) as it was before other asks
/// took it in (`Owed::since`): the debt is theirs alone now, read from where
/// the first of them was asked and wanting a reply only if one did, its
/// requests those asked since. The rest is the debt as it stands, its
/// baseline the last ask's, as any merged debt's is, and its `rev`: what was
/// decided about it since holds (`queued`, `late`, `unsure`, `cut_short`). A
/// hold was of the answer to them all, and goes. A "no reply" send that
/// crossed a notice in flight otherwise had its answer told as one to all,
/// the first told again.
pub(super) fn settle_requests(r: &mut Registry, key: &(String, String), told: Owed, covered: &[u32], ended: u32) -> Vec<Request> {
    let Some(now) =
        r.owed.get(key).copied().filter(|now| now.transcript_rev == told.transcript_rev && now.delivery_rev == told.delivery_rev)
    else {
        return Vec::new();
    };
    take_requests(r, key, now, told, covered, Some(ended))
}

pub(super) fn take_requests(
    r: &mut Registry,
    key: &(String, String),
    now: Owed,
    told: Owed,
    covered: &[u32],
    ended: Option<u32>,
) -> Vec<Request> {
    let Some(qs) = r.requests.get_mut(key) else { return Vec::new() };
    let mut taken = Vec::new();
    qs.open.retain(|q| {
        if q.n <= told.upto && covered.contains(&q.n) {
            taken.push(q.clone());
            false
        } else {
            true
        }
    });
    if let Some(first) = qs.open.first() {
        let left = r.owed.get_mut(key).unwrap();
        if !taken.is_empty() {
            // An outstanding request may have queued before words already
            // reported to the caller. Its cursor cannot replay those words.
            left.cursor = if now.wake.unread_since.is_some() { now.cursor.min(first.cursor) } else { now.cursor.max(first.cursor) };
            left.baseline = qs.open.iter().map(|q| q.baseline).max().unwrap_or(first.baseline);
            left.wake.after = qs.open.iter().map(|q| q.baseline).min();
            left.queued = qs.open.iter().any(|q| q.queued);
            left.no_reply = qs.open.iter().all(|q| !q.reply);
            left.request_match = left.request_match.filter(|n| qs.open.iter().any(|q| q.n == *n));
        }
        if let Some(ended) = ended.filter(|_| now.rev == told.rev) {
            left.wake.unused_turn = Some(left.wake.unused_turn.unwrap_or(0).max(ended));
            left.wake.unused_to = None;
            left.held = None;
            left.cut_short = false;
            left.unsure = false;
            left.told_pending = false;
            left.wake.job_running = false;
            left.wake.skipped = None;
        }
    } else if !taken.is_empty() {
        let left = r.owed.get_mut(key).unwrap();
        if left.wake.unread_since.is_some() && left.wake.unread_to.is_some() {
            left.wake.silent = Some(ended.unwrap_or_else(|| now.notice_baseline()));
            left.wake.plan_through = None;
            left.cut_short = false;
        } else {
            r.owed.remove(key);
        }
    }
    taken
}

pub(super) fn told_before(r: &mut Registry, key: &(String, String), told: u64) {
    let Some(now) = r.owed.get(key).copied() else { return };
    let Some(s) = now.since.iter().flatten().find(|s| s.rev == told).copied() else { return };
    let request_match = now.request_match.filter(|n| *n > s.upto);
    let left = Owed {
        cursor: s.cursor,
        no_reply: s.no_reply,
        wake: WakeState { after: None, ..now.wake },
        since: [None; SINCE_KEPT],
        held: None,
        request_match,
        ..now
    };
    r.owed.insert(key.clone(), left);
    if let Some(q) = r.requests.get_mut(key) {
        q.open.retain(|q| q.n > s.upto);
    }
}

/// The last count `caller` was shown for `id`, if any.
pub(super) fn last_shown(caller: &str, id: &str) -> Option<u32> {
    let r = reg().lock().unwrap_or_else(|e| e.into_inner());
    r.seen.get(&(caller.to_string(), id.to_string())).copied()
}

/// A helper goes on by itself after a core's going stopped its turn: whoever
/// is owed its answer is owed the end of the turn about to start, past the
/// `turns_ended` counted so far, and has yet to hear of it. The cursor stays:
/// the answer is all it has said since they asked.
pub fn resumed(id: &str, turns_ended: u32) {
    resumed_in(&mut reg().lock().unwrap_or_else(|e| e.into_inner()), id, turns_ended);
}

pub(super) fn resumed_in(r: &mut Registry, id: &str, turns_ended: u32) {
    let restart = next_rev();
    for (_, o) in r.owed.iter_mut().filter(|((_, s), o)| s == id && (o.active() || o.watches_later_turns())) {
        o.baseline = o.baseline.max(turns_ended);
        o.wake.after = None;
        o.resumed = true;
        o.restart_rev = restart;
        o.cut_short = false;
    }
}

/// Text that joined a background helper's turn missed it, its CLI going before
/// taking it in, and starts the next turn instead: the turn counted `turns_ended`
/// did not answer `callers`, who heard it would. Their answer lies past that count,
/// for the debt and for a wait, which may be going by an `afterTurn` from before
/// this. Nothing else about the helper changed, so nothing else is said of it. A
/// debt moved is a new one (`rev`): a notice looked up before this told of the turn
/// that missed, and neither goes out nor settles anything.
#[cfg(test)]
pub fn retried(id: &str, callers: &[String], turns_ended: u32) {
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    for caller in callers {
        retry_debt(&mut r, (caller.clone(), id.to_string()), turns_ended);
    }
}

pub fn retry_deliveries(id: &str, queued: &[crate::background::Queued], turns_ended: u32) {
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    for q in queued {
        let Some(caller) = &q.from else { continue };
        let key = (caller.clone(), id.to_string());
        let matches = |request: &Request| request.delivery.as_ref() == Some(&q.id);
        if let Some(requests) = r.requests.get_mut(&key) {
            for request in requests.open.iter_mut().filter(|request| matches(request)) {
                request.delivery_rev = next_rev();
                request.baseline = request.baseline.max(turns_ended);
                request.taken = false;
                request.told = false;
            }
        }
        if let Some(receipt) = r.receipts.get_mut(&key) {
            receipt.requests.retain(|request| !matches(request));
            for (_, requests) in receipt.partials.values_mut() {
                requests.retain(|request| !matches(request));
            }
        }
        retry_debt(&mut r, key, turns_ended);
    }
}

fn retry_debt(r: &mut Registry, key: (String, String), turns_ended: u32) {
    if let Some(o) = r.owed.get_mut(&key) {
        o.baseline = o.baseline.max(turns_ended);
        o.wake.after = None;
        o.held = None;
        o.rev = next_rev();
        o.delivery_rev = o.rev;
    }
    let floor = r.delivery_floors.entry(key).or_default();
    *floor = (*floor).max(turns_ended);
}

/// Text queued for a background helper `id`, by `Queued::id`, went onto the
/// stdin of its running process instead (background/events.rs `feed_queued`):
/// its sender's debt, put past this process as it queued, ends with this
/// process now, as one for a line that joined it does. Not while more of that
/// sender's text is queued still (`moved_onto_stdin_at`). Under this lock,
/// which goes before the background one: the send that queued it either has
/// its debt in already, or moves it here itself once in (delivery.rs `send`),
/// the move kept for it past the process's end (background `Entry::drained`);
/// and a line that goes untaken with the process is put past it again
/// (`retry_deliveries`) only after this. The count it ends past, if moved.
pub fn moved_onto_stdin(id: &str, qids: &[String]) -> Option<u32> {
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let mut moved = None;
    for qid in qids {
        let Some((from, turns_ended)) = crate::background::moved_onto_stdin_at(id, qid) else { continue };
        moved = Some(turns_ended);
        if let Some(o) = from.and_then(|caller| r.owed.get_mut(&(caller, id.to_string()))).filter(|o| o.baseline > turns_ended) {
            o.moved_from = Some(o.baseline);
            o.baseline = turns_ended;
        }
    }
    moved
}

/// Whether a turn end at `turns_ended` answers a question typed in mid-turn
/// (`Owed::queued`) by now: a turn past the one it was typed into has ended,
/// or this end has stood QUEUED_GRACE_MS with no turn begun on the text.
/// Notes when the end was first seen, for the next look.
pub(super) fn queue_settled(key: &(String, String), o: Owed, turns_ended: u32) -> bool {
    if turns_ended >= o.baseline.saturating_add(2) {
        return true;
    }
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let Some(owed) = r.owed.get_mut(key).filter(|now| now.rev == o.rev && now.transcript_rev == o.transcript_rev) else { return false };
    match owed.held {
        Some((n, at)) if n == turns_ended => now_ms().saturating_sub(at) >= QUEUED_GRACE_MS,
        _ => {
            owed.held = Some((turns_ended, now_ms()));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::notifier::{settle_told, Settled};
    use crate::agents::registry::{reg, register, resumes_on_restart, DEV_CALLER};
    use crate::agents::teardown::forget;
    use crate::agents::test_support::notice_for;
    use crate::agents::wait::wait;
    use crate::provider::Provider;

    #[test]
    fn requests_are_numbered_per_caller_and_a_debt_covers_those_since_the_last_was_answered() {
        let (c, s) = ("rn-c", "rn-s");
        let ask = |text, key| Asked { text, key, reply: true };
        let open = || requests_of(c, s).iter().map(|q| (q.n, q.key.clone())).collect::<Vec<_>>();
        owe_asked(c, s, 0, 0, &ask("the spawn's prompt", None));
        owe_asked(c, s, 1, 10, &ask("and this", Some("k")));
        assert_eq!(open(), [(1, None), (2, Some("k".to_string()))]);
        reg().lock().unwrap().owed.remove(&(c.to_string(), s.to_string()));
        assert!(open().is_empty(), "answered: none open");
        owe_asked(c, s, 2, 20, &ask("a third", None));
        assert_eq!(open(), [(3, None)], "numbered on");
        owe_from(c, s, 3, 30);
        assert_eq!(open(), [(3, None)], "text that is no request of the caller's adds none");
        forget(s);
        assert!(!reg().lock().unwrap().requests.contains_key(&(c.to_string(), s.to_string())));
    }

    #[test]
    fn an_answer_is_owed_until_the_caller_sees_a_later_turn() {
        let none = serde_json::json!({});
        register("o-parent", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, none.clone());
        register("o-child", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("o-parent"), false, none);
        let owed = || reg().lock().unwrap().owed.get(&("o-parent".to_string(), "o-child".to_string())).map(|o| o.baseline);
        owe_from("o-parent", "o-child", 1, 0);
        shown("o-parent", "o-child", 1);
        assert_eq!(owed(), Some(1), "the send itself shows the count it went in at");
        shown("o-parent", "o-child", 2);
        assert_eq!(owed(), None, "a wait or read past it settles the answer");
        owe_from(DEV_CALLER, "o-child", 0, 0);
        assert!(!reg().lock().unwrap().owed.contains_key(&(DEV_CALLER.to_string(), "o-child".to_string())));
    }

    #[test]
    fn a_chat_waits_on_its_helpers_while_they_owe_it_an_answer() {
        let waits = |id: &str| crate::agents::registry::waits_on_helpers(id, "");
        let none = serde_json::json!({});
        let acc = "C:\\acc\\anthropic\\one";
        register("ib-top", Provider::Claude, "C:\\p", acc, None, true, none.clone());
        register("ib-mid", Provider::Claude, "C:\\p", acc, Some("ib-top"), true, none.clone());
        register("ib-low", Provider::Claude, "C:\\p", acc, Some("ib-mid"), false, none.clone());
        register("ib-other", Provider::Claude, "C:\\p", acc, None, true, none.clone());
        register("ib-theirs", Provider::Claude, "C:\\p", acc, Some("ib-other"), false, none);
        let settle = |caller: &str, helper: &str| reg().lock().unwrap().owed.remove(&(caller.to_string(), helper.to_string()));

        assert!(!waits("ib-top"), "nothing owed yet");
        owe_from("ib-top", "ib-mid", 0, 0);
        assert!(waits("ib-top"), "by its helper");
        settle("ib-top", "ib-mid");
        owe_from("ib-top", "ib-low", 0, 0);
        assert!(waits("ib-top"), "by its helper's helper");
        settle("ib-top", "ib-low");
        assert!(!waits("ib-top"), "answered");

        owe_from("ib-other", "ib-theirs", 0, 0);
        assert!(!waits("ib-top"), "a helper owed to another chat is none of its");
        assert!(waits("ib-other"));
        for id in ["ib-low", "ib-mid", "ib-top", "ib-theirs", "ib-other"] {
            forget(id);
        }
    }

    #[test]
    fn asked_again_the_earlier_answer_is_still_owed() {
        let key = ("m-parent".to_string(), "m-child".to_string());
        let owed = || reg().lock().unwrap().owed.get(&key).map(|o| (o.baseline, o.cursor));
        owe_from("m-parent", "m-child", 1, 100);
        owe_from("m-parent", "m-child", 2, 300);
        assert_eq!(owed(), Some((2, 100)), "the second answer ends a later turn; both are read from the first question on");
        reg().lock().unwrap().owed.remove(&key);
        owe_from("m-parent", "m-child", 3, 500);
        assert_eq!(owed(), Some((3, 500)), "once collected, a new question starts where it went in");
    }

    #[test]
    fn a_hand_over_undone_puts_back_what_it_took() {
        let key = ("h-parent".to_string(), "h-child".to_string());
        owe_from("h-parent", "h-child", 1, 40);
        seen("h-parent", "h-child", 1);
        let undo = hand_over("h-parent", "h-child", 2, None);
        assert!(!reg().lock().unwrap().owed.contains_key(&key), "handed over");
        assert_eq!(last_shown("h-parent", "h-child"), Some(2));
        undo();
        assert_eq!(reg().lock().unwrap().owed.get(&key).map(|o| (o.baseline, o.cursor)), Some((1, 40)));
        assert_eq!(last_shown("h-parent", "h-child"), Some(1));
        // A question asked in between stands, owing the dropped answer too.
        let undo = hand_over("h-parent", "h-child", 2, None);
        owe_from("h-parent", "h-child", 2, 90);
        seen("h-parent", "h-child", 2);
        undo();
        assert_eq!(reg().lock().unwrap().owed.get(&key).map(|o| (o.baseline, o.cursor)), Some((2, 40)));
        reg().lock().unwrap().owed.remove(&key);
    }

    /// A wait, read or report that hands an answer over says that the helper's
    /// CLI stopped its background work, and has said it to that caller alone;
    /// a reply that never reached it has not, whatever came of the others' and
    /// of a stop since.
    #[test]
    fn a_reply_handed_over_carries_a_cut_off_and_a_cancel_takes_that_back() {
        use crate::background::{background_stopped, background_stopped_for};
        let (id, a, b) = ("hb-child", "hb-parent", "hb-peer");
        crate::background::idle_for_test(id, Provider::Claude, 3, false);
        crate::background::background_stopped_for_test(id, &[a, b]);
        owe_from(a, id, 2, 0);
        owe_from(b, id, 2, 0);
        let said = |c: &str| background_stopped_note(c, id).1;
        let note = background_stopped_note(a, id).0.expect("said while it holds");
        assert!(note.starts_with("Its CLI stopped the subagents") && note.contains("uncommitted"), "{note}");
        let undo_a = hand_over_said(a, id, 3, None, said(a));
        assert_eq!(background_stopped_note(a, id).0, None, "said to the parent");
        assert!(background_stopped_for(id, b), "not yet to the other caller");
        let undo_b = hand_over_said(b, id, 3, None, said(b));
        assert!(!background_stopped(id), "both have had it");
        // Both replies dropped, the parent's first: each undo takes back its
        // own caller alone, never the other's as it stood then.
        undo_a();
        assert!(background_stopped_for(id, a) && !background_stopped_for(id, b), "the peer's reply still stands");
        undo_b();
        assert!(background_stopped_for(id, a), "the peer's undo leaves the parent untold");
        assert!(background_stopped_for(id, b));
        // Told to both again; the parent's reply is dropped only after a stop
        // at the end of a later turn has been told to it: that one stands.
        let undo_a = hand_over_said(a, id, 3, None, said(a));
        drop(hand_over_said(b, id, 3, None, said(b)));
        assert!(!background_stopped(id));
        crate::background::idle_for_test(id, Provider::Claude, 4, false);
        crate::background::background_stopped_for_test(id, &[a, b]);
        owe_from(a, id, 3, 0);
        owe_from(b, id, 3, 0);
        drop(hand_over_said(a, id, 4, None, said(a)));
        undo_a();
        assert!(!background_stopped_for(id, a), "told of the later stop, which the undo leaves alone");
        assert!(background_stopped_for(id, b), "and the later stop is still to be told to the peer");
        crate::background::gone_for_test(id);
        reg().lock().unwrap().owed.retain(|(_, s), _| s != id);
    }

    /// A reply put together with one loss in it, handed over after another
    /// came in (a `wait_many` that waited on other helpers meanwhile): the one
    /// it said is told, the later one still to be said, and said alone.
    #[test]
    fn a_reply_acknowledges_the_losses_it_said_and_no_later_one() {
        let (id, a) = ("hx-child", "hx-parent");
        crate::background::idle_for_test(id, Provider::Claude, 3, false);
        crate::background::loss_for_test(id, 3, &[a], &["Implement slice A"]);
        owe_from(a, id, 2, 0);
        let (note, said) = background_stopped_note(a, id);
        let note = note.expect("said while it holds");
        assert!(note.contains("\"Implement slice A\"") && said == [3], "{note}");
        crate::background::loss_for_test(id, 4, &[a], &["Implement slice B"]);
        drop(hand_over_said(a, id, 3, None, said));
        owe_from(a, id, 3, 0);
        let (later, said) = background_stopped_note(a, id);
        let later = later.expect("the later loss is still to be said");
        assert!(later.contains("\"Implement slice B\"") && !later.contains("slice A") && said == [4], "{later}");
        drop(hand_over_said(a, id, 4, None, said));
        assert!(!crate::background::background_stopped(id));
        crate::background::gone_for_test(id);
        reg().lock().unwrap().owed.retain(|(_, s), _| s != id);
    }

    /// `codex exec` 0.167.2 interrupted the subagent a Codex helper's turn
    /// spawned as that turn ended, and exited 0. Its parent hears so in the
    /// words for that, with the answer; a caller who asked after it does not.
    #[test]
    fn a_codex_helpers_subagent_cut_off_at_its_turn_end_is_told() {
        let (id, parent, later) = ("cx-child", "cx-parent", "cx-later");
        let root = std::env::temp_dir().join(format!("luna-cx-cut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let t0 = now_ms() - 60_000;
        let (thread, kid) = (format!("cxp{t0}"), format!("cxk{t0}"));
        crate::codex::session::cut_off_pair_for_test(&root, t0, &thread, &kid, true);
        register(parent, Provider::Codex, ".", "acc", None, true, serde_json::json!({}));
        register(id, Provider::Codex, ".", &root.to_string_lossy(), Some(parent), true, serde_json::json!({ "background": true }));
        crate::background::codex_in_turn_for_test(id, &root.to_string_lossy(), &thread, t0);
        owe_from(parent, id, 0, 0);
        crate::background::turn_over_for_test(id, Some(0));
        let (note, said) = background_stopped_note(parent, id);
        let note = note.expect("the parent is told");
        assert!(note.starts_with("1 subagent ended with its turn without finishing; their work is not done."), "{note}");
        assert!(note.contains("waiting for any subagent it spawns"), "{note}");
        owe_from(later, id, 1, 0);
        assert_eq!(background_stopped_note(later, id).0, None, "it asked after that turn");
        drop(hand_over_said(parent, id, 1, None, said));
        assert!(!crate::background::background_stopped(id), "everyone it concerned has had it");
        crate::background::gone_for_test(id);
        forget(id);
        forget(parent);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_dropped_response_does_not_take_back_what_a_later_call_delivered() {
        let key = ("hr-parent".to_string(), "hr-child".to_string());
        owe_from("hr-parent", "hr-child", 1, 40);
        let dropped = hand_over("hr-parent", "hr-child", 2, None);
        let read = hand_over("hr-parent", "hr-child", 2, None);
        dropped();
        assert!(!reg().lock().unwrap().owed.contains_key(&key), "the later read delivered it");
        assert_eq!(last_shown("hr-parent", "hr-child"), Some(2));
        read();
        forget("hr-parent");
        forget("hr-child");
    }

    /// Two responses on one answer, both dropped, in either order: the earlier
    /// one's undo leaves the debt to the later, which puts back what the earlier
    /// took, so the answer is still owed.
    #[test]
    fn two_responses_dropped_leave_the_answer_owed() {
        for (pair, earlier_first) in [("hd-a", true), ("hd-b", false)] {
            let (caller, child) = (format!("{pair}-parent"), format!("{pair}-child"));
            let key = (caller.clone(), child.clone());
            owe_from(&caller, &child, 1, 40);
            let earlier = hand_over(&caller, &child, 2, None);
            let later = hand_over(&caller, &child, 2, None);
            if earlier_first {
                earlier();
                later();
            } else {
                later();
                earlier();
            }
            assert_eq!(reg().lock().unwrap().owed.get(&key).map(|o| (o.baseline, o.cursor)), Some((1, 40)), "neither reached it");
            reg().lock().unwrap().owed.remove(&key);
            forget(&caller);
            forget(&child);
        }
    }

    #[test]
    fn canceling_a_whole_wait_reopens_the_earlier_reply_across_an_fyi() {
        let (caller, id) = ("whole-wait-caller", "whole-wait-helper");
        let key = (caller.into(), id.into());
        owe_asked(caller, id, 0, 10, &Asked { text: "Get the answer", key: None, reply: true });
        let debt = reg().lock().unwrap().owed[&key];
        let cancel = hand_over_scope(caller, id, 1, None, Some(AnswerScope { debt, covered: vec![1] }), vec![], vec![]).unwrap();
        owe_asked(caller, id, 1, 100, &Asked { text: "For your information", key: None, reply: false });
        assert!(reg().lock().unwrap().owed[&key].no_reply);
        cancel();
        let r = reg().lock().unwrap();
        let o = r.owed[&key];
        assert!(!o.no_reply && o.active());
        assert_eq!((o.baseline, o.notice_baseline(), o.cursor, o.quiet_target()), (1, 0, 10, Some(1)));
        assert_eq!(r.requests[&key].open.iter().map(|q| (q.n, q.reply)).collect::<Vec<_>>(), [(1, true), (2, false)]);
        drop(r);
        forget(caller);
        forget(id);
    }

    #[test]
    fn two_canceled_partial_waits_each_restore_the_requests_they_collected() {
        for first_cancel_first in [true, false] {
            let (caller, id) = ("partial-wait-caller", "partial-wait-helper");
            let key = (caller.into(), id.into());
            register(id, Provider::Claude, "C:/p", "C:/acc/one", Some(caller), false, serde_json::json!({}));
            for (i, text) in ["first", "second", "third"].into_iter().enumerate() {
                owe_asked(caller, id, i as u32, 10 * i as u64, &Asked { text, key: None, reply: true });
            }
            let debt = || reg().lock().unwrap().owed[&key];
            let open = || requests_of(caller, id).into_iter().map(|q| q.n).collect::<Vec<_>>();
            let sample = debt();
            let collect = |debt, covered, ended| {
                hand_over_scope(caller, id, ended, None, Some(AnswerScope { debt, covered }), vec![], vec![]).unwrap()
            };
            let first = collect(sample, vec![1], 1);
            let second = collect(sample, vec![2], 2);
            assert_eq!(open(), [3]);
            if first_cancel_first {
                first();
                assert_eq!(open(), [1, 3]);
                second();
            } else {
                second();
                assert_eq!(open(), [2, 3]);
                first();
            }
            assert_eq!(open(), [1, 2, 3]);
            assert_eq!((debt().notice_baseline(), debt().cursor), (0, 0));
            drop(collect(debt(), vec![1, 2, 3], 3));
            assert!(!reg().lock().unwrap().owed.contains_key(&key));
            forget(caller);
            forget(id);
        }
    }

    #[test]
    fn cancel_restores_only_requests_whose_own_delivery_has_not_retried() {
        let (caller, id) = ("partial-retry-caller", "partial-retry-helper");
        register(id, Provider::Claude, "C:/p", "C:/acc/one", Some(caller), false, serde_json::json!({}));
        let queued = ["first", "second", "third"].map(|text| crate::background::Queued::new(Some(caller.into()), text.into()));
        for (index, q) in queued.iter().enumerate() {
            assert!(owe_sent(
                caller,
                id,
                index as u32,
                (index as u64 * 10).into(),
                None,
                &Asked { text: &q.text, key: None, reply: true },
                (false, Some(q.id.clone()), true)
            ));
        }
        let key = (caller.into(), id.into());
        let debt = reg().lock().unwrap().owed[&key];
        let cancel = hand_over_scope(caller, id, 2, None, Some(AnswerScope { debt, covered: vec![1, 2] }), vec![], vec![]).unwrap();
        // Request 2's old delivery cannot come back with the receipt, and
        // request 3's retry cannot make request 1 lose its pending answer.
        retry_deliveries(id, &queued[1..], 3);
        cancel();
        let open = requests_of(caller, id);
        assert_eq!(open.iter().map(|q| (q.n, q.baseline, q.taken)).collect::<Vec<_>>(), [(1, 0, true), (3, 3, false)]);
        let left = reg().lock().unwrap().owed[&key];
        assert_eq!((left.notice_baseline(), left.cursor), (0, 0));
        forget(caller);
        forget(id);
    }

    #[test]
    fn a_queued_question_settles_after_a_later_turn_or_the_grace() {
        let key = ("q-parent".to_string(), "q-child".to_string());
        owe_from("q-parent", "q-child", 4, 0);
        let o = || reg().lock().unwrap().owed.get(&key).copied().unwrap();
        assert!(!queue_settled(&key, o(), 5), "the turn it was typed into may be followed by its own");
        assert!(!queue_settled(&key, o(), 5), "not yet");
        reg().lock().unwrap().owed.get_mut(&key).unwrap().held = Some((5, now_ms() - QUEUED_GRACE_MS));
        assert!(queue_settled(&key, o(), 5), "no turn began on it in the grace");
        assert!(queue_settled(&key, o(), 6), "a turn past the running one ended");
        reg().lock().unwrap().owed.remove(&key);
    }

    #[test]
    fn a_question_asked_since_makes_a_new_debt() {
        owe_from("nd-a", "nd-b", 1, 10);
        reg().lock().unwrap().owed.insert(("nd-a".into(), "nd-b".into()), Owed::pending(2, 20));
        owe_from("nd-a", "nd-b", 3, 30);
        let o = reg().lock().unwrap().owed.remove(&("nd-a".to_string(), "nd-b".to_string())).unwrap();
        assert!(!o.told_pending, "this one may be told it is not done, once");
        assert_eq!((o.baseline, o.cursor), (3, 20));
    }

    #[test]
    fn only_a_job_ending_or_a_later_turn_settles_a_caller_told_it_is_not_done() {
        let key = ("js-a".to_string(), "js-b".to_string());
        let owed = || reg().lock().unwrap().owed.get(&key).copied();
        let told = Owed::pending(3, 0);
        reg().lock().unwrap().owed.insert(key.clone(), told);
        // A wait with an `afterTurn` from before the notice hands over a turn
        // the caller was told of: the job's end is still to come.
        drop(hand_over("js-a", "js-b", 3, None));
        assert!(owed().is_some_and(|o| o.told_pending), "still owed");
        drop(hand_over("js-a", "js-b", 3, Some(told.rev)));
        assert!(owed().is_none(), "the job's end, with no turn past it");
        reg().lock().unwrap().owed.insert(key.clone(), Owed::pending(3, 0));
        drop(hand_over("js-a", "js-b", 4, None));
        assert!(owed().is_none(), "a later turn, as ever");
    }

    #[test]
    fn a_question_asked_meanwhile_outlives_what_was_decided_about_the_last_one() {
        let key = ("rv-a".to_string(), "rv-b".to_string());
        let owed = || reg().lock().unwrap().owed.get(&key).copied();
        // A wait saw the job end on the debt it knew; the caller has asked again.
        let old = Owed::pending(3, 0);
        reg().lock().unwrap().owed.insert(key.clone(), old);
        owe_from("rv-a", "rv-b", 3, 0);
        let new = owed().unwrap();
        assert_ne!(new.rev, old.rev, "the same numbers, another debt");
        drop(hand_over("rv-a", "rv-b", 3, Some(old.rev)));
        assert_eq!(owed().map(|o| o.rev), Some(new.rev), "the new question stands");
        // A notice about the old one went in meanwhile: nor does that take it.
        settle_told(&mut reg().lock().unwrap(), key.clone(), Settled::Answered, &old);
        assert_eq!(owed().map(|o| o.rev), Some(new.rev));
        settle_told(&mut reg().lock().unwrap(), key.clone(), Settled::Pending(9, 9, None, None, false), &old);
        assert_eq!(owed().map(|o| (o.rev, o.baseline)), Some((new.rev, 3)));
        settle_told(&mut reg().lock().unwrap(), key.clone(), Settled::Waiting(None), &old);
        assert!(!owed().unwrap().told_waiting);
        // The one it told of it settles, and a debt a wait took stays gone.
        settle_told(&mut reg().lock().unwrap(), key.clone(), Settled::Answered, &new);
        assert!(owed().is_none());
        settle_told(&mut reg().lock().unwrap(), key.clone(), Settled::Pending(9, 9, None, None, false), &new);
        assert!(owed().is_none(), "a notice does not bring back what a wait handed over");
    }

    #[test]
    fn taking_a_debt_and_owing_on_leave_a_new_question_alone() {
        let none = serde_json::json!({});
        register("tk-top", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, none.clone());
        register("tk-mid", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("tk-top"), true, none.clone());
        register("tk-low", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("tk-mid"), false, none);
        let key = ("tk-top".to_string(), "tk-mid".to_string());
        owe_from("tk-mid", "tk-low", 0, 0);
        owe_from("tk-top", "tk-mid", 0, 0);
        let goes_on = take_debt(&mut reg().lock().unwrap(), &key, 1, None);
        assert!(goes_on.is_some(), "its own helper has yet to answer it");
        assert!(!reg().lock().unwrap().owed.contains_key(&key), "taken in the one hold of the lock");
        // A question between the taking and the owing on is the debt from here.
        owe_from("tk-top", "tk-mid", 1, 50);
        let asked = reg().lock().unwrap().owed.get(&key).copied().unwrap();
        owed_on(key.clone(), 1, goes_on);
        let now = reg().lock().unwrap().owed.get(&key).copied().unwrap();
        assert_eq!((now.rev, now.told_pending), (asked.rev, false));
        for id in ["tk-low", "tk-mid", "tk-top"] {
            forget(id);
        }
    }

    /// A hand-over that found its session waiting on its own helpers put a debt
    /// of "not done yet" in place of the one it took: dropped, the one it took is
    /// back as it was, not that one with its cursor moved.
    #[test]
    fn a_hand_over_undone_puts_back_the_debt_it_took_not_the_one_it_owed_on() {
        let none = serde_json::json!({});
        register("uo-top", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, none.clone());
        register("uo-mid", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("uo-top"), true, none.clone());
        register("uo-low", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("uo-mid"), false, none);
        let key = ("uo-top".to_string(), "uo-mid".to_string());
        owe_from("uo-mid", "uo-low", 0, 0);
        owe_from("uo-top", "uo-mid", 0, 30);
        let asked = reg().lock().unwrap().owed.get(&key).copied().unwrap();
        let undo = hand_over("uo-top", "uo-mid", 1, None);
        let put_in = reg().lock().unwrap().owed.get(&key).copied().unwrap();
        assert!(put_in.told_pending && put_in.rev != asked.rev, "owed on, as its helper has yet to answer it");
        undo();
        let back = reg().lock().unwrap().owed.get(&key).copied().unwrap();
        assert_eq!((back.rev, back.baseline, back.cursor, back.told_pending), (asked.rev, 0, 30, false));
        // Two on it, both dropped: the later found only what the earlier put in.
        let earlier = hand_over("uo-top", "uo-mid", 1, None);
        let later = hand_over("uo-top", "uo-mid", 1, None);
        earlier();
        later();
        let back = reg().lock().unwrap().owed.get(&key).copied().unwrap();
        assert_eq!((back.rev, back.baseline, back.cursor, back.told_pending), (asked.rev, 0, 30, false), "the one asked, as it was");
        for id in ["uo-low", "uo-mid", "uo-top"] {
            forget(id);
        }
    }

    #[test]
    fn reading_a_turn_does_not_acknowledge_a_separate_restart_interruption() {
        let key = ("read-restart-caller".to_string(), "read-restart-helper".to_string());
        owe_from(&key.0, &key.1, 1, 0);
        reg().lock().unwrap().owed.get_mut(&key).unwrap().resumed = true;
        shown(&key.0, &key.1, 2);
        let o = reg().lock().unwrap().owed[&key];
        assert!(!o.active() && o.resumed && o.watches_later_turns());
        settle_told(&mut reg().lock().unwrap(), key.clone(), Settled::Resumed, &o);
        assert!(!reg().lock().unwrap().owed[&key].watches_later_turns());
        forget(&key.1);
        forget(&key.0);
    }

    #[test]
    fn a_helper_that_resumed_owes_the_end_of_that_turn_and_says_so_once() {
        let none = serde_json::json!({ "resumeOnRestart": true });
        register("rs-child", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("rs-parent"), false, none);
        assert!(resumes_on_restart("rs-child"));
        assert!(!resumes_on_restart("nobody"));
        crate::background::take_up_for_test("rs-child", "C:\\p", 3, &[], None);
        owe_from("rs-parent", "rs-child", 3, 40);
        // The stopped turn is counted (4); the answer ends the one started past it.
        resumed("rs-child", 4);
        let key = ("rs-parent".to_string(), "rs-child".to_string());
        let owed = || reg().lock().unwrap().owed.get(&key).copied().unwrap();
        assert_eq!((owed().baseline, owed().cursor), (4, 40), "all it has said since asked, up to the end of the new turn");
        let (line, how) = notice_for("rs-parent", "rs-child", 4);
        assert!(matches!(how, Settled::Resumed));
        assert!(line.unwrap().contains("resumed automatically"));
        owe_from("rs-parent", "rs-child", 4, 90);
        assert!(owed().resumed && owed().cursor == 40, "asked again before the notice went, it still has to go");
        crate::background::remove("rs-child");
        forget("rs-child");
    }

    /// Text that missed the turn it joined: its sender's answer lies past that
    /// turn, for a wait going by an `afterTurn` from before that too, and it hears
    /// nothing of a restart that did not happen.
    #[test]
    fn text_that_missed_its_turn_moves_its_senders_answer_and_only_that() {
        let (a, b, id) = ("rt-sender", "rt-other", "rt-helper");
        register(a, Provider::Claude, "C:\\p", "C:\\acc\\one", None, true, serde_json::json!({}));
        crate::background::test_helper(a, "C:\\acc\\one", None, false);
        crate::background::idle_for_test(id, Provider::Claude, 1, false);
        register(id, Provider::Claude, "C:\\p", "C:\\acc\\one", Some(a), false, serde_json::json!({}));
        owe_from(a, id, 0, 7);
        owe_from(b, id, 0, 7);
        retried(id, &[a.to_string()], 1);
        let owed = |who: &str| reg().lock().unwrap().owed.get(&(who.to_string(), id.to_string())).copied().unwrap();
        assert_eq!(owed(a).baseline, 1);
        assert!(!owed(a).resumed && !owed(a).cut_short, "no core went");
        assert_eq!(owed(a).cursor, 7, "all it says from where it was asked is the answer");
        assert_eq!(owed(b).baseline, 0, "another's question stands as it was");

        // It went on to stop on a permission: that is no end of the turn it asked about.
        crate::background::in_turn_for_test(id);
        crate::background::hold_for_test(id);
        let w = wait(a, id, "turn_done", 2, Some(0), None, &crate::mcp::Call::new()).unwrap();
        assert_eq!(w.outcome, "waiting", "not `turn_done`, though the count is past the 0 it asked for");
        assert_eq!(owed(a).baseline, 1, "and still owed");

        // The turn it did start ends, and that is the answer.
        crate::background::turn_ended_for_test(id);
        let w = wait(a, id, "turn_done", 2, Some(0), None, &crate::mcp::Call::new()).unwrap();
        assert_eq!(w.outcome, "turn_done");
        forget(id);
        crate::background::gone_for_test(id);
        crate::background::gone_for_test(a);
        forget(a);
    }

    /// A send can be held up after placing its text, for as long as a save takes:
    /// the CLI goes meanwhile, and the debt comes in behind `retried`.
    #[test]
    fn a_debt_recorded_after_a_retry_lies_past_it() {
        let (a, id) = ("rd-sender", "rd-helper");
        register(a, Provider::Claude, "C:\\p", "C:\\acc\\one", None, true, serde_json::json!({}));
        retried(id, &[a.to_string()], 1);
        owe_from(a, id, 0, 7);
        let key = (a.to_string(), id.to_string());
        assert_eq!(reg().lock().unwrap().owed.get(&key).unwrap().baseline, 1);
        forget(id);
        forget(a);
    }

    /// A chat counts on from the helper it was: a floor and a debt from then go by
    /// the same count as the turns it has from now on.
    #[test]
    fn a_helper_opened_as_a_chat_keeps_its_turn_count() {
        let (a, id) = ("pc-sender", "pc-helper");
        let none = serde_json::json!({});
        register(a, Provider::Claude, "C:\\p", "C:\\acc\\one", None, true, none.clone());
        register(id, Provider::Claude, "C:\\p", "C:\\acc\\one", Some(a), false, none);
        crate::background::idle_for_test(id, Provider::Claude, 9, false);
        retried(id, &[a.to_string()], 9);
        crate::background::background_promote(id.to_string()).unwrap();
        assert_eq!(crate::background::background_promoted(id.to_string(), None), Ok(true));
        assert!(!crate::background::has(id));
        assert_eq!(crate::activity::turns_counted(id), Some(9), "not 0, which a floor of 9 would wait past for nine turns");
        crate::activity::between_turns_for_test(id);
        assert_eq!(crate::activity::turn_state(id).map(|t| t.turns_ended), Some(9));
        forget(id);
        forget(a);
    }
}
