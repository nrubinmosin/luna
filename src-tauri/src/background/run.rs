//! A helper's turn as a process: starting it, feeding its stdin, and reading its
//! stdout and stderr until it ends.

use super::*;

/// Starts a helper on its opening prompt, in the place promised to the spawn
/// `promise` it came of (places.rs `promise_place`), which its first turn
/// takes over in the hold that makes it: counted once, as a helper at work.
/// Returns the hooks that first launch leaves out.
pub(crate) fn start_on(
    id: &str,
    mut spec: Spec,
    prompt: &str,
    promise: Option<u64>,
) -> Result<crate::codex::project_hooks::Skipped, String> {
    crate::account_blocks::check(spec.provider, &spec.account_path)?;
    if spec.provider == Provider::Codex {
        let key = crate::codex::trust::override_key(&spec.folder);
        spec.project_hook_grants = Some(crate::codex::project_hooks::for_run(&spec.account_path, &spec.folder, Some(&key), false).grants);
    }
    let mut e = Entry {
        spec,
        started_ms: crate::throttle::now_ms(),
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
    };
    claim(&mut e);
    {
        let mut r = lock();
        if let Some(request) = promise {
            r.promised.remove(&request);
        }
        r.entries.insert(id.to_string(), e);
    }
    save();
    let mut skipped = Default::default();
    if let Err(e) = run_turn_with(id, None, || spawn_turn(id, prompt, Some(&mut skipped))) {
        lock().entries.remove(id);
        save();
        changed();
        return Err(e);
    }
    changed();
    Ok(skipped)
}

/// Starts the next turn's process with `prompt` on its stdin, on a run
/// `claim` has taken; a turn that could not start gives the claim back,
/// counted as a turn that ended on the error. Its batch is kept as
/// undelivered before that end can be observed.
pub(super) fn run_turn(id: &str, prompt: &str) -> Result<(), String> {
    run_turn_for(id, prompt, None)
}

pub(super) fn run_turn_for(id: &str, prompt: &str, reporting_to_send: Option<&str>) -> Result<(), String> {
    run_turn_with(id, reporting_to_send, || spawn_turn(id, prompt, None))
}

pub(super) fn run_turn_with(id: &str, reporting_to_send: Option<&str>, start: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let claim = claimed_start(id);
    let started = start();
    // A power-off being decided, an update's stop or settings never read let
    // none start (the gate, `crate::starts`): the batch waits and goes on
    // once the gate is open again (`resume_waiting`, which it calls then)
    // rather than end as an error whose senders would be told it failed. An
    // update installed meanwhile leaves it queued, and the next core keeps it
    // for its senders.
    if started.as_ref().is_err_and(|err| crate::starts::refused(err)) && requeue_refused(id, claim) {
        reg().1.notify_all();
        save();
        changed();
        // Opened meanwhile, and nothing is left to call it.
        if crate::starts::open(id) {
            go_on(id);
        }
        return Ok(());
    }
    if let Err(err) = &started {
        if let Some(e) = lock().entries.get_mut(id) {
            if e.run.as_ref().is_some_and(|r| r.pid.is_none() && Some(r.claim) == claim) {
                let stopped = e.run.as_ref().is_some_and(|r| r.stopped);
                e.run = None;
                note(e, &format!("could not start the turn: {err}"));
                // Stopped before its process was up: the stop's reason, as
                // a stop of a turn at work keeps it (`stop_of`), not a failure.
                e.error = match e.error.take().filter(|why| stopped && is_stop(why)) {
                    Some(why) => Some(why),
                    None => Some(err.clone()),
                };
                let mut batch = std::mem::take(&mut e.in_flight);
                e.observed.unopened =
                    (!batch.is_empty() && !stopped && !e.cut_short && !crate::starts::refused(err)).then_some(e.turns_ended + 1);
                // A send that started this turn itself gets the error in
                // its own response. The already accepted sends need news.
                batch.retain(|q| reporting_to_send != Some(q.id.as_str()));
                e.undelivered.splice(0..0, batch);
                e.turns_ended += 1;
                if !e.queue.is_empty() {
                    // Behind a claim a stop ended before its process started
                    // (the person's Stop, which dropped what was queued then, or
                    // Luna's own, an update's say: `stop_for_luna`), or one a
                    // power-off or an update let none start under (the gate),
                    // it came after that stop and never got its chance: kept
                    // for its senders.
                    if stopped || e.cut_short || crate::starts::refused(err) {
                        let queued = std::mem::take(&mut e.queue);
                        e.undelivered.extend(queued);
                        note(e, "kept what was queued behind it for its senders");
                        e.turns_ended += 1;
                    } else {
                        wait_for_place(e);
                    }
                }
                e.observed.stopped = e.error.clone().filter(|why| stopped && is_stop(why)).map(|why| (e.turns_ended, why));
            }
        }
        keep_for_deleted(id);
        reg().1.notify_all();
        save();
        changed();
    }
    started
}

fn claimed_start(id: &str) -> Option<u64> {
    lock().entries.get(id)?.run.as_ref().filter(|run| run.pid.is_none()).map(|run| run.claim)
}

/// A turn claimed for a batch and refused at the gate before its process
/// started: the batch is queued again ahead of what came behind it, the claim
/// given back, and the turn counted for nothing. False where there is no batch
/// to keep (a helper's opening prompt rides on no batch), a stop took the claim,
/// or Luna is stopping the turn (`cut_short`): the error path keeps those.
fn requeue_refused(id: &str, claim: Option<u64>) -> bool {
    let mut r = lock();
    let Some(e) = r.entries.get_mut(id) else { return false };
    let waiting = e.run.as_ref().is_some_and(|run| run.pid.is_none() && !run.stopped && Some(run.claim) == claim);
    if !waiting || e.in_flight.is_empty() || e.cut_short {
        return false;
    }
    let behind = std::mem::take(&mut e.queue);
    e.queue = std::mem::take(&mut e.in_flight);
    e.queue.extend(behind);
    e.run = None;
    note(e, "its turn waits: Luna starts nothing now");
    true
}

/// Claude Code's stdin for a turn: `first`, then whatever comes down `lines`,
/// until they close, which is the end of its input. A thread of its own, as
/// nothing says the CLI is reading: a full pipe holds this, and no lock.
fn feed_stdin(mut stdin: impl Write, first: &str, lines: std::sync::mpsc::Receiver<String>) {
    let mut put = |line: &str| stdin.write_all(line.as_bytes()).and_then(|()| stdin.flush());
    if put(first).is_err() {
        return;
    }
    for line in lines {
        if put(&line).is_err() {
            return;
        }
    }
}

/// What a turn starts on, for as long as no turn has named its conversation.
fn note_opening(e: &mut Entry, prompt: &str, line: &str) {
    e.opening = e.session.is_none().then(|| prompt.to_string());
    e.opening_id = e.session.is_none().then(|| line.to_string());
}

/// Why a turn claimed before a stop does not run.
pub(super) const STOPPED: &str = "it was stopped before it started";
/// Once the CLI's process has gone, a reader blocked on its pipe this long has
/// read all it wrote: the pipe is empty, and what holds it open is something it
/// left running, which may do so for days.
const DRAINED_AFTER: std::time::Duration = std::time::Duration::from_millis(500);
/// The most a turn's end waits on a reader that is not there yet (a stalled
/// disk behind the registry lock, a job writing to the pipe without end).
const DRAIN_AT_MOST: std::time::Duration = std::time::Duration::from_secs(30);

/// The longest line taken off a turn's stdout: a message with every image and
/// tool result in it comes nowhere near, and a Codex server that hands back a
/// resumed thread's whole history in one has room for months of it. Past it
/// the turn ends, saying so (`TOO_LONG`), instead of growing with what comes.
const LINE_MAX: usize = 256 * 1024 * 1024;

const TOO_LONG: &str = "its CLI sent one message of over 256 MB, more than Luna reads, so Luna ended the turn. If it comes again, the \
                        conversation has grown too long to go on with here: start a new helper";

/// The longest line taken off a turn's stderr; the rest of one is not kept.
const STDERR_LINE_MAX: usize = 1024 * 1024;

/// How the reader of a turn's stdout stands, for the thread that sees the turn
/// out: the turn is over when the CLI is, not when the pipe closes, as a job it
/// left running can have inherited the pipe. What the CLI wrote before it went
/// is still to be read by then, and a blocked read is the only sign that all
/// of it has been.
#[derive(Default)]
pub(super) struct OutReader {
    /// When the read it is in began; none between two reads.
    reading: Mutex<Option<std::time::Instant>>,
    /// The turn is over: what comes down the pipe from here is not the CLI's.
    over: std::sync::atomic::AtomicBool,
    account_received: Mutex<Option<(u64, std::time::Instant)>>,
}

impl OutReader {
    /// Reads `out` to its end as bytes, handing each line that holds JSON to
    /// `on_event`, which says whether to go on.
    #[cfg(test)]
    pub(super) fn read_events(&self, out: impl std::io::Read, on_event: impl FnMut(&Value) -> bool) {
        let mut on_event = on_event;
        self.read_turn_events(out, Provider::Claude, |frame, _| (frame.map_or(true, &mut on_event), false));
    }

    fn read_turn_events(
        &self,
        out: impl std::io::Read,
        provider: Provider,
        mut on_frame: impl FnMut(Result<&Value, &str>, std::time::Instant) -> (bool, bool),
    ) {
        use crate::codex::snapshot::MAX_FRAME;
        let bounded = std::cell::Cell::new(provider == Provider::Codex);
        self.read_bounded_lines(
            out,
            || if bounded.get() { MAX_FRAME } else { LINE_MAX },
            |line| {
                let received = std::time::Instant::now();
                let mut invalid = |why| on_frame(Err(why), received);
                let (read_on, validated) = match line {
                    None if bounded.get() => invalid("the app-server's startup frame exceeded 8 MiB"),
                    None => invalid(TOO_LONG),
                    Some(line) if bounded.get() && !line.ends_with(b"\n") => {
                        invalid("the app-server closed stdout with an unterminated startup frame")
                    }
                    Some(line) => match serde_json::from_slice::<Value>(line) {
                        Ok(v) => on_frame(Ok(&v), received),
                        Err(_) if bounded.get() => invalid("the app-server sent malformed startup JSON"),
                        Err(_) => return true,
                    },
                };
                if validated {
                    // A resumed thread can return its full history in one frame.
                    bounded.set(false);
                }
                read_on && line.is_some()
            },
        );
    }

    /// Reads `out` to its end as bytes, handing each line to `on_line`, which
    /// says whether to go on; the last one too, should it come with no line end.
    /// One over `max` is left out, as the log says, and read past: a pipe
    /// nobody drains blocks the CLI.
    fn read_lines(&self, out: impl std::io::Read, max: usize, mut on_line: impl FnMut(&[u8]) -> bool) {
        self.read_bounded_lines(
            out,
            || max,
            |line| {
                if line.is_none() {
                    crate::log::warn("background", &format!("a line of over {} KB on a helper's stderr was left out", max / 1024));
                }
                line.is_none_or(&mut on_line)
            },
        );
    }

    /// Hands over each line, or None for one longer than `max`, of which no more
    /// is held; `on_line` says whether to go on past it.
    fn read_bounded_lines(&self, mut out: impl std::io::Read, max: impl Fn() -> usize, mut on_line: impl FnMut(Option<&[u8]>) -> bool) {
        let reading = || self.reading.lock().unwrap_or_else(|e| e.into_inner());
        let mut buf = vec![0u8; 64 * 1024];
        let mut line = Vec::new();
        let mut passing_over = false;
        loop {
            {
                // The clock under the lock: a wait for it is no time in the read.
                let mut since = reading();
                *since = Some(std::time::Instant::now());
            }
            let n = out.read(&mut buf).unwrap_or(0);
            *reading() = None;
            if n == 0 {
                break;
            }
            for chunk in buf[..n].split_inclusive(|b| *b == b'\n') {
                let ends = chunk.last() == Some(&b'\n');
                if passing_over {
                    passing_over = !ends;
                    continue;
                }
                if line.len().saturating_add(chunk.len()) > max() {
                    line = Vec::new();
                    if !on_line(None) {
                        return;
                    }
                    passing_over = !ends;
                    continue;
                }
                line.extend_from_slice(chunk);
                if ends {
                    if !on_line(Some(&line)) {
                        return;
                    }
                    line.clear();
                    // One long line is no reason to hold its room for the run.
                    if line.capacity() > crate::pty::BUFFER_KEPT {
                        line = Vec::new();
                    }
                }
            }
        }
        if !line.is_empty() {
            on_line(Some(&line));
        }
    }

    /// Waits for what the CLI wrote before it went to have been read: for the
    /// reader to end (`read_out` closes with it), or to sit in one read for
    /// `drained_after` with nothing coming, however long it took to get through
    /// the rest. The time counts from that read's own start: a reader back from
    /// a slow line has only just asked for the next, which may be there. A
    /// reader the system itself holds up that long inside one read still looks
    /// idle: time cannot tell the two apart.
    pub(super) fn await_last_words(
        &self,
        read_out: &std::sync::mpsc::Receiver<()>,
        drained_after: std::time::Duration,
        at_most: std::time::Duration,
    ) {
        let start = std::time::Instant::now();
        while start.elapsed() < at_most {
            if !matches!(read_out.recv_timeout(std::time::Duration::from_millis(20)), Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
                return;
            }
            // The clock first: a hold-up after the look must not count as time
            // the reader spent in its read.
            let now = std::time::Instant::now();
            let reading = *self.reading.lock().unwrap_or_else(|e| e.into_inner());
            if reading.is_some_and(|since| now.saturating_duration_since(since.max(start)) >= drained_after) {
                return;
            }
        }
    }
}

/// One event off a turn's stdout, into its helper. The flag is looked at under
/// the lock: `turn_over` takes it after the flag is up and the next turn starts
/// after that, so an event of this turn can land neither after its end nor in
/// the next one. Whether to go on reading: not once the helper is gone.
#[cfg(test)]
fn take_event(id: &str, provider: Provider, reader: &OutReader, v: &Value) -> bool {
    take_frame(id, provider, reader, Ok(v), std::time::Instant::now(), None).0
}

/// Takes a turn off whose CLI Luna can read no further, for `why`: it ends as
/// one that failed, what is queued behind it going on to the next turn. What
/// its CLI had not said it took in goes back to who sent it, as one it may have
/// got: the word on that would have come after. Returns the process to end.
fn give_up_on(e: &mut Entry, why: &str) -> Option<TurnProcess> {
    note(e, &format!("error: {}", one_line(why)));
    // A turn Luna stopped already ends on its stop.
    if !stopped(e) {
        e.error = Some(why.to_string());
    }
    let given = [std::mem::take(&mut e.in_flight), std::mem::take(&mut e.fed)].concat();
    e.undelivered.extend(given.into_iter().map(|q| Queued { maybe_reached: true, ..q }));
    e.held.clear();
    let run = e.run.as_mut()?;
    run.feed = None;
    run.luna_stopped = true;
    let pid = run.pid?;
    Some(TurnProcess::of(e, pid))
}

fn take_frame(
    id: &str,
    provider: Provider,
    reader: &OutReader,
    frame: Result<&Value, &str>,
    received: std::time::Instant,
    account_dir: Option<&str>,
) -> (bool, bool) {
    // A Claude result may move queued notices onto stdin. Recheck the
    // reader after the job reads, before touching the turn.
    let mut r = if provider == Provider::Claude && frame.is_ok_and(|v| v["type"] == "result") { refresh_queued(id) } else { lock() };
    if reader.over.load(std::sync::atomic::Ordering::SeqCst) {
        return (true, false);
    }
    let Some(e) = r.entries.get_mut(id) else { return (false, false) };
    e.observed.event_ms = crate::throttle::now_ms();
    let health = (provider == Provider::Claude)
        .then(|| crate::account_blocks::claude_observation(frame.ok()?))
        .flatten()
        .map(|health| (health, e.spec.account_path.clone()));
    let unnamed = e.session.is_none();
    let drained = e.drained.len();
    let held = e.held.len();
    let (landed, heard) = match provider {
        Provider::Claude => (frame.is_ok_and(|v| on_claude_event(e, v)), Heard::default()),
        Provider::Codex => {
            let heard = on_frame(&mut r, id, frame, received);
            (heard.landed, heard)
        }
    };
    // Nothing more is read of this process: it is ended, and its turn with it.
    if let (Provider::Claude, Err(why)) = (provider, frame) {
        let Some(e) = r.entries.get_mut(id) else { return (false, false) };
        let process = give_up_on(e, why);
        drop(r);
        crate::log::warn("background", &format!("{}: {why}", crate::agents::label(id)));
        // Luna's doing, not its CLI version's.
        crate::cli::session_stopped(id);
        if let Some(process) = process {
            process.end();
        }
        reg().1.notify_all();
        changed();
        return (false, false);
    }
    // Under the lock that read it, so that the pid is still this turn's.
    let refused = match frame.ok().filter(|_| provider == Provider::Claude).and_then(mode_said) {
        Some((mode, opening)) => {
            let unrestricted = mode == crate::claude::defaults::UNRESTRICTED_MODE;
            r.entries.get_mut(id).and_then(|e| runs_in(e, unrestricted, opening, "permissionMode bypassPermissions"))
        }
        None => heard.refused,
    };
    if let Some(Refused(pid)) = refused {
        let process = r.entries.get(id).zip(pid).map(|(e, pid)| TurnProcess::of(e, pid));
        drop(r);
        crate::log::warn("background", &format!("{}: its CLI ran a turn unrestricted; ending it", crate::agents::label(id)));
        // Luna's doing, not its CLI version's.
        crate::cli::session_stopped(id);
        if let Some(process) = process {
            process.end();
        }
        reg().1.notify_all();
        changed();
        return (true, heard.config_validated);
    }
    let Some(e) = r.entries.get(id) else { return (false, false) };
    let named = unnamed && e.session.is_some();
    let moved = drained_since(e, drained);
    // An ask of its CLI's, held for the turn this reader's process runs,
    // under this lock (ask.rs `take_ask`); and what it held that its stdin's
    // closing has made unanswerable lets go.
    let mut asked = heard.asks.clone();
    if let (Provider::Claude, Ok(v)) = (provider, frame) {
        if let Some((request_id, request)) = permission_request(v) {
            asked.extend(take_ask(&mut r, id, &request_id, &request));
        }
        if let Some(e) = r.entries.get_mut(id) {
            drop_dead_asks(e);
        }
    }
    // A question is anybody's above to answer; a permission may be nobody's.
    let permissions: Vec<String> = r.entries.get(id).map_or_else(Vec::new, |e| {
        e.held.iter().filter(|h| h.ask.kind == "permission" && asked.contains(&h.serial)).filter_map(|h| h.ask.id.clone()).collect()
    });
    let asks_moved = r.entries.get(id).is_some_and(|e| e.held.len() != held);
    drop(r);
    if let Some((health, account)) = health {
        {
            let mut at = reader.account_received.lock().unwrap_or_else(|e| e.into_inner());
            if at.is_none_or(|(timestamp, _)| health.at >= timestamp) {
                *at = Some((health.at, received));
            }
        }
        crate::cli::session_account_observed(id, health);
        crate::account_blocks::observe(&account, account_dir, health);
    }
    if let Some((account, start, compaction)) = heard.compaction {
        let estimate = crate::codex::compact::at_launch_from_config(id, &account, compaction);
        if let Some(launch) = lock().entries.get_mut(id).and_then(|e| e.compaction.as_mut()).filter(|launch| launch.start == start) {
            launch.codex = estimate;
        }
    }
    if asks_moved {
        reg().1.notify_all();
        changed();
    }
    for ask_id in permissions {
        crate::agents::escalate::watch(id, ask_id);
    }
    // Held for its caller's answer, which goes back to the server.
    for serial in &heard.asks {
        reply_when_answered(id.to_string(), *serial);
    }
    if !heard.asks.is_empty() || heard.settled {
        changed();
    }
    if heard.ended {
        see_out(id);
    }
    // Its text saved as sent first, then the turn asked for.
    if heard.turn_ready {
        send_turn(id);
    }
    if heard.turn_started {
        crate::cli::session_start_through(id);
    }
    // Moved from its queue onto this process's stdin: its senders are owed
    // by this process now, under the registry's lock, which goes first.
    if !moved.is_empty() {
        crate::agents::moved_onto_stdin(id, &moved);
    }
    // At once: a core killed now would take it up as one that never got started,
    // and start its work over; or hand back as undelivered what the model has.
    if named || landed || heard.approval_changed {
        save();
    }
    (true, heard.config_validated)
}

/// The end of a turn's stderr kept, as lines, at most `STDERR_KEPT` bytes of
/// it: what the canary reads of a turn that ended early (cli/canary.rs), each
/// line `redact_lines`' before it comes here and is cut.
#[derive(Default)]
struct Stderr {
    lines: VecDeque<(std::time::Instant, String)>,
    bytes: usize,
    /// How many lines came, those since let go too.
    came: usize,
}

/// Where the reader of a turn's stderr is between two lines.
#[derive(Default)]
struct StderrAt {
    /// The next word is one that the last line named as a secret.
    next_is_secret: bool,
    /// The last line was of a Codex server's start.
    startup: bool,
}

impl Stderr {
    fn push(&mut self, line: &[u8], at: std::time::Instant) {
        let line = String::from_utf8_lossy(line);
        let from = (line.len().saturating_sub(STDERR_KEPT - 1)..=line.len()).find(|&i| line.is_char_boundary(i)).unwrap();
        let line = format!("{}\n", &line[from..]);
        self.came += 1;
        self.bytes += line.len();
        self.lines.push_back((at, line));
        while self.bytes > STDERR_KEPT {
            self.bytes -= self.lines.pop_front().expect("over the limit").1.len();
        }
    }

    fn text(&self, after: Option<std::time::Instant>) -> String {
        self.lines.iter().filter(|(at, _)| after.is_none_or(|cut| *at > cut)).map(|(_, line)| line.as_str()).collect()
    }
}

fn take_turn_stderr(id: &str, provider: Provider, reader: &OutReader, kept: &Mutex<Stderr>, at: &mut StderrAt, line: &[u8]) -> bool {
    let received = std::time::Instant::now();
    let startup = if provider == Provider::Codex {
        lock().entries.get(id).and_then(|e| {
            let rpc = e.run.as_ref()?.rpc.as_ref()?;
            (!rpc.thread_opened || at.startup && at.next_is_secret).then(|| e.spec.token.clone())
        })
    } else {
        None
    };
    at.startup = startup.is_some();
    // Before anything is cut or let go: what names a secret may stand far
    // before it, or a line above.
    let text = String::from_utf8_lossy(line);
    let Some(token) = startup else {
        let kept_line = redact_lines(&text, &mut at.next_is_secret);
        kept.lock().unwrap_or_else(|e| e.into_inner()).push(kept_line.as_bytes(), received);
        return take_stderr(id, reader, line);
    };
    let text = crate::codex::snapshot::without_excerpts(&text);
    let text = match token.as_deref().filter(|token| !token.is_empty()) {
        Some(token) => text.replace(token, "<redacted>"),
        None => text,
    };
    let diagnostic = redact_lines(&text, &mut at.next_is_secret);
    if !diagnostic.is_empty() {
        kept.lock().unwrap_or_else(|e| e.into_inner()).push(diagnostic.as_bytes(), received);
        let mut entries = lock();
        if let Some(e) = entries.entries.get_mut(id).filter(|_| !reader.over.load(std::sync::atomic::Ordering::SeqCst)) {
            note(e, &format!("startup stderr: {}", one_line(&diagnostic)));
        }
    }
    true
}

const STDERR_KEPT: usize = 4096;

/// A turn whose process went with anything but success, or whose stream said
/// it failed, in Luna's log: how the process went, and why the turn failed.
/// Of Luna's own words for that, all (a stop, a server that hung). Of the
/// CLI's, which can hold the conversation's, the kind of failure
/// (`Entry::cli_error`), the cause outside the CLI they name if Luna knows it
/// (`cli::cause_outside`), and how much it wrote on stderr. The words are in
/// the helper's own record (`note`), where whoever may read the helper finds
/// them. Luna's own stop is not a failure of the CLI's.
fn log_failed_end(id: &str, provider: Provider, code: Option<i32>, stderr: &Stderr) {
    match failed_end(id, provider, code, stderr) {
        Some((line, true)) => crate::log::info("background", &line),
        Some((line, false)) => crate::log::warn("background", &line),
        None => {}
    }
}

/// What kind of failure `e`'s error is, where that is in its CLI's words
/// (`Entry::cli_error`).
fn cli_kind(e: &Entry) -> Option<String> {
    e.cli_error.as_ref().filter(|(said, _)| e.error.as_ref() == Some(said)).map(|(_, kind)| kind.clone())
}

/// A helper's last error (`last_error`) as the log may have it: Luna's own
/// words, or the kind of failure where the words are its CLI's.
pub(crate) fn error_for_log(id: &str) -> Option<String> {
    let r = lock();
    let e = r.entries.get(id)?;
    let error = e.error.as_ref()?;
    Some(cli_kind(e).unwrap_or_else(|| one_line(&redacted(error))))
}

/// `log_failed_end`'s line, and whether Luna stopped the turn.
fn failed_end(id: &str, provider: Provider, code: Option<i32>, stderr: &Stderr) -> Option<(String, bool)> {
    let (error, kind, stopped) = lock()
        .entries
        .get(id)
        .map(|e| (e.error.clone(), cli_kind(e), e.run.as_ref().is_some_and(|run| run.luna_stopped)))
        .filter(|(error, ..)| code != Some(0) || error.is_some())?;
    let how = match code {
        Some(c) => format!("exited with code {c}"),
        None => "was killed".to_string(),
    };
    let known = crate::cli::cause_outside(&crate::cli::LastWords {
        said: stderr.text(None),
        failure: error.clone().filter(|_| kind.is_some()),
        account_diagnostics: None,
        namespace_bootstrap: false,
    });
    let said = match (kind, error) {
        (Some(kind), _) => kind,
        (None, Some(error)) => one_line(&redacted(&error)),
        (None, None) => "its stream said nothing of it".into(),
    };
    let line = format!(
        "{}: its turn's {} {how}: {said}{}; lines on stderr: {}; its own words are in the helper's record",
        crate::agents::label(id),
        provider.as_str(),
        known.map(|cause| format!(" ({cause})")).unwrap_or_default(),
        stderr.came
    );
    Some((line, stopped))
}

/// Keys whose value `redacted` takes out wherever they stand: `"token":"…"`,
/// `token=…`, `Authorization: …`, lower case as compared.
const SECRET_KEYS: &[&str] = &[
    "authorization",
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "api_key",
    "apikey",
    "x-api-key",
    "password",
    "secret",
    "client_secret",
];

/// Where in `lower` (a word, lower case) the value of a `SECRET_KEYS` key
/// begins, after its `":`, `=` or `:`, the key standing at the word's start or
/// after a character that is no part of a name.
fn secret_value_at(lower: &str) -> Option<usize> {
    let named = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    SECRET_KEYS
        .iter()
        .flat_map(|key| ["\":", "=", ":"].map(|sep| format!("{key}{sep}")))
        .filter_map(|pat| {
            lower.match_indices(pat.as_str()).find(|(i, _)| !lower[..*i].chars().next_back().is_some_and(named)).map(|(i, _)| i + pat.len())
        })
        .min()
}

/// `text`, its lines kept and their spaces made one, with what may be a
/// secret taken out: a `SECRET_KEYS` key's value (in the same word or the
/// next), the word after `Bearer` or `Basic`, a URL's user info and its path
/// and query (a hook URL carries its chat's secret there), and any run of 24
/// or more letters, digits, `-` and `_` with a digit in it (a token, a key, a
/// hash). Taken out before any cut, so a cut never keeps a value without what
/// named it. Luna gives a helper no secret it could print (its MCP token goes
/// by environment, F3; it has no hook URL), so this is for the CLI's own.
pub(crate) fn redacted(text: &str) -> String {
    redact_lines(text, &mut false)
}

/// Whether `lower` (a word, lower case) ends in the name of an authorization
/// scheme, so that the word after it is the secret: `bearer`, `"basic`, not a
/// longer name that only ends so.
fn ends_in_scheme(lower: &str) -> bool {
    let word = lower.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    ["bearer", "basic"].iter().any(|scheme| {
        word.strip_suffix(scheme).is_some_and(|before| !before.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    })
}

/// Keep the redaction state between lines when the caller reads a stream.
fn redact_lines(text: &str, next_is_secret: &mut bool) -> String {
    let named = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let mut lines: Vec<String> = Vec::new();
    // Across lines too: `Bearer` at one's end names the next one's start.
    for line in text.lines() {
        let mut out: Vec<String> = Vec::new();
        for word in line.split_whitespace() {
            let lower = word.to_ascii_lowercase();
            // A word of prose after `basic` is a cheap loss.
            let scheme = ends_in_scheme(&lower);
            // The word that is due is taken whatever it looks like: a secret
            // may end as a scheme does. Where it is one (`Authorization:
            // Basic …`), what follows it is due too.
            if std::mem::replace(next_is_secret, scheme) {
                out.push("<redacted>".into());
                continue;
            }
            if let Some(at) = secret_value_at(&lower) {
                let value = lower[at..].trim_matches(|c: char| !c.is_ascii_alphanumeric());
                // Its value is the next word: `"token": "…"`, `Authorization: …`.
                *next_is_secret |= value.is_empty();
                out.push(if value.is_empty() { word.to_string() } else { format!("{}<redacted>", &word[..at]) });
                continue;
            }
            if let Some(at) = word.find("://") {
                let rest = &word[at + 3..];
                let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
                let host = match rest[..end].rfind('@') {
                    Some(user) => format!("<redacted>@{}", &rest[user + 1..end]),
                    None => rest[..end].to_string(),
                };
                let path = if end < rest.len() { "/<redacted>" } else { "" };
                out.push(format!("{}{host}{path}", &word[..at + 3]));
                continue;
            }
            out.push(
                word.split_inclusive(|c: char| !named(c))
                    .map(|part| {
                        let core = part.trim_end_matches(|c: char| !named(c));
                        if core.len() >= 24 && core.chars().any(|c| c.is_ascii_digit()) {
                            format!("<redacted>{}", &part[core.len()..])
                        } else {
                            part.to_string()
                        }
                    })
                    .collect(),
            );
        }
        lines.push(out.join(" "));
    }
    lines.join("\n")
}

/// A line off a turn's stderr, into its helper's log, under the same flag as
/// `take_event`: what a process the turn left writes there after the turn is
/// over is neither the helper's word nor a sign of it at work. Read on to the
/// end all the same, so that nothing writing there blocks.
pub(super) fn take_stderr(id: &str, reader: &OutReader, line: &[u8]) -> bool {
    let line = String::from_utf8_lossy(line);
    let line = line.trim();
    if line.is_empty() || line.starts_with("Reading additional input") {
        return true;
    }
    let mut r = lock();
    if reader.over.load(std::sync::atomic::Ordering::SeqCst) {
        return true;
    }
    let mut stopped = None;
    if let Some(e) = r.entries.get_mut(id) {
        e.observed.event_ms = crate::throttle::now_ms();
        if stops_background(line) {
            // Of this turn, which ends when the process does; whom it
            // concerns comes below (`stop_owed_to`), which subagents it took
            // at that end (`turn_over`), once all of its stdout is read: a
            // subagent's end still on its way there is not undone by this.
            let turn = e.turns_ended + 1;
            record_loss(&mut e.observed, turn, StopCause::Ceiling, None, Vec::new(), Vec::new());
            stopped = Some(turn);
        }
        note(e, &format!("stderr: {}", one_line(line)));
    }
    drop(r);
    if let Some(turn) = stopped {
        // Whom it concerns, by the registry's lock, which goes before this
        // one: whoever is owed an answer now, the end of this turn or of one a
        // message queued behind it starts.
        stop_owed_to(id, turn, crate::agents::callers_owed(id));
    }
    true
}

/// Whether a line of `claude -p`'s stderr is its word that it stops what the
/// last turn left in the background, its stdin closed and its wait for that
/// over (2.1.319+: "Background tasks still running 10m after the last turn
/// (…); stopping them. Set CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0 to wait
/// indefinitely."). A helper's turn sets that to 3 hours (command.rs
/// `BG_WAIT_CEILING_MS`): past that, this is how its caller learns why.
fn stops_background(line: &str) -> bool {
    line.starts_with("Background tasks still running") && line.contains("; stopping them.")
}

/// The longest a turn waits for Luna's first copy of its CLI
/// (`cli::await_install`): well inside the tool call a helper's spawn
/// answers (pty/start.rs `MCP_TOOL_TIMEOUT_MS`).
const FIRST_INSTALL_WAIT: std::time::Duration = std::time::Duration::from_secs(10 * 60);

fn spawn_turn(id: &str, prompt: &str, skipped: Option<&mut crate::codex::project_hooks::Skipped>) -> Result<(), String> {
    // Refused before anything of the turn is built while the start gate is
    // closed (`crate::starts`); asked again just before the process, below,
    // after the activity stamp a power-off's decision reads.
    crate::starts::open_or_refuse(id)?;
    // Nothing runs as administrator.
    crate::elevation::guard()?;
    // A turn asked for before Luna's first copy of its CLI is in waits for
    // it, and goes off if it is stopped or the gate closes meanwhile; a
    // download that fails, or is still under way past `FIRST_INSTALL_WAIT`,
    // is said to whoever asked.
    let (spec, resume, interrupted) = {
        let r = lock();
        let e = r.entries.get(id).ok_or("no such helper")?;
        (e.spec.clone(), e.session.clone(), e.sandbox_history_interrupted())
    };
    let (provider, account_path, role) = (spec.provider, spec.account_path.clone(), role_of(&spec));
    #[cfg(luna_test)]
    let fake = crate::fake_cli::prefix(provider, &account_path)?.is_some();
    #[cfg(not(luna_test))]
    let fake = false;
    let keep_waiting = || {
        crate::starts::open_or_refuse(id)?;
        match lock().entries.get(id) {
            None => Err("no such helper".into()),
            Some(e) if e.run.as_ref().is_some_and(|run| run.stopped) => Err(STOPPED.into()),
            Some(_) => Ok(()),
        }
    };
    if fake {
        keep_waiting()?;
    } else {
        crate::cli::await_install(provider, FIRST_INSTALL_WAIT, &keep_waiting)?;
    }
    // Before the registry is locked for the command line: a pass reads and
    // writes every account's copies, and every helper's events wait on that
    // lock (library/folders.rs `session_args`).
    // The helper's account counted as in use from here, as a chat's start
    // counts its own (`library::lay_out_for`).
    let (reserved, account_instructions) = crate::library::lay_out_for("before a helper's turn", &account_path)?;
    let library_hooks = crate::library::hooks_before_start(provider, &account_path, &reserved);
    // Its role's texts, also off the lock: an override is a file of the
    // person's, read from disk.
    let texts = crate::library::role_texts(role);
    let compact_tokens = crate::settings::delegate_auto_compact_tokens(crate::settings::get().delegate_auto_compact_tokens);
    // Whether it still may run as it was let to, and what this process is
    // known by, both off the lock as well: the registry's goes first.
    crate::agents::authority::hold_to_parent(id);
    let spec = lock().entries.get(id).ok_or("no such helper")?.spec.clone();
    let standing = crate::agents::turn_starts(id).map(|(token, standing)| {
        if let Some(e) = lock().entries.get_mut(id) {
            e.spec.token = token;
        }
        standing
    });
    let (mut args, mut dir, envs, provider, on_stdin, line, account, mut open, effort, mut applied, folder, project_hook_grants) = {
        let r = lock();
        if r.closed {
            return Err("Luna is stopping".into());
        }
        let e = r.entries.get(id).ok_or("no such helper")?;
        if e.run.as_ref().is_some_and(|run| run.stopped) {
            return Err(STOPPED.into());
        }
        let ((args, dir, envs, applied), open) = build_command(e, id, &texts, compact_tokens)?;
        // A batch's own, on disk by now; what no batch carries needs only to be a uuid.
        let line = e.in_flight.first().map_or_else(new_id, |q| q.id.clone());
        (
            args,
            dir,
            envs,
            e.spec.provider,
            stdin_with(e, prompt, texts.note.as_deref()),
            line,
            e.spec.account_path.clone(),
            open,
            e.spec.effort.clone(),
            applied,
            e.spec.folder.clone(),
            e.spec.project_hook_grants.clone(),
        )
    };
    applied.extend(account_instructions);
    applied.extend(library_hooks.applied);
    let mut left_out = crate::codex::project_hooks::Skipped { library: library_hooks.skipped, ..Default::default() };
    // The top chat hears of a change in the folder-skills failure, off the
    // helpers' lock (the registry's is never taken under it).
    let skills_off = applied.iter().find(|a| a.key == crate::applied::Item::LibrarySkillsOff.key()).map(|a| a.value.as_str());
    crate::agents::turn_folder_skills(id, skills_off);
    if !std::path::Path::new(&dir).is_dir() {
        return Err(format!("{dir} does not exist"));
    }
    crate::account_blocks::check(provider, &account)?;
    if provider == Provider::Codex {
        let key = crate::codex::trust::override_key(&folder);
        let pinned = project_hook_grants.unwrap_or_default();
        let mut hooks = crate::codex::project_hooks::for_pinned_run(&account, &dir, Some(&key), &pinned);
        if let (Some(cwd), Some(open)) = (hooks.grants.launch_cwd(), &mut open) {
            dir = cwd.to_owned();
            open.request["params"]["cwd"] = serde_json::json!(dir);
            for item in &mut applied {
                if item.key == crate::applied::Item::Cwd.key() {
                    item.value = format!("cwd {dir}");
                }
                if item.key == crate::applied::Item::Folder.key() {
                    item.value = format!("thread/start cwd {dir}");
                }
            }
        }
        spec.check_environment_sandbox(&dir, resume.as_deref(), interrupted)?;
        let hook_state = hooks.launch_state(&library_hooks.grants);
        crate::codex::hooks::append_trust(&mut args, &hook_state);
        left_out.project = hooks.skipped;
    }
    crate::agents::hook_skips(id, &left_out);
    if let Some(skipped) = skipped {
        *skipped = left_out;
    }
    // Its version directory held until the process has exited (cli.rs `launch`).
    let (exe, on_version, prefix) = crate::cli::for_account(provider, &account, Some(id))?;
    let properties_scrub = crate::applied::PropertyScrub::for_launch(provider, &account_path, &envs);
    let properties = crate::applied::record_launch(provider, &args, &applied, id, &properties_scrub);
    let mut cmd = std::process::Command::new(exe);
    cmd.args(prefix).args(&args).current_dir(&dir);
    crate::pty::clean_env(&mut cmd);
    for (k, v) in &envs {
        cmd.env(k, v);
    }
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    // Suspended until it is in the helper's job (`procs::resume`): what it
    // starts at once would otherwise be born outside it.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_0004); // CREATE_NO_WINDOW | CREATE_SUSPENDED
    }
    // A group of its own, as a pty gives its CLI: what kills a turn
    // (`pty::kill_tree`) takes that group with the rest of the tree. The mark
    // goes with what leaves it, for a core's death (keeper/).
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
        cmd.env(crate::keeper::MARK, crate::keeper::mark_of(id));
    }
    let thread_err = |e: std::io::Error| format!("could not start {}: {e}", provider.as_str());
    // The thread that sees the turn out is there before the process: one
    // that could not be made after it would leave the process running with
    // nobody to reap it or end its turn. It is handed the process once the
    // turn is recorded, and nothing if the turn does not start.
    type Pipes = (
        std::process::Child,
        Option<std::process::ChildStdout>,
        Option<std::process::ChildStderr>,
        (crate::account_use::Running, Option<crate::cli::InUse>),
    );
    let (hand, take) = std::sync::mpsc::channel::<Pipes>();
    {
        let id = id.to_string();
        let account_dir = (provider == Provider::Claude).then(|| crate::accounts::folder_identity(&account)).flatten();
        std::thread::Builder::new()
            .name(format!("luna-bg-{id}"))
            .spawn(move || {
                let Ok((mut child, stdout, stderr, _on_account)) = take.recv() else { return };
                // Each pipe on a thread of its own (see `OutReader`). Both are
                // read to their end as bytes: `lines()` stops at the first line
                // that is not UTF-8 — a hook's output in the console's code page
                // — and a pipe nobody drains any more blocks the CLI once it fills.
                let reader = std::sync::Arc::new(OutReader::default());
                let (drained, read_out) = std::sync::mpsc::channel::<()>();
                if let Some(out) = stdout {
                    let (helper, on_it) = (id.clone(), reader.clone());
                    let read = std::thread::Builder::new().name(format!("luna-bg-out-{id}")).spawn(move || {
                        let _drained = drained;
                        on_it.read_turn_events(out, provider, |frame, received| {
                            take_frame(&helper, provider, &on_it, frame, received, account_dir.as_deref())
                        });
                    });
                    if let Err(e) = read {
                        crate::log::warn("background", &format!("cannot read what {} says: {e}", crate::agents::label(&id)));
                    }
                }
                let err_reader = std::sync::Arc::new(OutReader::default());
                let (err_drained, err_out) = std::sync::mpsc::channel::<()>();
                // The end of what it says on stderr, for the canary.
                let said = std::sync::Arc::new(Mutex::new(Stderr::default()));
                if let Some(err) = stderr {
                    let (helper, on_it, kept) = (id.clone(), err_reader.clone(), said.clone());
                    let read = std::thread::Builder::new().name(format!("luna-bg-err-{id}")).spawn(move || {
                        let _drained = err_drained;
                        let mut at = StderrAt::default();
                        on_it.read_lines(err, STDERR_LINE_MAX, |line| take_turn_stderr(&helper, provider, &on_it, &kept, &mut at, line));
                    });
                    if let Err(e) = read {
                        crate::log::warn("background", &format!("cannot read what {} says on stderr: {e}", crate::agents::label(&id)));
                    }
                }
                let pid = child.id();
                crate::procs::await_exit(&mut child);
                // Reaped under the lock that marks it: while a run is not
                // marked, its pid is nobody else's (appserver.rs `end_server`).
                let (code, standing) = {
                    let mut r = lock();
                    // Never a wait here: it has exited.
                    let code = child.try_wait().ok().flatten().and_then(|s| s.code());
                    let run = r.entries.get_mut(&id).and_then(|e| e.run.as_mut()).filter(|run| run.pid == Some(pid));
                    let standing = run.and_then(|run| {
                        run.exited = true;
                        run.standing.clone()
                    });
                    (code, standing)
                };
                if let Some(standing) = standing {
                    crate::agents::turn_exited(&id, &standing);
                }
                crate::cli::session_exited(&id);
                reader.await_last_words(&read_out, DRAINED_AFTER, DRAIN_AT_MOST);
                err_reader.await_last_words(&err_out, DRAINED_AFTER, DRAIN_AT_MOST);
                reader.over.store(true, std::sync::atomic::Ordering::SeqCst);
                err_reader.over.store(true, std::sync::atomic::Ordering::SeqCst);
                log_failed_end(&id, provider, code, &said.lock().unwrap_or_else(|e| e.into_inner()));
                // For the canary over a new CLI version's first sessions: the
                // end of its stderr, and what its own stream said the turn
                // failed on (a `result`, a Codex server's `error`), where a usage
                // limit or a refused sign-in is said, read out by now. No exit
                // code (a signal's end on Unix) is an error, and so is a Codex
                // server that broke the protocol, whatever it exited with.
                let broken = went_wrong(&id).is_some();
                crate::cli::session_ended(&id, code != Some(0) || broken, || {
                    let received = *reader.account_received.lock().unwrap_or_else(|e| e.into_inner());
                    let stderr = said.lock().unwrap_or_else(|e| e.into_inner());
                    crate::cli::LastWords {
                        said: stderr.text(None),
                        failure: lock().entries.get(&id).and_then(|e| e.error.clone()),
                        account_diagnostics: received.map(|(_, at)| stderr.text(Some(at))),
                        namespace_bootstrap: false,
                    }
                });
                turn_over(&id, code);
            })
            .map_err(thread_err)?;
    }
    // Held by the thread above until it has reaped the process; dropped here
    // on the ways out where the turn does not start.
    let on_account = crate::account_use::running_on(&account);
    drop(reserved);
    // A turn about to start is activity, and a power-off being decided or an
    // update's stop lets none start: the stamp first, then the gate
    // (`crate::starts`). Its claim is in the registry by now, so a stop that
    // closed the gate after this lists the turn and stops it.
    crate::activity::touch();
    crate::starts::open_or_refuse(id)?;
    crate::account_blocks::check(provider, &account)?;
    // Ahead of the process: what it starts is born after this (`turn_over`).
    let started_ms = crate::throttle::now_ms();
    let mut child = cmd.spawn().map_err(|e| {
        crate::log::error("background", &format!("could not start {}: {e}", crate::agents::label(id)));
        format!("could not start {}: {e}", provider.as_str())
    })?;
    // Up: the canary may count it (a spawn that failed never is).
    crate::cli::session_running(id);
    // A Codex server's start goes on until `turn/start` is answered, which
    // can take past the canary's half minute: a server that never gets there
    // still counts against its version (`watch`, appserver.rs).
    if provider == Provider::Codex {
        crate::cli::session_awaits_start(id);
    }
    let pid = Some(child.id());
    // Into the helper's job before it has had time to start anything. What is
    // waited for here is not waited for with every helper's lock held.
    if let Some(pid) = pid {
        crate::procs::await_environment(pid);
        // Read before it can exit, so a pid reused later is not taken for it.
        let cli = crate::procs::started_of(pid).map(|started| (pid, started));
        let mut r = lock();
        if r.closed {
            drop(r);
            abandon(child, Some(pid));
            return Err("Luna is stopping".into());
        }
        if let Some(e) = r.entries.get_mut(id) {
            e.cli = cli;
            // What a turn that is in no job starts is listed nowhere: not
            // known, until a walk below it finds nothing (`outside`). Off
            // Windows a refused `join` is a tie the keeper does not have, the
            // turn listed by its pid all the same.
            let inside = put_in_job(e, id, pid);
            if !inside {
                crate::log::warn(
                    "background",
                    &format!("{}: its turn is in no job; what it starts is walked by parent", crate::agents::label(id)),
                );
                e.outside.push((pid, started_ms));
            }
            mark_by_thread(e);
        }
        drop(r);
        #[cfg(windows)]
        if !crate::procs::resume(pid) {
            crate::log::error("background", &format!("could not let {} run once in its job", crate::agents::label(id)));
            abandon(child, Some(pid));
            return Err(format!("could not start {}: its process would not resume", provider.as_str()));
        }
    }
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (feed, lines) = std::sync::mpsc::channel::<String>();
    // Claude Code's: open until its first `result` (`on_claude_event`), for
    // what joins the turn. A Codex server's: open until `turn/completed`
    // (appserver.rs), the turn's text going in its `turn/start`.
    let first = match provider {
        Provider::Claude => user_line(&line, &on_stdin),
        Provider::Codex => initialize_line(),
    };
    if let Some(stdin) = stdin {
        let spawned = std::thread::Builder::new().spawn(move || feed_stdin(stdin, &first, lines));
        if let Err(e) = spawned {
            abandon(child, pid);
            return Err(thread_err(e));
        }
    }
    let begun = on_record(id, started_ms, |e| {
        let claude = provider == Provider::Claude;
        let opening_line = line.clone();
        let rpc = open.map(|open| {
            let mut rpc = Rpc::starting(open, on_stdin.clone(), effort, opening_line.clone());
            rpc.properties_scrub = properties_scrub;
            rpc
        });
        e.run = Some(Run { feed: Some(feed), rpc, line: claude.then_some(line), standing, ..Run::claimed(pid, started_ms) });
        e.properties = Some(properties);
        e.mcp_servers = None;
        e.effective_mode = None;
        e.compaction = Some(crate::to_compact::Launch {
            provider,
            account_path: account.clone(),
            folder: dir.clone(),
            start: started_ms,
            claude_window: compact_tokens.filter(|_| claude),
            codex: None,
        });
        e.observed.begin_turn();
        e.error = None;
        e.cut_short = false;
        e.interruption_warned = false;
        note_opening(e, prompt, &opening_line);
        note(e, &format!("› {}", one_line(prompt)));
    });
    if let Err(why) = begun {
        abandon(child, pid);
        return Err(why.into());
    }
    // A Codex turn that stops speaking is not left to hang (appserver.rs `stalled`).
    if let (Provider::Codex, Some(pid)) = (provider, pid) {
        watch(id, pid);
    }
    let of = pid.map_or_else(|| "unknown".into(), |pid| pid.to_string());
    crate::log::info(
        "background",
        &format!("{} turn started, pid {of}: {} {}", crate::agents::label(id), provider.as_str(), args_for_log(id, &args)),
    );
    // The reader waits on the other end; should it be gone, the turn still
    // ends here rather than with nobody to say so.
    if let Err(std::sync::mpsc::SendError((child, _, _, _))) = hand.send((child, stdout, stderr, (on_account, on_version))) {
        abandon(child, pid);
        turn_over(id, None);
    }
    Ok(())
}

/// Puts a turn whose process runs on its helper's record. An `Err` says why it
/// goes no further, and the process is the caller's to end: a stop that came
/// while it was starting found no pid to kill.
pub(super) fn on_record(id: &str, started_ms: u64, begin: impl FnOnce(&mut Entry)) -> Result<(), &'static str> {
    {
        let mut r = lock();
        let closed = r.closed;
        match r.entries.get_mut(id) {
            _ if closed => return Err("Luna is stopping"),
            None => return Err("the helper was deleted"),
            Some(e) if e.run.as_ref().is_some_and(|run| run.stopped) => return Err(STOPPED),
            Some(e) => begin(e),
        }
    }
    reg().1.notify_all();
    crate::agents::turn_began(id, started_ms);
    Ok(())
}

fn put_in_job(e: &mut Entry, id: &str, pid: u32) -> bool {
    if let Some(job) = &e.job {
        #[cfg(windows)]
        if !e.tied {
            // Arm the job before joining the new turn. A keeper may still
            // hold a handle, so record the tie only once all keepers are out.
            e.tied = crate::procs::tie(job, id) && !e.has_keeper() && e.outside.is_empty();
        }
        let joined = crate::procs::join(job, pid);
        e.tied &= joined;
        return joined || !cfg!(windows);
    }
    #[cfg(windows)]
    if e.has_keeper() {
        // The old job may still be recovered. Walk this turn by parent
        // while its job handle is unavailable.
        return false;
    }
    e.job = crate::procs::adopt(pid).map(std::sync::Arc::new);
    e.tied = e.job.as_deref().is_some_and(|job| crate::procs::tie(job, id));
    if e.job.is_some() {
        e.left_seen_out = false;
    }
    e.job.is_some()
}

/// A turn's arguments as the log keeps them: what differs between helpers and
/// turns. What every turn of its CLI carries, and where Luna's own files for it
/// are, is left out. The chat's hook URL carries its secret (an argument that
/// held it would be a `-c` override) and goes in as what it is.
fn args_for_log(id: &str, args: &[String]) -> String {
    let url = crate::hub::hook_url(id);
    let mut shown = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-p" | "--verbose" | "--replay-user-messages" | "app-server" => {}
            "--input-format"
            | "--output-format"
            | "--permission-prompt-tool"
            | "--allowedTools"
            | "--mcp-config"
            | "--settings"
            | "--add-dir"
            | "--listen" => {
                args.next();
            }
            "-c" => {
                if let Some(value) = args.next().filter(|value| *value != crate::codex::snapshot::NO_STARTUP_PLUGINS) {
                    shown.extend([arg, value]);
                }
            }
            _ => shown.push(arg),
        }
    }
    shown.iter().map(|a| url.iter().fold((*a).clone(), |s, url| s.replace(url.as_str(), "<hook-url>"))).collect::<Vec<_>>().join(" ")
}

/// The turn has taken in its opening batch. Returns whether it held any text.
pub(super) fn stdin_took(e: &mut Entry) -> bool {
    let batch = std::mem::take(&mut e.in_flight);
    for q in &batch {
        received(e, q);
    }
    !batch.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_new_windows_turn_rearms_its_untied_job_before_joining() {
        use crate::procs::testkit::{idler, Kids};
        use std::time::{Duration, Instant};
        for provider in [Provider::Claude, Provider::Codex] {
            let mut kids = Kids(vec![idler(30), idler(30)]);
            let mut e = entry(provider);
            e.job = crate::procs::adopt(kids.0[0].id()).map(std::sync::Arc::new);
            assert!(e.job.is_some() && !e.tied, "{provider:?}: the previous job is untied");

            assert!(put_in_job(&mut e, "rearm", kids.0[1].id()), "{provider:?}: the new turn joins");
            assert!(e.tied, "{provider:?}: the Windows tie is armed");
            let job = std::sync::Arc::into_inner(e.job.take().unwrap()).unwrap();
            let listed = crate::procs::left_in(&job).unwrap();
            assert!(kids.0.iter().all(|child| listed.iter().any(|(p, _)| p.pid == child.id())));

            crate::procs::close_as_in_a_death(job);
            let deadline = Instant::now() + Duration::from_secs(5);
            for child in &mut kids.0 {
                while child.try_wait().unwrap().is_none() {
                    assert!(Instant::now() < deadline, "{provider:?}: Windows must end both members on core death");
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }
    }

    #[test]
    fn a_claude_stream_json_refusal_records_its_original_timestamp() {
        let id = "helper-verification-fixture";
        let account = crate::paths::data_dir().join(format!("helper-block-test-{}", crate::secret::random_hex(8)));
        std::fs::create_dir(&account).unwrap();
        let path = account.to_string_lossy();
        let dir = crate::accounts::folder_identity(&path).unwrap();
        let mut e = entry(Provider::Claude);
        e.spec.account_path = path.to_string();
        e.run = Some(Run::claimed(Some(1), 0));
        lock().entries.insert(id.to_owned(), e);
        // 2.1.332's root assistant serializer forwards error and timestamp.
        // It does not serialize the transcript-only isApiErrorMessage field.
        let frame = serde_json::json!({
            "type":"assistant", "parent_tool_use_id":null, "session_id":"9b7c8f62-34f2-46d9-8227-2e35de021062",
            "uuid":"194653d6-546b-43c4-99bd-791fba11aebc", "timestamp":"2025-01-01T00:00:00Z", "error":"verification_required",
            "message":{"model":"<synthetic>", "content":[{"type":"text", "text":crate::account_blocks::CLAUDE_VERIFICATION}]}
        });
        let reader = OutReader::default();
        let before = std::time::Instant::now();
        let refused = before + std::time::Duration::from_millis(1);
        assert!(take_frame(id, Provider::Claude, &reader, Ok(&frame), refused, Some(&dir)).0);
        let health = crate::settings::get().provider_account_health[&dir].observation;
        assert_eq!(health.at, 1_735_689_600_000);
        assert_eq!(health.blocked, Some(crate::account_blocks::Reason::VerificationRequired));
        let cut = reader.account_received.lock().unwrap().unwrap().1;
        let mut stderr = Stderr::default();
        stderr.push(b"a warning before the refusal", before);
        assert!(stderr.text(Some(cut)).is_empty());
        stderr.push(b"a distinct crash afterward", refused + std::time::Duration::from_millis(1));
        assert_eq!(stderr.text(Some(cut)), "a distinct crash afterward\n");
        lock().entries.remove(id);
        crate::settings::update(|s| {
            s.provider_account_health.remove(&dir);
        })
        .unwrap();
        std::fs::remove_dir(account).unwrap();
    }

    #[test]
    fn codex_startup_stdout_rejects_oversized_malformed_and_unterminated_frames() {
        use crate::codex::snapshot::MAX_FRAME;
        let oversized = "x".repeat(MAX_FRAME + 1);
        for (input, reason) in [
            (oversized.as_str(), "exceeded 8 MiB"),
            ("{not-json}\n", "malformed startup JSON"),
            (r#"{"id":"init","result":{}}"#, "unterminated startup frame"),
        ] {
            let mut seen = Vec::new();
            OutReader::default().read_turn_events(input.as_bytes(), Provider::Codex, |frame, _| {
                seen.push(frame.unwrap_err().to_owned());
                (true, false)
            });
            assert_eq!(seen.len(), 1);
            assert!(seen[0].contains(reason), "{seen:?}");
        }
    }

    #[test]
    fn the_helper_caps_config_frames_but_keeps_large_thread_replies() {
        use crate::codex::snapshot::{MAX_FRAME, READ_ID};
        let config = format!("{{\"id\":\"{READ_ID}\",\"result\":{{}}}}\n");
        let large = "x".repeat(MAX_FRAME);
        let input = format!("{config}{{\"id\":\"open\",\"result\":{{\"history\":\"{large}\"}}}}\n");
        for validated in [false, true] {
            let mut seen = Vec::new();
            OutReader::default().read_turn_events(input.as_bytes(), Provider::Codex, |frame, _| {
                match frame {
                    Ok(v) if v["id"] == READ_ID => {
                        seen.push(READ_ID.to_owned());
                        return (true, validated);
                    }
                    Ok(v) => {
                        assert_eq!(v["result"]["history"].as_str().unwrap().len(), MAX_FRAME);
                        seen.push("open".to_owned());
                    }
                    Err(why) => seen.push(why.to_owned()),
                }
                (true, false)
            });
            assert_eq!(seen.len(), 2);
            assert_eq!(seen[0], READ_ID);
            if validated {
                assert_eq!(seen[1], "open");
            } else {
                assert!(seen[1].contains("exceeded 8 MiB"));
            }
        }
    }

    /// A line past the bound is let go as it comes, whoever sent it, and what
    /// follows is read where the reader says to go on.
    #[test]
    fn a_line_too_long_is_not_held_and_the_next_is_read() {
        let input = format!("one\n{}\ntwo\n{}", "x".repeat(200 * 1024), "y".repeat(70 * 1024));
        let mut seen = Vec::new();
        OutReader::default().read_bounded_lines(
            input.as_bytes(),
            || 64 * 1024,
            |line| {
                seen.push(line.map(|line| String::from_utf8_lossy(line).trim_end().to_string()));
                true
            },
        );
        assert_eq!(seen, [Some("one".into()), None, Some("two".into()), None]);
        let mut lines = 0;
        OutReader::default().read_bounded_lines(
            input.as_bytes(),
            || 64 * 1024,
            |line| {
                lines += 1;
                line.is_some()
            },
        );
        assert_eq!(lines, 2, "it stops where it is told to");
    }

    /// A Claude Code line too long to read ends its turn, its error for whoever
    /// waits on it, and nothing more of the process is read. No text goes
    /// unsaid: what the CLI had not said it took in is its sender's again, as
    /// one it may have got, and what was queued starts the next turn.
    #[test]
    fn a_claude_line_too_long_ends_the_turn_saying_so() {
        let id = "claude-long-line";
        let mut e = entry(Provider::Claude);
        let lines = feeding(&mut e);
        e.in_flight = vec![pending("batch", "started on")];
        e.fed = vec![pending("joined", "joined it")];
        e.queue = vec!["for the next".into()];
        lock().entries.insert(id.to_owned(), e);
        let on = take_frame(id, Provider::Claude, &OutReader::default(), Err(TOO_LONG), std::time::Instant::now(), None);
        assert_eq!(on, (false, false));
        assert!(matches!(lines.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected)), "its stdin is closed");
        let told = undelivered_for(id, "x", false);
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(told.iter().all(|text| text.contains("MAY have reached it")), "{told:?}");
        assert!(told[0].ends_with("started on") && told[1].ends_with("joined it"), "{told:?}");
        {
            let r = lock();
            let e = &r.entries[id];
            assert!(e.error.as_deref().is_some_and(|why| why.contains("over 256 MB")), "{:?}", e.error);
            assert!(e.run.as_ref().is_some_and(|run| run.luna_stopped));
        }
        let mut next = String::new();
        turn_over_with(id, None, |_, text| {
            next = text.into();
            Ok(())
        });
        assert_eq!(next, "for the next");
        assert_eq!(lock().entries.remove(id).unwrap().undelivered.len(), 2, "still its sender's");
    }

    #[test]
    fn startup_stderr_keeps_diagnostics_without_tokens_or_source_excerpts() {
        let id = "codex-startup-stderr";
        let mut e = entry(Provider::Codex);
        e.spec.token = Some("exact-secret".into());
        let rpc = Rpc::new(Value::Null, String::new(), String::new(), String::new(), false);
        e.run = Some(Run { rpc: Some(rpc), ..Run::claimed(Some(1), 0) });
        lock().entries.insert(id.to_owned(), e);
        let reader = OutReader::default();
        let kept = Mutex::new(Stderr::default());
        let mut at = StderrAt::default();
        let mut read = |line: &[u8]| take_turn_stderr(id, Provider::Codex, &reader, &kept, &mut at, line);
        read(b"login rejected: Authorization: Bearer short");
        read(b"  2 | a private config value");
        read(b"Authorization: Bearer");
        read(b"split-secret and exact-secret");
        let safe = ["login rejected: Authorization: <redacted> <redacted>", "Authorization: <redacted>", "<redacted> and <redacted>"];
        assert_eq!(kept.lock().unwrap().text(None), format!("{}\n", safe.join("\n")));
        {
            let mut entries = lock();
            let e = entries.entries.get_mut(id).unwrap();
            assert_eq!(e.log.iter().cloned().collect::<Vec<_>>(), safe.map(|line| format!("startup stderr: {line}")));
            let rpc = e.run.as_mut().unwrap().rpc.as_mut().unwrap();
            rpc.thread_opened = true;
            rpc.broken = Some("settings mismatch".into());
        }
        assert!(read(b"last words after thread open"));
        assert!(kept.lock().unwrap().text(None).ends_with("last words after thread open\n"));
        // A secret that a later line names is no line of the start.
        assert!(read(b"password:") && read(b"short tail"));
        assert!(kept.lock().unwrap().text(None).ends_with("password:\n<redacted> tail\n"));
        assert_eq!(lock().entries[id].log.back().map(String::as_str), Some("stderr: short tail"), "its own record has it as it came");
        lock().entries.remove(id);
    }

    #[test]
    fn the_log_gets_no_hub_secret() {
        crate::hub::start();
        let hook = crate::hub::hook_url("log-1").expect("the hub is listening");
        let args: Vec<String> = ["-c".into(), format!("hooks.Stop=[{{command='curl {hook}'}}]"), "--model".into(), "opus".into()].into();
        let shown = args_for_log("log-1", &args);
        assert!(shown == "-c hooks.Stop=[{command='curl <hook-url>'}] --model opus", "only the hook URL is redacted");
    }

    #[test]
    fn a_turns_line_keeps_the_arguments_that_vary() {
        let shown = |line: &str| args_for_log("log-2", &line.split(' ').map(str::to_owned).collect::<Vec<_>>());
        let claude = "-p --input-format stream-json --output-format stream-json --verbose --replay-user-messages --model opus \
                      --resume a1 --permission-prompt-tool stdio --mcp-config m.json --allowedTools a,b --settings s.json --add-dir d";
        let claude: Vec<&str> = claude.split_whitespace().collect();
        assert_eq!(shown(&claude.join(" ")), "--model opus --resume a1");
        let codex = format!("app-server --listen stdio:// -c {} -c approval_policy=\"never\"", crate::codex::snapshot::NO_STARTUP_PLUGINS);
        assert_eq!(shown(&codex), "-c approval_policy=\"never\"");
    }

    #[test]
    fn a_turn_is_not_started_as_administrator() {
        // Refused before the helper is even looked up: no such helper is what
        // a process that may start one says.
        crate::elevation::refuse_here(Some(crate::elevation::ADMIN));
        let why = crate::elevation::refusal().map(String::from);
        let refused = spawn_turn("no-such-helper", "hi", None);
        crate::elevation::refuse_here(None);
        assert_eq!(refused.err(), why);
    }

    #[test]
    fn a_turns_last_events_are_read_with_a_stray_holding_the_pipe() {
        let events = [r#"{"type":"assistant"}"#, "not json", r#"{"type":"result"}"#];
        let started = std::time::Instant::now();
        assert_eq!(drained_with_a_stray(&events, std::time::Duration::ZERO), ["assistant", "result"]);
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "and the stray is not waited out");
    }

    #[test]
    fn however_slowly_the_last_events_are_taken_none_is_left_behind() {
        // Each behind a stalled lock: more than a turn's end used to give them.
        let events = [r#"{"type":"one"}"#, r#"{"type":"two"}"#, r#"{"type":"result"}"#];
        assert_eq!(drained_with_a_stray(&events, std::time::Duration::from_millis(900)), ["one", "two", "result"]);
    }

    #[test]
    fn a_read_just_begun_after_a_slow_event_is_no_sign_that_the_pipe_is_empty() {
        use std::time::Duration;
        /// Gives each line a moment after it is asked for, then nothing more.
        struct Late(std::vec::IntoIter<&'static [u8]>, std::sync::mpsc::Receiver<()>);
        impl std::io::Read for Late {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let Some(line) = self.0.next() else {
                    let _ = self.1.recv();
                    return Ok(0);
                };
                std::thread::sleep(Duration::from_millis(200));
                buf[..line.len()].copy_from_slice(line);
                Ok(line.len())
            }
        }
        let (stray, held) = std::sync::mpsc::channel();
        let out = Late(vec![b"{\"type\":\"one\"}\n" as &[u8], b"{\"type\":\"result\"}\n"].into_iter(), held);
        let reader = std::sync::Arc::new(OutReader::default());
        let got = std::sync::Arc::new(Mutex::new(Vec::new()));
        let (drained, read_out) = std::sync::mpsc::channel::<()>();
        let (on_it, into) = (reader.clone(), got.clone());
        std::thread::spawn(move || {
            let _drained = drained;
            on_it.read_events(out, |v| {
                let kind = v["type"].as_str().unwrap_or("").to_string();
                if kind == "one" {
                    std::thread::sleep(Duration::from_millis(2500));
                }
                into.lock().unwrap().push(kind);
                true
            });
        });
        reader.await_last_words(&read_out, Duration::from_secs(2), Duration::from_secs(20));
        assert_eq!(*got.lock().unwrap(), ["one", "result"]);
        drop(stray);
    }

    #[test]
    fn a_pipe_that_closes_ends_the_wait_at_once_and_a_last_line_counts_without_its_end() {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        tx.send(br#"{"type":"a"}"#.to_vec()).unwrap();
        tx.send(b"\n{\"type\":\"b\"}\n{\"ty".to_vec()).unwrap();
        tx.send(br#"pe":"c"}"#.to_vec()).unwrap();
        drop(tx);
        let reader = OutReader::default();
        let mut got = Vec::new();
        reader.read_events(Pipe(rx), |v| {
            got.push(v["type"].as_str().unwrap_or("").to_string());
            true
        });
        assert_eq!(got, ["a", "b", "c"], "split across reads, and the last with no line end");
        let (drained, read_out) = std::sync::mpsc::channel::<()>();
        drop(drained);
        let started = std::time::Instant::now();
        reader.await_last_words(&read_out, std::time::Duration::from_secs(9), std::time::Duration::from_secs(9));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    /// 2.1.322's own words, the wait in any unit it writes, kept as the stop
    /// of the turn it came in. Who is to hear of it is the delivery tests'.
    #[test]
    fn the_clis_word_that_it_stopped_background_work_is_kept_for_its_turn() {
        let said = "Background tasks still running 10m after the last turn (2 agents: \"refactor\", \"tests\"); stopping them. Set CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0 to wait indefinitely.";
        assert!(stops_background(said));
        assert!(stops_background(&said.replace("10m", "1h 30m")));
        assert!(!stops_background("Background tasks still running"), "not without what it does about them");
        assert!(!stops_background("Error: Background tasks still running; stopping them."), "only the CLI's own line");
        let id = "bg-stopped";
        lock().entries.insert(id.into(), entry(Provider::Claude));
        let reader = OutReader::default();
        assert!(take_stderr(id, &reader, b"some warning"));
        let turns = || lock().entries[id].observed.losses.iter().map(|l| l.turn).collect::<Vec<_>>();
        assert!(turns().is_empty());
        assert!(take_stderr(id, &reader, said.as_bytes()));
        assert_eq!(turns(), [1], "the stop of the turn under way");
        assert!(!background_stopped(id), "nobody was owed anything of it: nobody to tell");
        lock().entries.get_mut(id).unwrap().turns_ended = 1;
        reader.over.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(take_stderr(id, &reader, said.as_bytes()));
        assert_eq!(turns(), [1], "said after its turn is over: not this helper's");
        lock().entries.remove(id);
    }

    /// What text joined a Claude Code turn waits behind (events.rs
    /// `waits_behind_tool`), from 2.1.325's captured streams as its reader
    /// takes them (`read_turn_events`, `take_frame`), a line at a time: a call
    /// is under way from its `tool_use` to its `tool_result`; one its CLI asks
    /// permission for runs from the answer's echo, a Bash call from its task's
    /// start. Nothing is named once the turn is being stopped, after a
    /// `result` (one that failed too), once its process has exited without
    /// one, nor after a restart.
    #[test]
    fn what_a_send_waits_behind_comes_and_goes_with_the_stream() {
        const PERMISSIONS: &str = include_str!("testdata/permissions-2.1.325.jsonl");
        const INTERRUPTED_STREAM: &str = include_str!("testdata/interrupt-2.1.325.jsonl");
        let id = "ot-reader";
        let lines = |stream: &'static str| stream.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>();
        let take = |line: &str| {
            let reader = OutReader::default();
            let bytes = format!("{line}\n").into_bytes();
            reader.read_turn_events(bytes.as_slice(), Provider::Claude, |frame, at| {
                take_frame(id, Provider::Claude, &reader, frame, at, None)
            });
        };
        // A turn with text of its sender's on its stdin, not yet taken in.
        let joined = || {
            let mut e = entry(Provider::Claude);
            let feed = feeding(&mut e);
            lock().entries.insert(id.into(), e);
            let (placed, qid) = send_tracked(id, Queued::new(Some("ot-parent".into()), "and the docs".into())).unwrap();
            assert_eq!(placed, Placed::Joined);
            (feed, qid)
        };
        let waits = |qid: &str| waits_behind_tool(id, qid).map(|(tool, ms)| (tool, ms < 5_000));
        let older = |ms: u64| {
            for t in lock().entries.get_mut(id).unwrap().run.as_mut().unwrap().open_tools.iter_mut() {
                t.since_ms -= ms;
            }
        };
        let open = || lock().entries[id].run.as_ref().map_or(0, |run| run.open_tools.len());
        let fresh = Some(("Bash".to_string(), true));

        // Two Bash calls, each asked for and allowed, then the answer.
        let (_feed, qid) = joined();
        let stream = lines(PERMISSIONS);
        take(stream[0]);
        assert_eq!(waits(&qid), None, "no call yet");
        take(stream[1]);
        assert_eq!(waits(&qid), fresh, "its tool_use");
        take(stream[2]);
        assert_eq!(waits(&qid), None, "it waits on its permission, not on a tool");
        lock().entries.get_mut(id).unwrap().held.clear();
        older(60_000);
        take(stream[3]);
        assert_eq!(waits(&qid), fresh, "it runs from the answer's echo, not from the call");
        take(stream[4]);
        assert_eq!(waits(&qid), None, "its tool_result");
        for line in &stream[5..] {
            take(line);
            lock().entries.get_mut(id).unwrap().held.clear();
        }
        assert_eq!(open(), 0, "the turn's result");

        // A Bash call Luna stops: its tool_use (the capture has none; this one
        // is shaped as the calls above), its ask, its task, the interrupt.
        let (_feed, qid) = joined();
        let call = r#"{"type":"assistant","message":{"model":"claude-haiku-5-5","role":"assistant","content":[{"type":"tool_use","id":"toolu_01DDTpe9R4AjpWjXXB1KCdht","name":"Bash","input":{"command":"ping -n 40 127.0.0.1"}}]},"parent_tool_use_id":null}"#;
        let stream = lines(INTERRUPTED_STREAM);
        take(stream[0]);
        take(stream[1]);
        take(call);
        take(stream[2]);
        lock().entries.get_mut(id).unwrap().held.clear();
        take(stream[3]);
        assert_eq!(waits(&qid), fresh);
        older(60_000);
        take(stream[4]);
        assert_eq!(waits(&qid), fresh, "a Bash call runs from its task's start");
        lock().entries.get_mut(id).unwrap().run.as_mut().unwrap().interrupt = Some("luna-int-1".into());
        assert_eq!(waits(&qid), None, "being stopped, it waits on no tool");
        for line in &stream[5..] {
            take(line);
        }
        assert_eq!(lock().entries[id].error.as_deref(), Some(INTERRUPTED));
        assert_eq!(open(), 0, "a result that failed ends them too");

        // A process gone with a call open and no result.
        let (_feed, qid) = joined();
        take(call);
        assert_eq!(waits(&qid), fresh);
        lock().entries.get_mut(id).unwrap().run.as_mut().unwrap().exited = true;
        assert_eq!(waits(&qid), None, "its pipes still drain, but it runs nothing");
        turn_over_with(id, Some(1), |_, _| Ok(()));
        assert_eq!(open(), 0);

        // A core restart: the next core knows of no call under way.
        let (_feed, _) = joined();
        take(call);
        assert_eq!(open(), 1);
        restart_for_test(id);
        assert_eq!(open(), 0);
        lock().entries.remove(id);
    }

    #[test]
    fn an_event_of_a_turn_over_lands_in_nothing() {
        let id = "ev-after";
        lock().entries.insert(id.into(), entry(Provider::Codex));
        let reader = OutReader::default();
        let failed = json!({ "method": "error", "params": { "error": { "message": "boom" }, "willRetry": false } });
        assert!(take_event(id, Provider::Codex, &reader, &failed));
        assert_eq!(last_error(id).as_deref(), Some("boom"));
        lock().entries.get_mut(id).unwrap().error = None;
        // The turn is over and the next may be on: this one's words stay out of it.
        reader.over.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(take_event(id, Provider::Codex, &reader, &failed), "it reads on, to keep the pipe drained");
        assert_eq!(last_error(id), None);
        lock().entries.remove(id);
        let reader = OutReader::default();
        assert!(!take_event(id, Provider::Codex, &reader, &failed), "the helper is gone: no more to read for");
    }

    /// What may be a secret is taken out of a CLI's words: what a scheme or a
    /// key names, a URL's path, a long run that looks like a key.
    #[test]
    fn a_clis_words_are_kept_without_what_may_be_a_secret() {
        assert_eq!(redacted("API Error: 401 authentication_error"), "API Error: 401 authentication_error");
        assert_eq!(redacted("https://api.anthropic.com"), "https://api.anthropic.com");
        for (case, raw, want) in [
            ("authorization header", "Authorization: Bearer abc.def", "Authorization: <redacted> <redacted>"),
            ("a scheme alone", "sent Bearer abc.def then", "sent Bearer <redacted> then"),
            (
                "hook URL",
                "posting to http://127.0.0.1:50101/hook/c1/0123456789abcdef?x=1 failed",
                "posting to http://127.0.0.1:50101/<redacted> failed",
            ),
            ("basic header", "Authorization: Basic dTpw", "Authorization: <redacted> <redacted>"),
            ("JSON basic", r#"{"authorization":"Basic dTpw","a":1}"#, r#"{"authorization":<redacted> <redacted>"#),
            ("basic, its value on the next line", "authorization: basic\ndTpw rest", "authorization: <redacted>\n<redacted> rest"),
            ("a secret that ends as a scheme does", "Authorization: Basic abcbasic next", "Authorization: <redacted> <redacted> next"),
            ("one that is due, then a key", r#"Basic "token":"dTpw" next"#, "Basic <redacted> next"),
            ("a value that ends as a scheme does", "token=abcbasic next", "token=<redacted> next"),
            ("a value that is a scheme's name", "password: basic next", "password: <redacted> <redacted>"),
            ("a scheme at a URL's end", "https://u:p@proxy.example/basic dTpw", "https://<redacted>@proxy.example/<redacted> <redacted>"),
            ("API key", "key sk-ant-api03-abcdefgh12345678XYZ, then", "key <redacted>, then"),
            ("token assignment", "token=0123456789abcdef0123456789abcdef01234567;", "token=<redacted>"),
            ("JSON bearer", r#"headers {"authorization":"Bearer abc123"}"#, r#"headers {"authorization":<redacted> <redacted>"#),
            ("JSON token", r#"{"token":"short","model":"x"}"#, r#"{"token":<redacted>"#),
            ("JSON access token", r#""access_token": "short", next"#, r#""access_token": <redacted> next"#),
            ("HTTPS proxy", "https://user:pass@proxy.example:8080/x?y", "https://<redacted>@proxy.example:8080/<redacted>"),
            ("SOCKS proxy", "socks5://u:p@host", "socks5://<redacted>@host"),
        ] {
            assert!(redacted(raw) == want, "{case}");
        }
        assert_eq!(redacted("tokens: 5 used"), "tokens: 5 used", "a word that only begins like a key");
        assert_eq!(redacted("a_long_identifier_without_digits_at_all"), "a_long_identifier_without_digits_at_all");
        assert_eq!(redacted("abcbasic next"), "abcbasic next", "a word that only ends like a scheme");
    }

    /// Redacted before it is cut or let go: neither keeps a value without what
    /// named it.
    #[test]
    fn a_turns_stderr_is_redacted_before_it_is_cut() {
        for provider in [Provider::Claude, Provider::Codex] {
            let id = format!("stderr-cut-{}", provider.as_str());
            lock().entries.insert(id.clone(), entry(provider));
            let (reader, kept, mut at) = (OutReader::default(), Mutex::new(Stderr::default()), StderrAt::default());
            let mut read = |line: &str| assert!(take_turn_stderr(&id, provider, &reader, &kept, &mut at, line.as_bytes()));
            // What names it is cut off its own line's start.
            read(&format!("Bearer {} end", "s!".repeat(STDERR_KEPT)));
            assert_eq!(kept.lock().unwrap().text(None), "Bearer <redacted> end\n");
            // And what names it is on a line that is let go.
            read("password:");
            read(&format!("short-value {}", "x ".repeat(STDERR_KEPT / 2 - 10)));
            let text = kept.lock().unwrap().text(None);
            assert!(text.starts_with("<redacted> x") && !text.contains("password"), "only its own line is left");
            assert_eq!(kept.lock().unwrap().came, 3);
            lock().entries.remove(&id);
        }
    }

    /// Luna's log says of a failed turn what kind of failure it was; the CLI's
    /// words, which can be the conversation's, are in the helper's record.
    #[test]
    fn a_failed_turns_log_line_has_none_of_the_clis_words() {
        let id = "failed-words";
        let mut stderr = Stderr::default();
        stderr.push(b"stderr words of a private plan", std::time::Instant::now());
        // As each CLI says it: its words, and what the log has instead.
        let claude = |said: &str| json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "result": said });
        let codex = |error: Value| json!({ "method": "error", "params": { "error": error, "willRetry": false } });
        for (provider, event, kind) in [
            (Provider::Claude, claude("words of a private plan"), "a result that says it failed: error_during_execution"),
            (
                Provider::Claude,
                claude("API Error: 529 words of a private plan"),
                "a result that says it failed: error_during_execution, API error 529",
            ),
            (
                Provider::Claude,
                json!({ "type": "result", "subtype": "success", "is_error": true, "result": "words of a private plan" }),
                "a result that says it failed; lines",
            ),
            (Provider::Claude, claude("Please run /login, words of a private plan"), "a sign-in missing or expired"),
            (Provider::Codex, codex(json!({ "message": "words of a private plan" })), "its server said the turn failed"),
            (
                Provider::Codex,
                codex(
                    json!({ "message": "words of a private plan", "codexErrorInfo": { "responseStreamDisconnected": { "httpStatusCode": 502 } } }),
                ),
                "its server said the turn failed: response_stream_disconnected, HTTP 502",
            ),
            (
                Provider::Codex,
                codex(json!({ "message": "words of a private plan", "codexErrorInfo": "a private plan" })),
                "its server said the turn failed; lines",
            ),
        ] {
            let mut e = entry(provider);
            e.run = Some(Run::claimed(Some(1), 0));
            lock().entries.insert(id.into(), e);
            let reader = OutReader::default();
            take_event(id, provider, &reader, &event);
            assert!(last_error(id).unwrap().contains("words of a private plan"), "whoever asks for its error gets it all");
            let (line, stopped) = failed_end(id, provider, Some(1), &stderr).unwrap();
            assert!(!line.contains("private plan") && line.contains(kind) && !stopped, "{line}");
            assert!(line.contains("exited with code 1") && line.contains("lines on stderr: 1"), "{line}");
            assert!(lock().entries[id].log.iter().any(|said| said.contains("words of a private plan")), "and so does its own record");
            // Luna's own words, put in the place of the CLI's, are logged.
            let mut r = lock();
            let e = r.entries.get_mut(id).unwrap();
            e.error = Some(INTERRUPTED.into());
            e.run.as_mut().unwrap().luna_stopped = true;
            drop(r);
            let (line, stopped) = failed_end(id, provider, None, &stderr).unwrap();
            assert!(line.contains(INTERRUPTED) && line.contains("was killed") && stopped, "{line}");
            lock().entries.remove(id);
        }
    }

    /// Nobody reading stdin holds the writer and nothing else; what got in stays
    /// in order; its going ends the writer.
    #[test]
    fn a_stdin_nobody_reads_holds_up_nothing_but_its_writer() {
        let (open, pass) = std::sync::mpsc::channel();
        let wrote = std::sync::Arc::new(Mutex::new(Vec::new()));
        let stdin = Stalled { pass, wrote: wrote.clone() };
        let (feed, lines) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || feed_stdin(stdin, "first\n", lines));
        let started = std::time::Instant::now();
        for n in 0..10_000 {
            feed.send(format!("{n}\n")).unwrap();
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(5), "a send does not wait for the pipe");
        open.send(()).unwrap();
        open.send(()).unwrap();
        drop(feed);
        // The pipe breaks: the writer goes with most of it unwritten.
        drop(open);
        writer.join().unwrap();
        assert_eq!(String::from_utf8(wrote.lock().unwrap().clone()).unwrap(), "first\n0\n");
    }

    #[test]
    fn stdin_ends_when_its_lines_do() {
        let (feed, lines) = std::sync::mpsc::channel::<String>();
        feed.send("second\n".into()).unwrap();
        drop(feed);
        let mut out = Vec::new();
        feed_stdin(&mut out, "first\n", lines);
        assert_eq!(out, b"first\nsecond\n");
    }

    #[test]
    fn a_turn_notes_the_line_of_what_it_starts_on_while_nothing_names_it() {
        let mut e = entry(Provider::Claude);
        note_opening(&mut e, "do A", "a-id");
        assert_eq!((e.opening.as_deref(), e.opening_id.as_deref()), (Some("do A"), Some("a-id")));
        e.session = Some("sid".into());
        note_opening(&mut e, "do B", "b-id");
        assert_eq!((e.opening.as_deref(), e.opening_id.as_deref()), (None, None));
    }

    /// Settings this core never read refuse a helper's turn, either CLI's,
    /// and what was sent to it waits.
    #[test]
    fn unread_settings_refuse_a_turn_and_keep_what_it_was_for() {
        use crate::settings::{OwnSettings, UNREAD};
        let own = OwnSettings::new("turns", Some(OwnSettings::CUT));
        for (id, provider) in [("unread-claude", Provider::Claude), ("unread-codex", Provider::Codex)] {
            let why = spawn_turn(id, "hi", None).unwrap_err();
            assert!(why.starts_with(UNREAD) && why.contains("settings.json"), "{why}");
            let mut e = entry(provider);
            e.run = Some(Run::claimed(None, 0));
            e.in_flight = vec!["sent".into()];
            lock().entries.insert(id.into(), e);
            let _ = run_turn_with(id, None, || spawn_turn(id, "sent", None));
            {
                let r = lock();
                let e = &r.entries[id];
                assert!(e.run.is_none() && e.error.is_none() && e.undelivered.is_empty(), "{id}");
                assert_eq!(e.queue, ["sent"]);
            }
            gone_for_test(id);
        }
        own.write("{}");
        assert!(!spawn_turn("unread-claude", "hi", None).unwrap_err().starts_with(UNREAD));
    }

    /// A turn the gate refuses (a power-off being decided) is not an error to
    /// its senders: its batch waits, ahead of what came behind it.
    #[test]
    fn a_turn_refused_at_the_gate_keeps_its_batch_queued() {
        let mut e = entry(Provider::Claude);
        e.run = Some(Run::claimed(None, 0));
        e.in_flight = vec!["flying".into()];
        e.queue = vec!["behind it".into()];
        lock().entries.insert("gate-refused".into(), e);
        assert!(requeue_refused("gate-refused", claimed_start("gate-refused")));
        {
            let r = lock();
            let e = &r.entries["gate-refused"];
            assert!(e.run.is_none() && e.in_flight.is_empty(), "the claim is given back");
            assert_eq!(e.queue, ["flying", "behind it"]);
            assert!(e.error.is_none() && e.undelivered.is_empty() && e.turns_ended == 0, "not an ended turn, nothing handed back");
        }
        // No batch (an opening prompt), a stop's claim, or Luna's own stop: the error path.
        let mut opening = entry(Provider::Claude);
        opening.run = Some(Run::claimed(None, 0));
        lock().entries.insert("gate-opening".into(), opening);
        assert!(!requeue_refused("gate-opening", claimed_start("gate-opening")));
        let mut cut = entry(Provider::Claude);
        cut.run = Some(Run::claimed(None, 0));
        cut.in_flight = vec!["flying".into()];
        cut.cut_short = true;
        lock().entries.insert("gate-cut".into(), cut);
        assert!(!requeue_refused("gate-cut", claimed_start("gate-cut")));
        let mut r = lock();
        for id in ["gate-refused", "gate-opening", "gate-cut"] {
            r.entries.remove(id);
        }
    }

    /// A send to an idle helper that the
    /// gate refuses while the sessions are stopped for an update waits in the
    /// queue: not an ended turn, nothing failed or handed back, for a
    /// call-off to start or the next core to keep for its sender.
    #[test]
    fn a_send_the_update_gate_refuses_waits_in_the_queue() {
        let _alone = crate::agents::stops_for_test();
        let id = "gate-update-send";
        crate::starts::under_update_for_test(id);
        for provider in [Provider::Claude, Provider::Codex] {
            lock().entries.insert(id.into(), entry(provider));
            let stopping = crate::agents::freeze_for_update(None, crate::agents::update_call_offs()).unwrap();
            assert_eq!(send(id, "after the stop", Some("gate-caller")), Ok(Placed::Started), "{provider:?}");
            {
                let r = lock();
                let e = &r.entries[id];
                assert!(e.run.is_none() && e.in_flight.is_empty(), "{provider:?}: the claim is given back");
                assert_eq!(e.queue, ["after the stop"], "{provider:?}");
                assert!(e.error.is_none() && e.undelivered.is_empty() && e.turns_ended == 0, "{provider:?}: not an ended turn");
            }
            drop(stopping);
            crate::agents::call_off_update();
            lock().entries.remove(id);
        }
    }
}
