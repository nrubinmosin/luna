//! The hooks other modules' tests drive helpers through, and the helpers this
//! module's own tests share.

use super::*;

/// Whom it is told it answers to, for the tests of its passing to another.
#[cfg(test)]
pub fn told_parent_for_test(id: &str) -> Option<String> {
    lock().entries.get(id)?.spec.parent.clone()
}

/// Its next turn's parent, as a spawn sets it: no change of the registry's
/// written before.
#[cfg(test)]
pub fn set_parent_for_test(id: &str, parent: Option<String>) {
    let mut r = lock();
    r.parent_changes.remove(id);
    if let Some(e) = r.entries.get_mut(id) {
        e.spec.parent = parent;
    }
}

/// The texts queued for its next turn, in order.
#[cfg(test)]
pub fn queued_for_test(id: &str) -> Vec<String> {
    lock().entries.get(id).map(|e| e.queue.iter().map(|q| q.text.clone()).collect()).unwrap_or_default()
}

/// Being opened as a chat by the person, or not: an opening that never lapses.
/// Tests run side by side, and one that lapses openings (`lapse_openings`, by
/// way of `activity`) at the real time would take back one begun at 0, the
/// default, past PROMOTE_TIMEOUT_MS since.
#[cfg(test)]
pub fn promoting_for_test(id: &str, on: bool) {
    let mut r = lock();
    let e = r.entries.get_mut(id).unwrap();
    e.promoting = on;
    e.promoting_since = u64::MAX;
    e.promoting_at = std::time::Instant::now() + std::time::Duration::from_secs(24 * 3600);
}

/// A turn of its runs.
#[cfg(test)]
pub fn set_running_for_test(id: &str) {
    lock().entries.get_mut(id).unwrap().run = Some(Run::claimed(None, 0));
}

/// Text queued for its next turn with no turn running, as `turn_over` leaves
/// it for a moment.
#[cfg(test)]
pub fn queue_for_test(id: &str, text: &str) {
    lock().entries.get_mut(id).unwrap().queue.push(Queued::from(text));
}

/// The same for one the last core cut off, as if it had gone on since.
#[cfg(test)]
pub(crate) fn queued_since_for_test(id: &str, text: &str) {
    lock().entries.get_mut(id).unwrap().cut_short = false;
    queue_for_test(id, text);
}

#[cfg(test)]
pub fn fail_next_launch_for_test(id: &str, queued: Queued) {
    lock().entries.get_mut(id).unwrap().queue.push(queued);
    fail_queued_launch_for_test(id);
}

#[cfg(test)]
pub(crate) fn fail_queued_launch_for_test(id: &str) {
    turn_over_with(id, Some(0), |id, _| run_turn_with(id, None, || Err("Launch failed before the prompt opened".into())));
}

/// A turn begins on what is queued, as `turn_over` starts the next.
#[cfg(test)]
pub fn start_queued_for_test(id: &str) {
    let mut r = lock();
    let e = r.entries.get_mut(id).unwrap();
    e.in_flight = std::mem::take(&mut e.queue);
}

/// Its turn ended without its stdin taking anything, as a CLI gone first leaves it.
#[cfg(test)]
pub fn turn_ended_for_test(id: &str) {
    turn_over(id, Some(1));
}

/// Luna has stopped its turn's process (`Run::luna_stopped`), its exit to come.
#[cfg(test)]
pub(crate) fn luna_stopped_for_test(id: &str) {
    if let Some(run) = lock().entries.get_mut(id).and_then(|e| e.run.as_mut()) {
        run.luna_stopped = true;
    }
}

/// Its turn's process has exited, as the thread that waits on it marks it
/// before its pipes are drained and its turn is over (run.rs).
#[cfg(test)]
pub(crate) fn run_exited_for_test(id: &str) {
    if let Some(run) = lock().entries.get_mut(id).and_then(|e| e.run.as_mut()) {
        run.exited = true;
    }
}

/// Its turn's process exited with `code` (None: killed), as its reader finds it.
#[cfg(test)]
pub(crate) fn exited_for_test(id: &str, code: Option<i32>) {
    turn_over(id, code);
}

/// It stops on a permission, as an ask its CLI made on its stdout holds it.
#[cfg(test)]
pub fn hold_for_test(id: &str) {
    let ask = Ask::from_claude_tool("Bash", &json!({ "command": "x" }));
    lock().entries.get_mut(id).unwrap().held.push_back(Held {
        serial: 1,
        ask,
        input: Value::Null,
        covers: Value::Null,
        tool_use_id: None,
        answer: None,
        reply: None,
    });
}

/// It holds a permission for a call of `input`, under an id of its own: that id.
#[cfg(test)]
pub(crate) fn hold_permission_for_test(id: &str, input: Value) -> String {
    let mut r = lock();
    let serial = r.next_serial;
    r.next_serial += 1;
    r.asked.insert(serial, id.into());
    let ask = Ask { id: Some(ask_id_of(serial)), ..Ask::from_claude_tool("Bash", &input) };
    r.entries.get_mut(id).unwrap().held.push_back(Held {
        serial,
        ask,
        input,
        covers: Value::Null,
        tool_use_id: None,
        answer: None,
        reply: None,
    });
    ask_id_of(serial)
}

/// `hold_permission_for_test` for a file change of Codex's, by what it covers.
#[cfg(test)]
pub(crate) fn hold_patch_for_test(id: &str, covers: Value) -> String {
    let ask_id = hold_permission_for_test(id, json!({}));
    let mut r = lock();
    let h = r.entries.get_mut(id).unwrap().held.back_mut().unwrap();
    (h.ask.tool, h.covers) = (Some(PATCH.into()), covers);
    ask_id
}

/// What the permission `ask_id` was answered with, still held as nothing
/// waits on it here.
#[cfg(test)]
pub(crate) fn held_answer_for_test(id: &str, ask_id: &str) -> Option<Value> {
    lock().entries.get(id)?.held.iter().find(|h| h.ask.id.as_deref() == Some(ask_id))?.answer.clone()
}

/// A helper let run unrestricted or not (`Spec::unrestricted`), started so,
/// by the operator under `operator`, whose CLI last said it `ran` so.
#[cfg(test)]
pub(crate) fn let_for_test(id: &str, provider: Provider, leave: Option<bool>, operator: Option<&str>, ran: Option<bool>) {
    let mut e = entry(provider);
    let open = match provider {
        Provider::Claude => crate::claude::defaults::UNRESTRICTED_MODE,
        Provider::Codex => crate::codex::defaults::FULL_ACCESS,
    };
    (e.spec.mode, e.spec.own_mode) = (open.into(), true);
    e.spec.unrestricted = leave;
    e.spec.operator_under = operator.map(str::to_owned);
    e.observed.ran_unrestricted = ran;
    lock().entries.insert(id.into(), e);
}

/// It as the core saves it for the next one, and gone from this one.
#[cfg(test)]
pub(crate) fn save_for_test(id: &str) -> Value {
    let saved = snapshot().into_iter().find(|s| s.id == id).expect("a helper of this core's");
    lock().entries.remove(id);
    serde_json::to_value(saved).unwrap()
}

/// It is taken up from what `save_for_test` gave, as `restore` does.
#[cfg(test)]
pub(crate) fn restore_for_test(saved: Value) {
    let mut s: Saved = serde_json::from_value(saved).unwrap();
    let ties = std::mem::take(&mut s.ties);
    crate::agents::tie_back(&s.id, s.spec.provider, &s.spec.folder, &s.spec.account_path, ties);
    lock().entries.insert(s.id.clone(), taken_up(s));
}

/// It names its mode to its CLI, rather than leave it to the CLI's settings.
#[cfg(test)]
pub(crate) fn names_its_mode_for_test(id: &str) {
    lock().entries.get_mut(id).unwrap().spec.own_mode = false;
}

/// What its next turn asks its CLI to run in: Claude Code's flag, or the
/// approval and sandbox of Codex's thread.
#[cfg(test)]
pub(crate) fn asks_to_run_in_for_test(id: &str) -> String {
    let r = lock();
    let e = &r.entries[id];
    let ((args, ..), open) = command_and_open(e, id, &crate::library::role_texts(role_of(&e.spec)), None).unwrap();
    match open {
        None => args[args.iter().position(|a| a == "--permission-mode").expect("a mode of Luna's") + 1].clone(),
        Some(open) => ["approvalPolicy", "sandbox"].map(|key| open["params"][key].as_str().unwrap_or("none").to_owned()).join(" "),
    }
}

/// Its CLI says, as the turn that has `standing` opens, whether it runs
/// unrestricted. Whether Luna ends the turn for it.
#[cfg(test)]
pub(crate) fn says_it_runs_for_test(id: &str, standing: crate::agents::Standing, unrestricted: bool) -> bool {
    standing_for_test(id, standing);
    let mut r = lock();
    let e = r.entries.get_mut(id).unwrap();
    let ended = runs_in(e, unrestricted, true, "in a test").is_some();
    e.run = None;
    ended
}

/// How many turns of its have ended.
#[cfg(test)]
pub(crate) fn turns_for_test(id: &str) -> u32 {
    lock().entries[id].turns_ended
}

/// Its turn, cut off by a core's going, is about to go on by itself, or not.
#[cfg(test)]
pub(crate) fn resume_waits_for_test(id: &str, waits: bool) {
    lock().entries.get_mut(id).unwrap().resume_waits = waits;
}

/// The mode and the approval it is started with next.
#[cfg(test)]
pub(crate) fn modes_for_test(id: &str) -> (String, Option<String>) {
    let r = lock();
    let s = &r.entries[id].spec;
    (s.mode.clone(), s.approval.clone())
}

/// It is in a turn whose process has `standing`.
#[cfg(test)]
pub(crate) fn standing_for_test(id: &str, standing: crate::agents::Standing) {
    lock().entries.get_mut(id).unwrap().run = Some(Run { standing: Some(standing), ..Run::claimed(None, 0) });
}

/// It stops on a question its model asked (`AskUserQuestion`), held the same way.
#[cfg(test)]
pub fn hold_question_for_test(id: &str) {
    let q = crate::agents::AskQuestion {
        text: "Which?".into(),
        options: vec!["Red".into(), "Blue".into()],
        multi: false,
        list_at: None,
        ..Default::default()
    };
    let ask = Ask::question(vec![q], false);
    lock().entries.get_mut(id).unwrap().held.push_back(Held {
        serial: 1,
        ask,
        input: Value::Null,
        covers: Value::Null,
        tool_use_id: None,
        answer: None,
        reply: None,
    });
}

#[cfg(test)]
pub fn lose_for_test(id: &str, from: &str, text: &str) {
    lock().entries.get_mut(id).unwrap().undelivered.push(Queued::new(Some(from.to_string()), text.to_string()));
}

/// A helper as a core takes it up, for the tests of what its caller is told.
#[cfg(test)]
pub fn take_up_for_test(id: &str, folder: &str, turns_ended: u32, queue: &[&str], opening: Option<&str>) {
    let spec: Spec = serde_json::from_value(json!({
        "provider": "claude", "accountPath": "C:\\acc", "folder": folder, "model": null,
        "effort": "low", "mode": "default", "autoReview": false, "tools": false, "hooksUnasked": false,
    }))
    .unwrap();
    let e = taken_up(Saved {
        #[cfg(target_os = "linux")]
        container_start: None,
        id: id.to_string(),
        spec,
        started_ms: 0,
        session: opening.is_none().then(|| "sid".to_string()),
        cwd: None,
        turns_ended,
        running: true,
        queued: !queue.is_empty(),
        queue: Some(queue.iter().map(|t| Queued::from(*t)).collect()),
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
        opening: opening.map(str::to_owned),
        opening_id: None,
        promoting_since: None,
        cut_short: false,
        interruption_warned: false,
        observed: Default::default(),
        ties: Default::default(),
        retired_switch: None,
        no_handoff: true,
    });
    lock().entries.insert(id.to_string(), e);
}

/// For the agent layer's tests: a helper as it stands between turns, there to
/// talk to with no process behind it.
#[cfg(test)]
pub(crate) fn idle_for_test(id: &str, provider: Provider, turns_ended: u32, left_running: bool) {
    let mut e = entry(provider);
    e.turns_ended = turns_ended;
    e.left_running = left_running;
    lock().entries.insert(id.to_string(), e);
}

/// A test helper whose last turn failed, as its CLI `said`; `kind` as the log
/// has it.
#[cfg(test)]
pub(crate) fn failed_for_test(id: &str, said: &str, kind: &str) {
    let mut e = entry(Provider::Claude);
    e.turns_ended = 1;
    cli_failed(&mut e, said.into(), kind.into());
    lock().entries.insert(id.to_string(), e);
}

#[cfg(all(test, windows))]
pub(crate) fn with_job_for_test(id: &str, job: std::sync::Arc<crate::procs::Job>) {
    let mut e = entry(Provider::Claude);
    e.turns_ended = 1;
    let read = e.work.helper(&job);
    note_left(&mut e, read);
    e.job = Some(job);
    lock().entries.insert(id.to_string(), e);
}

/// A test helper whose last turn a core's going stopped, as one taken up again
/// after a second restart is: no error of that turn's left to say so.
#[cfg(test)]
pub(crate) fn cut_for_test(id: &str) {
    let mut r = lock();
    let e = r.entries.get_mut(id).expect("a test helper");
    e.cut_short = true;
    e.error = None;
}

/// What a test helper's turns left running: each by name and pid.
#[cfg(test)]
pub(crate) fn left_for_test(id: &str, left: &[(&str, u32)]) {
    let mut r = lock();
    let e = r.entries.get_mut(id).expect("a test helper");
    e.left_running = !left.is_empty();
    e.left = left.iter().map(|(exe, pid)| Leftover { pid: *pid, exe: exe.to_string(), started_ms: 0 }).collect();
}

/// A test helper whose CLI said it stopped what its last turn left in the
/// background (`stops_background`), with `owed` owed an answer then.
#[cfg(test)]
pub(crate) fn background_stopped_for_test(id: &str, owed: &[&str]) {
    let mut r = lock();
    let e = r.entries.get_mut(id).expect("a test helper");
    let owed = owed.iter().map(|c| c.to_string()).collect();
    record_loss(&mut e.observed, e.turns_ended, StopCause::Ceiling, None, Vec::new(), owed);
}

/// A test helper whose turn `turn` took the subagents `names` with it, with
/// `owed` owed an answer then.
#[cfg(test)]
pub(crate) fn loss_for_test(id: &str, turn: u32, owed: &[&str], names: &[&str]) {
    let mut r = lock();
    let e = r.entries.get_mut(id).expect("a test helper");
    let (owed, names) = (owed.iter().map(|c| c.to_string()).collect(), names.iter().map(|n| n.to_string()).collect());
    record_loss(&mut e.observed, turn, StopCause::Ceiling, Some(LostBy::Exited), names, owed);
}

/// A line on a test helper's turn's stderr, as its reader takes it.
#[cfg(test)]
pub(crate) fn stderr_for_test(id: &str, line: &str) {
    take_stderr(id, &OutReader::default(), line.as_bytes());
}

/// A test helper as the next core takes it up from what this one saves: through
/// `helpers.json`'s JSON and back.
#[cfg(test)]
pub(crate) fn restart_for_test(id: &str) {
    let saved = snapshot().into_iter().find(|s| s.id == id).expect("a test helper");
    let saved: Saved = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
    let e = taken_up(saved);
    lock().entries.insert(id.to_string(), e);
}

/// What a test helper's job shows while its answered turn waits: each process
/// by name and pid (`Run::watched`).
#[cfg(test)]
pub(crate) fn watched_for_test(id: &str, watched: &[(&str, u32)]) {
    let mut r = lock();
    let run = r.entries.get_mut(id).and_then(|e| e.run.as_mut()).expect("a test helper in a turn");
    run.watched = watched.iter().map(|(exe, pid)| Leftover { pid: *pid, exe: exe.to_string(), started_ms: 0 }).collect();
}

/// A test helper made a lead whose CLI has written its result with a
/// background task still running, its stdin kept open for notices
/// (events.rs `keeps_listening`): what is written to it is at the other end.
#[cfg(test)]
pub(crate) fn listening_for_test(id: &str) -> std::sync::mpsc::Receiver<String> {
    let mut r = lock();
    let e = r.entries.get_mut(id).expect("a test helper");
    e.spec.tools = true;
    let lines = feeding(e);
    let run = e.run.as_mut().unwrap();
    run.background_tasks = 1;
    run.after_result = true;
    run.listening_since = Some(crate::throttle::now_ms());
    lines
}

/// A test helper in a Claude Code turn whose stdin takes text: what is
/// written to it is at the other end.
#[cfg(test)]
pub(crate) fn feeding_for_test(id: &str) -> std::sync::mpsc::Receiver<String> {
    feeding(lock().entries.get_mut(id).expect("a test helper"))
}

/// Its turn's tool calls under way as seen `ms` earlier than they were.
#[cfg(test)]
pub(crate) fn tools_older_for_test(id: &str, ms: u64) {
    for t in lock().entries.get_mut(id).and_then(|e| e.run.as_mut()).expect("a turn").open_tools.iter_mut() {
        t.since_ms = t.since_ms.saturating_sub(ms);
    }
}

/// An event of its Claude Code process, as the reader of its stdout takes it
/// (run.rs `take_event`), its queue moved onto stdin told to the debts.
#[cfg(test)]
pub(crate) fn claude_event_for_test(id: &str, v: &Value) {
    let moved = {
        let mut r = if v["type"] == "result" { refresh_queued(id) } else { lock() };
        let e = r.entries.get_mut(id).expect("a test helper");
        let drained = e.drained.len();
        on_claude_event(e, v);
        drained_since(e, drained)
    };
    if !moved.is_empty() {
        crate::agents::moved_onto_stdin(id, &moved);
    }
}

/// A test helper in a turn whose CLI has written its result (`waits_on_background`).
#[cfg(test)]
pub(crate) fn after_result_for_test(id: &str) {
    if let Some(run) = lock().entries.get_mut(id).and_then(|e| e.run.as_mut()) {
        run.after_result = true;
    }
}

#[cfg(test)]
pub(crate) fn gone_for_test(id: &str) {
    lock().entries.remove(id);
}

/// The helper in a turn with no process, so nothing real can be killed.
#[cfg(test)]
pub(crate) fn in_turn_for_test(id: &str) {
    if let Some(e) = lock().entries.get_mut(id) {
        claim(e);
    }
}

/// A turn of the helper begins as `spawn_turn` records one, with no process.
#[cfg(test)]
pub(crate) fn turn_on_record_for_test(id: &str, started_ms: u64) {
    on_record(id, started_ms, |e| e.run = Some(Run::claimed(None, started_ms))).unwrap();
}

#[cfg(test)]
pub(crate) fn acknowledge_delivery_for_test(id: &str, q: &Queued) {
    received(lock().entries.get_mut(id).expect("a test helper"), q);
}

/// A test helper in a turn that has said nothing for `quiet` ms.
#[cfg(test)]
pub(crate) fn quiet_for_test(id: &str, quiet: u64) {
    let now = crate::throttle::now_ms();
    let mut r = lock();
    let e = r.entries.get_mut(id).expect("a test helper");
    if e.run.is_none() {
        claim(e);
    }
    if let Some(run) = e.run.as_mut() {
        run.started_ms = now - quiet;
    }
    e.observed.event_ms = now - quiet;
}

/// A helper as `agents`'s tests need one, with no process behind it: in a
/// turn or between turns, on a conversation they can write the transcript of.
#[cfg(test)]
pub fn test_helper(id: &str, account_path: &str, session: Option<&str>, busy: bool) {
    let e = Entry {
        spec: Spec {
            provider: Provider::Claude,
            account_path: account_path.into(),
            folder: account_path.into(),
            model: None,
            effort: "low".into(),
            mode: "default".into(),
            own_mode: false,
            approval: None,
            reviewer: None,
            old_reviewer: Default::default(),
            unrestricted: None,
            operator_under: None,
            kept: None,
            tools: false,
            read_only: false,
            agent: None,
            parent: None,
            connectors: false,
            constraints: Vec::new(),
            project_hook_grants: None,
            token: None,
        },
        started_ms: 0,
        session: session.map(str::to_owned),
        cwd: None,
        run: busy.then(|| Run::claimed(None, 1)),
        compaction: None,
        properties: None,
        mcp_servers: None,
        effective_mode: None,
        turns_ended: 0,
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
        cut_short: false,
        interruption_warned: false,
        resume_waits: false,
        undelivered: Vec::new(),
        tied: false,
        resumable: false,
        unsure: false,
        cli: None,
        opening: None,
        opening_id: None,
        job: None,
        #[cfg(windows)]
        kept_job: None,
        #[cfg(windows)]
        prior_keepers: Vec::new(),
        left_running: false,
        left_unlisted: false,
        work: Default::default(),
        walks: Default::default(),
        outside_names: Vec::new(),
        outside: Vec::new(),
        left_seen_out: false,
        left: Vec::new(),
        ending_left: false,
        promoting: false,
        promoting_since: 0,
        promoting_at: std::time::Instant::now(),
        promotion: None,
        called_off: None,
        deleting: false,
        handing: false,
        waits_since: None,
        observed: Observed::default(),
    };
    lock().entries.insert(id.to_string(), e);
}

/// A test helper's turn has ended, its process never having been.
#[cfg(test)]
pub fn test_turn_ended(id: &str) {
    let mut r = lock();
    let e = r.entries.get_mut(id).expect("a test helper");
    e.run = None;
    e.turns_ended += 1;
}

pub(super) fn entry(provider: Provider) -> Entry {
    Entry {
        spec: Spec {
            provider,
            account_path: "C:\\acc".into(),
            folder: "C:\\p".into(),
            model: Some("haiku".into()),
            effort: "low".into(),
            mode: "read-only".into(),
            own_mode: false,
            approval: None,
            reviewer: None,
            old_reviewer: Default::default(),
            unrestricted: None,
            operator_under: None,
            kept: None,
            tools: false,
            read_only: false,
            agent: None,
            parent: None,
            connectors: false,
            constraints: Vec::new(),
            project_hook_grants: None,
            token: None,
        },
        started_ms: 0,
        session: None,
        cwd: None,
        run: None,
        compaction: None,
        properties: None,
        mcp_servers: None,
        effective_mode: None,
        turns_ended: 0,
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
        cut_short: false,
        interruption_warned: false,
        resume_waits: false,
        undelivered: Vec::new(),
        tied: false,
        resumable: false,
        unsure: false,
        cli: None,
        opening: None,
        opening_id: None,
        job: None,
        #[cfg(windows)]
        kept_job: None,
        #[cfg(windows)]
        prior_keepers: Vec::new(),
        left_running: false,
        left_unlisted: false,
        work: Default::default(),
        walks: Default::default(),
        outside_names: Vec::new(),
        outside: Vec::new(),
        left_seen_out: false,
        left: Vec::new(),
        ending_left: false,
        promoting: false,
        promoting_since: 0,
        promoting_at: std::time::Instant::now(),
        promotion: None,
        called_off: None,
        deleting: false,
        handing: false,
        waits_since: None,
        observed: Observed::default(),
    }
}

/// An entry in a turn with no process yet, so nothing real can be killed.
pub(super) fn in_claimed_turn(id: &str) {
    let mut e = entry(Provider::Claude);
    claim(&mut e);
    lock().entries.insert(id.into(), e);
}

pub(super) fn entry_like(e: &Entry) -> Entry {
    let mut new = entry(e.spec.provider);
    new.spec = e.spec.clone();
    new
}

pub(super) fn value_of<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().position(|a| a == flag).map(|at| args[at + 1].as_str())
}

pub(super) fn pending(uuid: &str, text: &str) -> Queued {
    let mut q = Queued::new(Some("x".into()), text.to_string());
    q.id = uuid.to_string();
    q.line = Some(uuid.to_string());
    q
}

pub(super) fn with_lines(tied: bool) -> Saved {
    let spec = entry(Provider::Claude).spec;
    let mut s: Saved = serde_json::from_value(json!({
        "id": "s", "spec": serde_json::to_value(&spec).unwrap(), "startedMs": 0, "session": "sid", "cwd": null, "turnsEnded": 1,
        "running": true, "queued": false, "cutShort": false, "ties": serde_json::to_value(crate::agents::Ties::default()).unwrap(),
    }))
    .unwrap();
    s.tied = tied;
    s
}

pub(super) fn unnamed(opening: &str, id: Option<&str>) -> Saved {
    let mut s = with_lines(true);
    s.session = None;
    s.opening = Some(opening.to_string());
    s.opening_id = id.map(str::to_owned);
    s
}

/// A Claude Code turn with its stdin open: what goes down `feed` is at the
/// other end, and the process has no pid to kill.
pub(super) fn feeding(e: &mut Entry) -> std::sync::mpsc::Receiver<String> {
    let (feed, lines) = std::sync::mpsc::channel();
    e.run = Some(Run { feed: Some(feed), line: Some("opening-line".into()), ..Run::claimed(None, 0) });
    lines
}

/// A pipe its writer has left: what was written, then a read that blocks
/// for as long as something else holds it open, as a stray job does.
pub(super) struct Pipe(pub(super) std::sync::mpsc::Receiver<Vec<u8>>);

impl std::io::Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let Ok(bytes) = self.0.recv() else { return Ok(0) };
        buf[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
}

/// Reads `lines` off such a pipe, each event taking `each` to handle, and
/// returns once `await_last_words` does: what was handled by then.
pub(super) fn drained_with_a_stray(lines: &[&str], each: std::time::Duration) -> Vec<String> {
    use std::sync::{Arc, Mutex};
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    for line in lines {
        tx.send(format!("{line}\n").into_bytes()).unwrap();
    }
    let reader = Arc::new(OutReader::default());
    let got = Arc::new(Mutex::new(Vec::new()));
    let (drained, read_out) = std::sync::mpsc::channel::<()>();
    let (on_it, into) = (reader.clone(), got.clone());
    std::thread::spawn(move || {
        let _drained = drained;
        on_it.read_events(Pipe(rx), |v| {
            std::thread::sleep(each);
            into.lock().unwrap().push(v["type"].as_str().unwrap_or("").to_string());
            true
        });
    });
    reader.await_last_words(&read_out, std::time::Duration::from_millis(500), std::time::Duration::from_secs(20));
    let seen = got.lock().unwrap().clone();
    drop(tx); // Only now does the stray let go.
    seen
}

/// A stdin that takes what `pass` lets through, one write at a time.
pub(super) struct Stalled {
    pub(super) pass: std::sync::mpsc::Receiver<()>,
    pub(super) wrote: std::sync::Arc<Mutex<Vec<u8>>>,
}

impl Write for Stalled {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.pass.recv().map_err(|_| std::io::ErrorKind::BrokenPipe)?;
        self.wrote.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A Codex test helper in a turn on thread `thread`, begun at `started_ms`,
/// its rollouts under the account folder `account`.
#[cfg(test)]
pub(crate) fn codex_in_turn_for_test(id: &str, account: &str, thread: &str, started_ms: u64) {
    let mut e = entry(Provider::Codex);
    e.spec.account_path = account.into();
    e.session = Some(thread.into());
    e.run = Some(Run::claimed(None, started_ms));
    lock().entries.insert(id.to_string(), e);
}

/// A test helper's turn's process exits with `code`.
#[cfg(test)]
pub(crate) fn turn_over_for_test(id: &str, code: Option<i32>) {
    turn_over(id, code);
}

/// Names helper `id`'s conversation `session` (the live suite's thread Codex
/// never wrote).
pub(crate) fn set_session_for_test(id: &str, session: &str) {
    if let Some(e) = lock().entries.get_mut(id) {
        e.session = Some(session.to_string());
    }
}

/// Whether helper `id`'s Codex turn has an id to steer, and whether a command
/// of it runs now (the live suite's steer and interrupt).
pub(crate) fn codex_turn_for_test(id: &str) -> (bool, bool) {
    let r = lock();
    let rpc = r.entries.get(id).and_then(|e| e.run.as_ref()).and_then(|run| run.rpc.as_ref());
    let running = rpc.is_some_and(|rpc| rpc.open_items.iter().any(|(_, what)| what.starts_with("command")));
    (rpc.is_some_and(|rpc| rpc.steerable().is_some()), running)
}

/// What a helper's job is read as holding for a notice's footer (control.rs
/// `job_footer`), set by a test: `Some(None)` a job that will not list, each
/// process by name and pid; None to go back to its job.
#[cfg(test)]
pub(crate) fn job_for_test(id: &str, read: Option<Option<&[(&str, u32)]>>) {
    let mut jobs = job_reads().lock().unwrap_or_else(|e| e.into_inner());
    match read {
        Some(read) => {
            let left = read.map(|left| left.iter().map(|(exe, pid)| Leftover { pid: *pid, exe: exe.to_string(), started_ms: 1 }).collect());
            jobs.insert(id.to_string(), left);
        }
        None => {
            jobs.remove(id);
        }
    }
}

#[cfg(test)]
pub(super) fn job_read_for_test(id: &str) -> Option<Option<Vec<Leftover>>> {
    job_reads().lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned()
}

#[cfg(test)]
fn job_reads() -> &'static Mutex<HashMap<String, Option<Vec<Leftover>>>> {
    static READS: OnceLock<Mutex<HashMap<String, Option<Vec<Leftover>>>>> = OnceLock::new();
    READS.get_or_init(Default::default)
}
