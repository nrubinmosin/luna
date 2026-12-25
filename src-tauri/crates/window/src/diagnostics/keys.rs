//! Samples the newest key and the start of a run of unanswered input.
//! PTY output is a byte stream, so the association is temporal.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const SLOW_US: u64 = 500_000;
pub const SAMPLE_US: u64 = 60_000_000;
const RUN_GAP_US: u64 = 5_000_000;
const RUN_KEYS: u32 = 3;
// The low bit marks a fresh run without adding anything to the send payload.
pub const FIRST_KEY: u64 = 1;

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoreOutput {
    pub id: u64,
    pub received_us: u64,
    pub read_us: u64,
    pub receive_to_write_us: u64,
    pub write_to_read_us: u64,
    pub read_to_emit_us: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub raced_write: bool,
    /// How much of `write_to_read_us` the core's own reader was not back at
    /// the PTY. Only on a wait long enough to be in a record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reader_busy_us: Option<u64>,
}

impl CoreOutput {
    pub fn bounded(self) -> Option<Self> {
        (self.id != 0
            && self.reader_busy_us.is_none_or(|busy| busy <= self.write_to_read_us)
            && self.receive_to_write_us.checked_add(self.write_to_read_us)?.checked_add(self.read_to_emit_us)? <= SAMPLE_US)
            .then_some(self)
    }

    pub fn from_payload(payload: &serde_json::Value) -> Option<Self> {
        use serde::Deserialize as _;
        Self::deserialize(payload.get("key_timing")?).ok()?.bounded()
    }
}

#[derive(Clone, Copy, Default, serde::Serialize)]
pub struct Timing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest: Option<CoreOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first: Option<CoreOutput>,
}

impl Timing {
    pub fn from_payload(payload: &serde_json::Value) -> Self {
        use serde::Deserialize as _;
        let Some(timing) = payload.get("key_timing") else { return Self::default() };
        let field = |name| CoreOutput::deserialize(timing.get(name)?).ok()?.bounded();
        Self { newest: field("newest").or_else(|| CoreOutput::from_payload(payload)), first: field("first") }
    }
}

#[derive(Clone, Copy)]
pub struct Arrival {
    pub timing: Timing,
    pub at: u64,
}

#[derive(Clone, Copy)]
struct Key {
    id: u64,
    at: u64,
    sent: u64,
}

#[derive(Clone, Copy)]
struct Run {
    first: Key,
    last: u64,
    keys: u32,
    announced: bool,
}

impl Run {
    fn stalled(self, now: u64) -> bool {
        self.keys >= RUN_KEYS && (SLOW_US..=SAMPLE_US).contains(&now.saturating_sub(self.first.at))
    }

    fn includes_later(self, id: u64, newest: u64) -> bool {
        // The high bits identify the window process. The low sequence wraps.
        let span = (newest as u32).wrapping_sub(self.first.id as u32);
        let distance = (id as u32).wrapping_sub(self.first.id as u32);
        id >> 32 == self.first.id >> 32 && id & FIRST_KEY == 0 && distance != 0 && distance <= span
    }
}

struct Sample {
    id: u64,
    route: u64,
    remote: bool,
    key: Key,
    run: Option<Run>,
    paint: Option<PendingPaint>,
    newest_reported: bool,
    focus_epoch: u64,
}

struct PendingPaint {
    trace: u64,
    output: Arrival,
    first: Option<CoreOutput>,
    closes_run: bool,
    parsed: bool,
}

pub type Stages = [Option<u64>; 6];

#[derive(Clone, Copy)]
pub struct Latency {
    pub kind: &'static str,
    pub detail: &'static str,
    pub total_us: u64,
    pub keys: Option<u32>,
    pub stage: Option<&'static str>,
    pub stages: Option<Stages>,
    pub reader_busy_us: Option<u64>,
    pub abandoned: Option<Abandoned>,
}

/// What the window knows of a run that ended with no answer painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Abandoned {
    pub ended_by: &'static str,
    pub waited_for: &'static str,
    pub last_key_us: u64,
    pub window_queue_us: u64,
}

type Report = fn(Latency);

/// The key timing of one window process: the sample in hand and what numbers
/// it. The app has one, behind the functions below; a test takes its own, so
/// that what other tests type, paint and unfocus is none of its business.
struct Tracker {
    report: OnceLock<Report>,
    clock: OnceLock<fn() -> u64>,
    sample: Mutex<Option<Sample>>,
    current: AtomicU64,
    has_sample: AtomicBool,
    route: AtomicU64,
    next: AtomicU64,
    next_paint: AtomicU64,
    focus_epoch: AtomicU64,
}

static TRACKER: Tracker = Tracker::new();

thread_local! {
    static WIRE_ID: Cell<u64> = const { Cell::new(0) };
    static INPUT_AT: Cell<u64> = const { Cell::new(0) };
}

pub struct InputTime(u64);

/// Scope the timestamp to a platform input message or a terminal key handler.
/// Nested handlers keep the earlier timestamp.
pub fn input_time() -> InputTime {
    let previous = INPUT_AT.get();
    if previous == 0 && TRACKER.clock.get().is_some() {
        // One that waited longer than a sample lasts is no part of one.
        let age_us = u64::try_from(message_age().as_micros()).ok().filter(|age| *age <= SAMPLE_US).unwrap_or(0);
        INPUT_AT.set(now_us().saturating_sub(age_us));
    }
    InputTime(previous)
}

/// How long ago the message now handled was made, as Windows tells it; nothing
/// on another platform. Asked of the message itself, as GPUI's loop hands a
/// key press to the window before any window procedure has it. For a key press
/// that is when the key went down. A character's is only when Windows made it
/// of its key press, as that was handled.
pub(crate) fn message_age() -> Duration {
    #[cfg(test)]
    return MESSAGE_AGE.get();
    // SAFETY: both functions read timestamps without pointers.
    #[cfg(all(windows, not(test)))]
    return unsafe {
        use windows::Win32::{System::SystemInformation::GetTickCount64, UI::WindowsAndMessaging::GetMessageTime};
        ticks_between(GetMessageTime() as u32, GetTickCount64() as u32)
    };
    #[cfg(not(any(windows, test)))]
    Duration::ZERO
}

/// The message clock is the low 32 bits of the system's tick count, in
/// milliseconds: it wraps around after 49 days. A message can be stamped a
/// moment ahead of the count.
#[cfg(any(windows, test))]
fn ticks_between(at: u32, now: u32) -> Duration {
    Duration::from_millis(u64::try_from(now.wrapping_sub(at) as i32).unwrap_or(0))
}

#[cfg(test)]
thread_local! {
    /// What `message_age` says to a test, in this thread.
    pub(crate) static MESSAGE_AGE: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

impl Drop for InputTime {
    fn drop(&mut self) {
        INPUT_AT.set(self.0);
    }
}

pub fn enable(clock: fn() -> u64, report: Report) {
    TRACKER.enable(clock, report);
}

pub fn now_us() -> u64 {
    TRACKER.now_us()
}

pub(crate) fn begin(route: u64, remote: bool) -> u64 {
    TRACKER.begin(route, remote)
}

pub(crate) fn sending(id: u64, send: impl FnOnce() -> bool) -> bool {
    TRACKER.sending(id, send)
}

pub fn wire_id(cmd: &str) -> u64 {
    if cmd == "write_session" { WIRE_ID.get() } else { 0 }
}

pub fn awaiting(id: u64) -> bool {
    TRACKER.awaiting(id)
}

pub fn tracking() -> bool {
    TRACKER.tracking()
}

/// The parser calls this only for live bytes it is about to queue.
pub(crate) fn arrived(route: u64, output: Arrival) -> u64 {
    TRACKER.arrived(route, output)
}

pub(crate) fn parsed(route: u64, trace: u64) {
    TRACKER.parsed(route, trace);
}

/// The key a frame of the pane's text answers. `seen`: the pane has the keyboard
/// in the window in front. Where it has not (a dialog lies over it, another
/// window is in front), nobody waits for the paint, and the next one the pane
/// gets says when that was over, not how long a key took: the key is let go.
pub(crate) fn frame(route: u64, seen: bool) -> u64 {
    TRACKER.frame(route, seen)
}

pub(crate) fn paint(trace: u64) {
    TRACKER.paint(trace);
}

/// `why`: `left-pane` where the person left it, else what became of the pane.
pub(crate) fn detach(route: u64, why: &'static str) {
    TRACKER.detach(route, why);
}

pub fn unfocused() {
    TRACKER.unfocused();
}

/// The event loop is leaving; no later paint or watchdog tick will retire it.
pub fn finish_window() {
    TRACKER.finish_window();
}

pub fn expire() {
    TRACKER.expire();
}

impl Tracker {
    const fn new() -> Self {
        Self {
            report: OnceLock::new(),
            clock: OnceLock::new(),
            sample: Mutex::new(None),
            current: AtomicU64::new(0),
            has_sample: AtomicBool::new(false),
            route: AtomicU64::new(0),
            next: AtomicU64::new(1),
            next_paint: AtomicU64::new(1),
            focus_epoch: AtomicU64::new(0),
        }
    }

    fn enable(&self, clock: fn() -> u64, report: Report) {
        let _ = self.clock.set(clock);
        let _ = self.report.set(report);
    }

    fn now_us(&self) -> u64 {
        self.clock.get().map_or(0, |clock| clock())
    }

    fn begin(&self, route: u64, remote: bool) -> u64 {
        if self.clock.get().is_none() {
            return 0;
        }
        let Ok(mut slot) = self.sample.try_lock() else { return 0 };
        let focus_epoch = self.focus_epoch.load(Relaxed);
        let sent = self.now_us();
        let at = match INPUT_AT.get() {
            0 => sent,
            at => at,
        };
        let mut previous = slot.as_mut().filter(|s| s.route == route && s.focus_epoch == focus_epoch && self.awaiting(s.id));
        if let Some(previous) = previous.as_mut().filter(|s| s.paint.is_some()) {
            if let Some(run) = previous.run.as_mut() {
                run.keys = run.keys.saturating_add(1);
                run.last = at;
            }
            return 0;
        }
        let run = previous
            .and_then(|s| s.run)
            .filter(|run| at.saturating_sub(run.last) <= RUN_GAP_US && at.saturating_sub(run.first.at) < SAMPLE_US);
        let abandoned = if run.is_none() {
            slot.as_ref().and_then(|sample| {
                let ended_by = if sample.route != route {
                    "other-pane"
                } else if sample.focus_epoch != focus_epoch {
                    "window-left"
                } else {
                    "new-typing"
                };
                abandon(sample, sent, ended_by)
            })
        } else {
            None
        };
        let sequence = (self.next.fetch_add(1, Relaxed) << 1) & u64::from(u32::MAX);
        let id = (u64::from(std::process::id()) << 32) | sequence | if run.is_none() { FIRST_KEY } else { 0 };
        let key = Key { id, at, sent };
        let run = run.map_or(Run { first: key, last: at, keys: 1, announced: false }, |mut run| {
            run.keys = run.keys.saturating_add(1);
            run.last = at;
            run
        });
        *slot = Some(Sample { id, route, remote, key, run: Some(run), paint: None, newest_reported: false, focus_epoch });
        self.route.store(route, Relaxed);
        self.current.store(id, Relaxed);
        self.has_sample.store(true, Relaxed);
        drop(slot);
        self.report(abandoned);
        id
    }

    fn sending(&self, id: u64, send: impl FnOnce() -> bool) -> bool {
        WIRE_ID.set(id);
        let sent = send();
        WIRE_ID.set(0);
        if !sent && id != 0 && self.current.compare_exchange(id, 0, Relaxed, Relaxed).is_ok() {
            self.retire("send-failed");
        }
        sent
    }

    fn awaiting(&self, id: u64) -> bool {
        id != 0 && self.current.load(Relaxed) == id
    }

    fn tracking(&self) -> bool {
        self.current.load(Relaxed) != 0
    }

    // Both arrived and parsed can take SAMPLE directly. Its holders do a few
    // in-memory updates and acquire no other lock while the guard is held.
    fn arrived(&self, route: u64, output: Arrival) -> u64 {
        if !self.tracking() {
            return 0;
        }
        let mut slot = self.sample.lock().unwrap_or_else(|e| e.into_inner());
        let Some(sample) = slot.as_mut().filter(|s| s.route == route && self.awaiting(s.id)) else { return 0 };
        let tags = [output.timing.first, output.timing.newest].into_iter().flatten().filter(|key| !key.raced_write);
        let first = sample.run.and_then(|run| tags.clone().find(|key| key.id == run.first.id));
        let closes_run = first.is_some() || sample.run.is_some_and(|run| tags.clone().any(|key| run.includes_later(key.id, sample.id)));
        let newest = !sample.newest_reported && output.timing.newest.is_some_and(|key| key.id == sample.id);
        if !closes_run && !newest {
            return 0;
        }
        if let Some(pending) = &sample.paint {
            let improves = (first.is_some() && pending.first.is_none()) || (closes_run && !pending.closes_run);
            if !improves {
                return 0;
            }
        }
        let trace = self.next_paint.fetch_add(1, Relaxed);
        sample.paint = Some(PendingPaint { trace, output, first, closes_run, parsed: false });
        trace
    }

    fn parsed(&self, route: u64, trace: u64) {
        if trace == 0 {
            return;
        }
        let mut slot = self.sample.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pending) = slot
            .as_mut()
            .filter(|s| s.route == route && self.awaiting(s.id))
            .and_then(|s| s.paint.as_mut())
            .filter(|pending| pending.trace == trace)
        {
            pending.parsed = true;
        }
    }

    fn snapshot(&self, route: u64) -> u64 {
        if self.tracking()
            && let Ok(slot) = self.sample.try_lock()
            && let Some(sample) =
                slot.as_ref().filter(|s| s.route == route && self.awaiting(s.id) && s.focus_epoch == self.focus_epoch.load(Relaxed))
            && let Some(pending) = sample.paint.as_ref().filter(|pending| pending.parsed)
        {
            return pending.trace;
        }
        0
    }

    fn frame(&self, route: u64, seen: bool) -> u64 {
        if seen {
            return self.snapshot(route);
        }
        self.detach(route, "left-pane");
        0
    }

    fn paint(&self, trace: u64) {
        if trace == 0 || !self.tracking() {
            return;
        }
        let Ok(mut slot) = self.sample.try_lock() else { return };
        let Some(sample) = slot.as_mut().filter(|s| self.awaiting(s.id) && s.focus_epoch == self.focus_epoch.load(Relaxed)) else { return };
        let Some(pending) = sample.paint.take_if(|pending| pending.trace == trace && pending.parsed) else { return };
        let lines = completed(sample, pending, self.now_us());
        if sample.run.is_none() {
            self.current.store(0, Relaxed);
            *slot = None;
            self.has_sample.store(false, Relaxed);
        }
        drop(slot);
        for line in lines {
            self.report(line);
        }
    }

    fn report(&self, line: Option<Latency>) {
        if let (Some(report), Some(line)) = (self.report.get(), line) {
            report(line);
        }
    }

    fn detach(&self, route: u64, why: &'static str) {
        let id = self.current.load(Relaxed);
        if id != 0 && self.route.load(Relaxed) == route && self.current.compare_exchange(id, 0, Relaxed, Relaxed).is_ok() {
            self.retire(why);
        }
    }

    fn unfocused(&self) {
        self.focus_epoch.fetch_add(1, Relaxed);
        if self.current.swap(0, Relaxed) != 0 {
            self.retire("window-left");
        }
    }

    fn finish_window(&self) {
        let mut slot = self.sample.lock().unwrap_or_else(|e| e.into_inner());
        let line = slot.take().as_ref().and_then(|sample| abandon(sample, self.now_us(), "window-closed"));
        self.current.store(0, Relaxed);
        self.has_sample.store(false, Relaxed);
        drop(slot);
        self.report(line);
    }

    fn expire(&self) {
        // A sample let go of while its lock was held is retired here, and
        // what let go of it is no longer known.
        self.retire("unconfirmed");
    }

    /// `why`: what let go of the sample, where something has.
    fn retire(&self, why: &'static str) {
        if !self.has_sample.load(Relaxed) {
            return;
        }
        let now = self.now_us();
        let Ok(mut slot) = self.sample.try_lock() else { return };
        let Some(sample) = slot.as_mut() else { return };
        let awaited = self.awaiting(sample.id);
        let line = if !awaited || now.saturating_sub(sample.key.at) >= SAMPLE_US {
            let line = abandon(sample, now, if awaited { "expired" } else { why });
            self.current.store(0, Relaxed);
            *slot = None;
            self.has_sample.store(false, Relaxed);
            line
        } else if sample.run.is_some_and(|run| now.saturating_sub(run.first.at) >= SAMPLE_US) {
            let line = abandon(sample, now, "expired");
            sample.run = None;
            line
        } else {
            onset(sample, now)
        };
        drop(slot);
        self.report(line);
    }
}

fn path(remote: bool) -> &'static str {
    if remote { "environment-round-trip-link" } else { "this-pc" }
}

fn completed(sample: &mut Sample, pending: PendingPaint, paint: u64) -> [Option<Latency>; 2] {
    let output = pending.output;
    let total = paint.saturating_sub(sample.key.at);
    let newest = output.timing.newest.filter(|core| core.id == sample.id && !sample.newest_reported).and_then(|core| {
        sample.newest_reported = true;
        (SLOW_US..=SAMPLE_US).contains(&total).then(|| Latency {
            kind: "key-to-paint",
            detail: path(sample.remote),
            total_us: total,
            keys: None,
            stage: None,
            stages: Some(stages(sample.remote, sample.key, core, output.at, paint)),
            reader_busy_us: core.reader_busy_us,
            abandoned: None,
        })
    });
    let run = sample.run.take_if(|_| pending.closes_run).and_then(|run| {
        let stages = pending.first.map(|core| stages(sample.remote, run.first, core, output.at, paint));
        (run.announced || (stages.is_some() && run.stalled(paint))).then(|| Latency {
            kind: "typing-stalled-ended",
            detail: path(sample.remote),
            total_us: paint.saturating_sub(run.first.at),
            keys: Some(run.keys),
            stage: Some(
                stages.map_or("unconfirmed", |stages| slowest(sample.remote, stages, pending.first.and_then(|core| core.reader_busy_us))),
            ),
            stages,
            reader_busy_us: pending.first.and_then(|core| core.reader_busy_us),
            abandoned: None,
        })
    });
    [newest, run]
}

/// Whose the time between the PTY's write and the next read was: the core's
/// reader's where it was away for more than half of it, so that Luna's own part
/// is not put down to the CLI.
pub fn pty_stage(wait_us: u64, reader_busy_us: Option<u64>) -> &'static str {
    if reader_busy_us.is_some_and(|busy| busy > wait_us / 2) { "reader-away" } else { "waiting-for-cli-output" }
}

fn slowest(remote: bool, stages: Stages, reader_busy_us: Option<u64>) -> &'static str {
    let links = if remote { ["environment-link", "output-batch"] } else { ["window-to-core", "output-to-window"] };
    ["window-queue", links[0], "core-to-pty", pty_stage(stages[3].unwrap_or(0), reader_busy_us), links[1], "window-to-paint"]
        .into_iter()
        .zip(stages)
        .filter_map(|(name, time)| time.map(|time| (name, time)))
        .max_by_key(|(_, time)| *time)
        .map_or("unconfirmed", |(name, _)| name)
}

fn stages(remote: bool, key: Key, core: CoreOutput, arrival: u64, paint: u64) -> Stages {
    let queue = Some(key.sent.saturating_sub(key.at));
    let paint = Some(paint.saturating_sub(arrival));
    if remote {
        let link = arrival
            .saturating_sub(key.sent)
            .saturating_sub(core.receive_to_write_us)
            .saturating_sub(core.write_to_read_us)
            .saturating_sub(core.read_to_emit_us);
        [queue, Some(link), Some(core.receive_to_write_us), Some(core.write_to_read_us), Some(core.read_to_emit_us), paint]
    } else {
        [
            queue,
            core.received_us.checked_sub(key.sent),
            Some(core.receive_to_write_us),
            Some(core.write_to_read_us),
            arrival.checked_sub(core.read_us),
            paint,
        ]
    }
}

fn waited_for(sample: &Sample) -> &'static str {
    if sample.paint.as_ref().is_some_and(|pending| pending.closes_run) { "awaiting-paint" } else { "awaiting-output" }
}

fn onset(sample: &mut Sample, now: u64) -> Option<Latency> {
    let run = sample.run.as_mut()?;
    if run.announced || !run.stalled(now) {
        return None;
    }
    run.announced = true;
    let run = *run;
    Some(Latency {
        kind: "typing-stalled-started",
        detail: path(sample.remote),
        total_us: now.saturating_sub(run.first.at),
        keys: Some(run.keys),
        stage: Some(waited_for(sample)),
        stages: None,
        reader_busy_us: None,
        abandoned: None,
    })
}

fn abandon(sample: &Sample, now: u64, ended_by: &'static str) -> Option<Latency> {
    let run = sample.run.filter(|run| run.announced)?;
    Some(Latency {
        kind: "typing-stalled-ended",
        detail: path(sample.remote),
        total_us: now.saturating_sub(run.first.at),
        keys: Some(run.keys),
        stage: Some("abandoned"),
        stages: None,
        reader_busy_us: None,
        abandoned: Some(Abandoned {
            ended_by,
            waited_for: waited_for(sample),
            last_key_us: now.saturating_sub(run.last),
            window_queue_us: run.first.sent.saturating_sub(run.first.at),
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_messages_age_holds_across_the_clocks_wrap() {
        for (at, now, ms) in [(1_000, 1_580, 580), (u32::MAX - 99, 400, 500), (1_000, 91_000, 90_000), (1_016, 1_000, 0), (15, u32::MAX, 0)]
        {
            assert_eq!(ticks_between(at, now), Duration::from_millis(ms), "{at} {now}");
        }
    }

    fn echo(id: u64, received: u64, to_write: u64, to_read: u64, at: u64) -> Arrival {
        let newest = CoreOutput {
            id,
            received_us: received,
            read_us: received + to_write + to_read,
            receive_to_write_us: to_write,
            write_to_read_us: to_read,
            read_to_emit_us: 20_000,
            raced_write: false,
            reader_busy_us: None,
        };
        Arrival { timing: Timing { newest: Some(newest), first: None }, at }
    }

    #[test]
    fn same_host_stages_add_up_to_key_to_paint() {
        let output = echo(1, 20_000, 100_000, 400_000, 560_000);
        assert_eq!(
            stages(false, Key { id: 1, at: 10_000, sent: 18_000 }, output.timing.newest.unwrap(), output.at, 600_000),
            [Some(8_000), Some(2_000), Some(100_000), Some(400_000), Some(40_000), Some(40_000)]
        );
    }

    #[test]
    fn guest_stages_use_durations_even_with_a_different_clock_origin() {
        let output = echo(1, 100_000_000, 100_000, 400_000, 560_000);
        assert_eq!(
            stages(true, Key { id: 1, at: 10_000, sent: 18_000 }, output.timing.newest.unwrap(), output.at, 600_000),
            [Some(8_000), Some(22_000), Some(100_000), Some(400_000), Some(20_000), Some(40_000)]
        );
    }

    /// The longest stage is named, and only the one at the PTY is ever the
    /// reader's: from more than half of it on.
    #[test]
    fn a_wait_the_reader_was_away_for_is_not_the_clis() {
        let stages = |pty| [Some(1), Some(1), Some(1), Some(pty), Some(500), Some(1)];
        for (busy, stage) in [
            (None, "waiting-for-cli-output"),
            (Some(0), "waiting-for-cli-output"),
            (Some(500), "waiting-for-cli-output"),
            (Some(501), "reader-away"),
            (Some(1_000), "reader-away"),
        ] {
            assert_eq!(slowest(false, stages(1_000), busy), stage, "{busy:?}");
        }
        assert_eq!(slowest(true, stages(400), Some(400)), "output-batch");
    }

    #[test]
    fn an_abandoned_run_says_what_ended_it_and_what_it_waited_for() {
        static TIME: AtomicU64 = AtomicU64::new(1_000_000);
        static REPORTS: Mutex<Vec<Latency>> = Mutex::new(Vec::new());
        type End = fn(&Tracker, u64);
        let cases: [(&str, u64, End); 8] = [
            ("new-typing", 6_000_000, |keys, _| _ = keys.begin(7, false)),
            ("other-pane", 1_000_000, |keys, _| _ = keys.begin(8, false)),
            ("left-pane", 1_000_000, |keys, _| keys.detach(7, "left-pane")),
            ("pane-restarted", 1_000_000, |keys, _| keys.detach(7, "pane-restarted")),
            ("window-left", 1_000_000, |keys, _| keys.unfocused()),
            ("send-failed", 1_000_000, |keys, last| _ = keys.sending(last, || false)),
            ("expired", SAMPLE_US, |keys, _| keys.expire()),
            ("window-closed", 1_000_000, |keys, _| keys.finish_window()),
        ];
        for painting in [false, true] {
            // A key more, with an answer about to be painted, is part of the run.
            for (ended_by, after, end) in cases.into_iter().filter(|case| !painting || case.0 != "new-typing") {
                let keys = Tracker::new();
                keys.enable(|| TIME.load(Relaxed), |line| REPORTS.lock().unwrap().push(line));
                let start = TIME.load(Relaxed);
                // The first key was handled 20 ms after it was pressed.
                INPUT_AT.set(start - 20_000);
                let first = keys.begin(7, false);
                INPUT_AT.set(0);
                let mut last = first;
                for i in 1..3 {
                    TIME.store(start + i * 150_000, Relaxed);
                    last = keys.begin(7, false);
                }
                if painting {
                    assert_ne!(keys.arrived(7, echo(first, start + 100, 1_000, 200, start + 310_000)), 0);
                }
                TIME.store(start + 600_000, Relaxed);
                keys.expire();
                TIME.store(start + 300_000 + after, Relaxed);
                end(&keys, last);
                let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
                assert_eq!(lines.len(), 2, "{ended_by}");
                assert_eq!((lines[1].stage, lines[1].keys), (Some("abandoned"), Some(3)), "{ended_by}");
                let waited_for = if painting { "awaiting-paint" } else { "awaiting-output" };
                assert_eq!(lines[1].abandoned, Some(Abandoned { ended_by, waited_for, last_key_us: after, window_queue_us: 20_000 }));
                assert_eq!(lines[0].abandoned, None);
                TIME.fetch_add(10_000_000, Relaxed);
            }
        }
    }

    /// A frame of a pane nobody types in lets its key go, so the paint once the
    /// dialog over it has closed is not taken for the key's; the same wait in
    /// a pane that is seen is a slow key.
    #[test]
    fn a_key_is_timed_only_in_a_pane_that_is_seen() {
        static TIME: AtomicU64 = AtomicU64::new(1_000_000);
        static REPORTS: Mutex<Vec<Latency>> = Mutex::new(Vec::new());
        for (seen, other, records) in [(true, false, 1), (false, false, 0), (true, true, 1)] {
            let keys = Tracker::new();
            keys.enable(|| TIME.load(Relaxed), |line| REPORTS.lock().unwrap().push(line));
            let start = TIME.load(Relaxed);
            let key = keys.begin(7, false);
            let at = start + 100_000;
            TIME.store(at, Relaxed);
            let trace = keys.arrived(7, echo(key, start + 1_000, 1_000, 40_000, at));
            keys.parsed(7, trace);
            assert_eq!(keys.frame(7, seen), if seen { trace } else { 0 });
            if other {
                // Another pane's frames are not this key's.
                assert_eq!(keys.frame(8, false), 0);
            }
            TIME.store(start + 9_000_000, Relaxed);
            keys.paint(keys.frame(7, true));
            let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
            assert_eq!(lines.iter().filter(|line| line.kind == "key-to-paint").count(), records, "seen {seen}, other {other}");
            assert!(records == 0 || lines[0].total_us == 9_000_000);
            TIME.fetch_add(10_000_000, Relaxed);
        }
    }

    #[test]
    fn a_completed_run_carries_the_readers_part_of_its_own_first_key() {
        static TIME: AtomicU64 = AtomicU64::new(1_000_000);
        static REPORTS: Mutex<Vec<Latency>> = Mutex::new(Vec::new());
        let keys = &Tracker::new();
        keys.enable(|| TIME.load(Relaxed), |line| REPORTS.lock().unwrap().push(line));
        let first = keys.begin(7, false);
        let mut last = first;
        for i in 1..3 {
            TIME.store(1_000_000 + i * 150_000, Relaxed);
            last = keys.begin(7, false);
        }
        let at = 4_000_000;
        let mut output = echo(last, 1_301_000, 1_000, at - 1_302_000, at);
        output.timing.first = echo(first, 1_001_000, 1_000, at - 1_002_000, at).timing.newest;
        output.timing.newest.as_mut().unwrap().reader_busy_us = Some(1);
        output.timing.first.as_mut().unwrap().reader_busy_us = Some(2_000_000);
        TIME.store(at, Relaxed);
        let trace = keys.arrived(7, output);
        keys.parsed(7, trace);
        keys.paint(trace);
        let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
        let busy: Vec<_> = lines.iter().map(|line| (line.kind, line.reader_busy_us)).collect();
        assert_eq!(busy, [("key-to-paint", Some(1)), ("typing-stalled-ended", Some(2_000_000))]);
        assert_eq!(lines[1].stage, Some("reader-away"), "2 s of the 2.998 s the PTY took");
        let core = output.timing.newest.unwrap();
        assert!(
            CoreOutput { reader_busy_us: Some(core.write_to_read_us + 1), ..core }.bounded().is_none(),
            "no more than the wait it is part of"
        );
    }

    #[test]
    fn typing_stalls_keep_the_oldest_key_and_report_the_stage_that_took_the_time() {
        static TIME: AtomicU64 = AtomicU64::new(1_000_000);
        static REPORTS: Mutex<Vec<Latency>> = Mutex::new(Vec::new());
        let keys = &Tracker::new();
        keys.enable(|| TIME.load(Relaxed), |line| REPORTS.lock().unwrap().push(line));
        let route = u64::MAX - 1;
        for (case, expected, delays) in [
            (0, "window-to-core", [5_998_000, 1_000, 1_000]),
            (1, "core-to-pty", [1_000, 5_998_000, 1_000]),
            (2, "waiting-for-cli-output", [1_000, 1_000, 5_998_000]),
        ] {
            let start = 1_000_000 + case * 10_000_000;
            TIME.store(start, Relaxed);
            let first = keys.begin(route, false);
            assert_ne!(first & FIRST_KEY, 0);
            let mut last = first;
            for i in 1..40 {
                TIME.store(start + i * 150_000, Relaxed);
                last = keys.begin(route, false);
                assert_eq!(last & FIRST_KEY, 0);
                keys.expire();
            }
            let at = start + 6_000_000;
            let latest_received = if case == 0 { at - 1_000 } else { at - 149_000 };
            let latest_written = if case == 2 { latest_received + 1_000 } else { at - 500 };
            let mut arrived_output = echo(last, latest_received, latest_written - latest_received, at - latest_written, at);
            arrived_output.timing.first = echo(first, start + delays[0], delays[1], delays[2], at).timing.newest;
            TIME.store(at, Relaxed);
            let trace = keys.arrived(route, arrived_output);
            assert_ne!(trace, 0);
            keys.parsed(route, trace);
            assert_eq!(keys.snapshot(route), trace);
            keys.paint(trace);
            let records = std::mem::take(&mut *REPORTS.lock().unwrap());
            assert_eq!(records.len(), 2);
            assert_eq!(records[0].kind, "typing-stalled-started");
            assert_eq!(records[0].keys, Some(5));
            assert_eq!(records[1].kind, "typing-stalled-ended");
            assert_eq!(records[1].keys, Some(40));
            assert_eq!(records[1].total_us, 6_000_000);
            assert_eq!(records[1].stage, Some(expected));
        }
        TIME.store(40_000_000, Relaxed);
        let silent = keys.begin(route, false);
        TIME.store(50_000_000, Relaxed);
        keys.expire();
        let latest = keys.begin(route, false);
        assert_ne!(latest & FIRST_KEY, 0);
        assert!(!keys.awaiting(silent));
        let output = echo(latest, 50_001_000, 1_000, 1_000, 50_010_000);
        TIME.store(output.at, Relaxed);
        let trace = keys.arrived(route, output);
        assert_ne!(trace, 0);
        keys.parsed(route, trace);
        keys.paint(trace);
        let mut unanswered = None;
        for i in 0..40 {
            let key_at = 55_000_000 + i * 150_000;
            TIME.store(key_at, Relaxed);
            let id = keys.begin(route, false);
            let output = if i % 2 == 0 {
                let mut output = echo(id, key_at + 1_000, 1_000, 1_000, key_at + 5_000);
                // The core can still tag a later output with the earlier
                // write when intervening redraw output carried no timing.
                if let Some(first) = unanswered.take() {
                    output.timing.first = echo(first, key_at - 149_000, 1_000, 151_000, key_at + 5_000).timing.newest;
                }
                output
            } else {
                unanswered = Some(id);
                Arrival { timing: Timing::default(), at: key_at + 5_000 }
            };
            TIME.store(output.at, Relaxed);
            let trace = keys.arrived(route, output);
            keys.parsed(route, trace);
            keys.paint(trace);
            keys.expire();
        }
        assert!(REPORTS.lock().unwrap().is_empty());
        // A redraw without timing and a read that raced the first write cannot
        // end the burst. The genuine tagged output waits for parsing and paint.
        let start = 70_000_000;
        TIME.store(start, Relaxed);
        let first = keys.begin(route, false);
        for i in 1..3 {
            TIME.store(start + i * 150_000, Relaxed);
            keys.begin(route, false);
        }
        assert_eq!(keys.arrived(route, Arrival { timing: Timing::default(), at: start + 350_000 }), 0);
        let mut racing = echo(first, start + 100, 1_000, 0, start + 355_000);
        racing.timing.newest.as_mut().unwrap().raced_write = true;
        assert_eq!(keys.arrived(route, racing), 0);
        let pending = echo(first, start + 100, 1_000, 200, start + 370_000);
        let trace = keys.arrived(route, pending);
        assert_ne!(trace, 0);
        TIME.store(start + 600_000, Relaxed);
        assert_eq!(keys.begin(route, false), 0);
        keys.expire();
        assert_eq!(keys.snapshot(route), 0);
        assert_eq!(REPORTS.lock().unwrap()[0].stage, Some("awaiting-paint"));
        std::thread::scope(|scope| {
            let guard = keys.sample.lock().unwrap();
            let (waiting, ready) = std::sync::mpsc::channel();
            scope.spawn(move || {
                waiting.send(()).unwrap();
                keys.parsed(route, trace);
            });
            ready.recv().unwrap();
            drop(guard);
        });
        assert_eq!(keys.snapshot(route), trace);
        TIME.store(start + 1_500_000, Relaxed);
        keys.paint(trace);
        let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].keys, Some(4));
        assert_eq!(lines[1].stage, Some("window-to-paint"));

        // Three seconds between presses preserves the first. A gap over five
        // seconds closes an announced run as abandoned before replacing it.
        let start = 80_000_000;
        TIME.store(start, Relaxed);
        let first = keys.begin(route, false);
        for i in 1..3 {
            TIME.store(start + i * 150_000, Relaxed);
            keys.begin(route, false);
        }
        TIME.store(start + 600_000, Relaxed);
        keys.expire();
        TIME.store(start + 3_300_000, Relaxed);
        assert_eq!(keys.begin(route, false) & FIRST_KEY, 0);
        let trace = keys.arrived(route, echo(first, start + 1_000, 1_000, 3_498_000, start + 3_505_000));
        assert_ne!(trace, 0);
        keys.parsed(route, trace);
        TIME.store(start + 3_510_000, Relaxed);
        keys.paint(trace);
        let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
        assert_eq!(lines[1].total_us, 3_510_000);
        assert_eq!(lines[1].keys, Some(4));
        let start = 90_000_000;
        for i in 0..3 {
            TIME.store(start + i * 150_000, Relaxed);
            keys.begin(route, false);
        }
        TIME.store(start + 650_000, Relaxed);
        keys.expire();
        TIME.store(start + 5_301_000, Relaxed);
        assert_ne!(keys.begin(route, false) & FIRST_KEY, 0);
        let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].kind, "typing-stalled-ended");
        assert_eq!(lines[1].stage, Some("abandoned"));
        assert_eq!(lines[1].keys, Some(3));
        keys.unfocused();
        let hidden = keys.begin(route, false);
        keys.detach(route, "left-pane");
        assert!(!keys.awaiting(hidden));
        let other = keys.begin(route + 1, false);
        keys.detach(route, "left-pane");
        assert!(keys.awaiting(other));
        keys.unfocused();
        assert!(!keys.awaiting(other));
        let timed_out = keys.begin(route, false);
        TIME.fetch_add(SAMPLE_US, Relaxed);
        keys.expire();
        assert!(!keys.awaiting(timed_out));
        let refused = keys.begin(route, false);
        assert!(!keys.sending(refused, || false));
        assert!(!keys.awaiting(refused));

        // The core missed the first tag. An echo of the middle key only
        // closes the run once painted, and only an onset needs an end line.
        for announced in [false, true] {
            let start = 170_000_000 + u64::from(announced) * 1_000_000;
            TIME.store(start, Relaxed);
            assert_ne!(keys.begin(route, false) & FIRST_KEY, 0);
            TIME.store(start + 150_000, Relaxed);
            let middle = keys.begin(route, false);
            TIME.store(start + 300_000, Relaxed);
            let newest = keys.begin(route, false);
            let at = start + if announced { 600_000 } else { 350_000 };
            TIME.store(at, Relaxed);
            keys.expire();
            assert_eq!(keys.arrived(route, Arrival { timing: Timing::default(), at }), 0);
            let trace = keys.arrived(route, echo(middle, start + 151_000, 1_000, 1_000, at));
            assert_ne!(trace, 0);
            keys.parsed(route, trace);
            assert!(keys.awaiting(newest));
            keys.paint(trace);
            assert!(!keys.awaiting(newest));
            let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
            if announced {
                assert_eq!(lines.len(), 2);
                assert_eq!(lines[0].kind, "typing-stalled-started");
                assert_eq!(lines[1].kind, "typing-stalled-ended");
                assert_eq!(lines[1].stage, Some("unconfirmed"));
                assert_eq!(lines[1].stages, None);
            } else {
                assert!(lines.is_empty());
            }
        }
    }
}
