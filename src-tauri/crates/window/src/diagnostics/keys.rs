//! Samples the newest key and the start of a run of unanswered input.
//! PTY output is a byte stream, so the association is temporal.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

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
}

impl CoreOutput {
    pub fn bounded(self) -> Option<Self> {
        (self.id != 0 && self.receive_to_write_us.checked_add(self.write_to_read_us)?.checked_add(self.read_to_emit_us)? <= SAMPLE_US)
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
}

type Report = fn(Latency);
static REPORT: OnceLock<Report> = OnceLock::new();
static CLOCK: OnceLock<fn() -> u64> = OnceLock::new();
static SAMPLE: Mutex<Option<Sample>> = Mutex::new(None);
static CURRENT: AtomicU64 = AtomicU64::new(0);
static HAS_SAMPLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ROUTE: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);
static NEXT_PAINT: AtomicU64 = AtomicU64::new(1);
static FOCUS_EPOCH: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static WIRE_ID: Cell<u64> = const { Cell::new(0) };
    static INPUT_AT: Cell<u64> = const { Cell::new(0) };
}

pub struct InputTime(u64);

/// Scope the timestamp to a platform input message or a terminal key handler.
/// Nested handlers keep the earlier timestamp.
pub fn input_time(age_us: u64) -> InputTime {
    let previous = INPUT_AT.get();
    if previous == 0 && CLOCK.get().is_some() {
        INPUT_AT.set(now_us().saturating_sub(age_us));
    }
    InputTime(previous)
}

impl Drop for InputTime {
    fn drop(&mut self) {
        INPUT_AT.set(self.0);
    }
}

pub fn enable(clock: fn() -> u64, report: Report) {
    let _ = CLOCK.set(clock);
    let _ = REPORT.set(report);
}

pub fn now_us() -> u64 {
    CLOCK.get().map_or(0, |clock| clock())
}

pub(crate) fn begin(route: u64, remote: bool) -> u64 {
    if CLOCK.get().is_none() {
        return 0;
    }
    let Ok(mut slot) = SAMPLE.try_lock() else { return 0 };
    let focus_epoch = FOCUS_EPOCH.load(Relaxed);
    let sent = now_us();
    let at = match INPUT_AT.get() {
        0 => sent,
        at => at,
    };
    let mut previous = slot.as_mut().filter(|s| s.route == route && s.focus_epoch == focus_epoch && awaiting(s.id));
    if let Some(previous) = previous.as_mut().filter(|s| s.paint.is_some()) {
        if let Some(run) = previous.run.as_mut() {
            run.keys = run.keys.saturating_add(1);
            run.last = at;
        }
        return 0;
    }
    let run =
        previous.and_then(|s| s.run).filter(|run| at.saturating_sub(run.last) <= RUN_GAP_US && at.saturating_sub(run.first.at) < SAMPLE_US);
    let abandoned = if run.is_none() { slot.as_ref().and_then(|sample| abandon(sample, sent)) } else { None };
    let sequence = (NEXT.fetch_add(1, Relaxed) << 1) & u64::from(u32::MAX);
    let id = (u64::from(std::process::id()) << 32) | sequence | if run.is_none() { FIRST_KEY } else { 0 };
    let key = Key { id, at, sent };
    let run = run.map_or(Run { first: key, last: at, keys: 1, announced: false }, |mut run| {
        run.keys = run.keys.saturating_add(1);
        run.last = at;
        run
    });
    *slot = Some(Sample { id, route, remote, key, run: Some(run), paint: None, newest_reported: false, focus_epoch });
    ROUTE.store(route, Relaxed);
    CURRENT.store(id, Relaxed);
    HAS_SAMPLE.store(true, Relaxed);
    drop(slot);
    report(abandoned);
    id
}

pub(crate) fn sending(id: u64, send: impl FnOnce() -> bool) -> bool {
    WIRE_ID.set(id);
    let sent = send();
    WIRE_ID.set(0);
    if !sent && id != 0 && CURRENT.compare_exchange(id, 0, Relaxed, Relaxed).is_ok() {
        expire();
    }
    sent
}

pub fn wire_id(cmd: &str) -> u64 {
    if cmd == "write_session" { WIRE_ID.get() } else { 0 }
}

pub fn awaiting(id: u64) -> bool {
    id != 0 && CURRENT.load(Relaxed) == id
}

pub fn tracking() -> bool {
    CURRENT.load(Relaxed) != 0
}

// Both arrived and parsed can take SAMPLE directly. Its holders do a few
// in-memory updates and acquire no other lock while the guard is held.
/// The parser calls this only for live bytes it is about to queue.
pub(crate) fn arrived(route: u64, output: Arrival) -> u64 {
    if !tracking() {
        return 0;
    }
    let mut slot = SAMPLE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(sample) = slot.as_mut().filter(|s| s.route == route && awaiting(s.id)) else { return 0 };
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
    let trace = NEXT_PAINT.fetch_add(1, Relaxed);
    sample.paint = Some(PendingPaint { trace, output, first, closes_run, parsed: false });
    trace
}

pub(crate) fn parsed(route: u64, trace: u64) {
    if trace == 0 {
        return;
    }
    let mut slot = SAMPLE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pending) =
        slot.as_mut().filter(|s| s.route == route && awaiting(s.id)).and_then(|s| s.paint.as_mut()).filter(|pending| pending.trace == trace)
    {
        pending.parsed = true;
    }
}

pub(crate) fn snapshot(route: u64) -> u64 {
    if tracking()
        && let Ok(slot) = SAMPLE.try_lock()
        && let Some(sample) = slot.as_ref().filter(|s| s.route == route && awaiting(s.id) && s.focus_epoch == FOCUS_EPOCH.load(Relaxed))
        && let Some(pending) = sample.paint.as_ref().filter(|pending| pending.parsed)
    {
        return pending.trace;
    }
    0
}

pub(crate) fn paint(trace: u64) {
    if trace == 0 || !tracking() {
        return;
    }
    let Ok(mut slot) = SAMPLE.try_lock() else { return };
    let Some(sample) = slot.as_mut().filter(|s| awaiting(s.id) && s.focus_epoch == FOCUS_EPOCH.load(Relaxed)) else { return };
    let Some(pending) = sample.paint.take_if(|pending| pending.trace == trace && pending.parsed) else { return };
    let lines = completed(sample, pending, now_us());
    if sample.run.is_none() {
        CURRENT.store(0, Relaxed);
        *slot = None;
        HAS_SAMPLE.store(false, Relaxed);
    }
    drop(slot);
    for line in lines {
        report(line);
    }
}

fn report(line: Option<Latency>) {
    if let (Some(report), Some(line)) = (REPORT.get(), line) {
        report(line);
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
        })
    });
    let run = sample.run.take_if(|_| pending.closes_run).and_then(|run| {
        let stages = pending.first.map(|core| stages(sample.remote, run.first, core, output.at, paint));
        (run.announced || (stages.is_some() && run.stalled(paint))).then(|| Latency {
            kind: "typing-stalled-ended",
            detail: path(sample.remote),
            total_us: paint.saturating_sub(run.first.at),
            keys: Some(run.keys),
            stage: Some(stages.map_or("unconfirmed", |stages| slowest(sample.remote, stages))),
            stages,
        })
    });
    [newest, run]
}

fn slowest(remote: bool, stages: Stages) -> &'static str {
    let links = if remote { ["environment-link", "output-batch"] } else { ["window-to-core", "output-to-window"] };
    ["window-queue", links[0], "core-to-pty", "waiting-for-cli-output", links[1], "window-to-paint"]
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

fn onset(sample: &mut Sample, now: u64) -> Option<Latency> {
    let run = sample.run.as_mut()?;
    if run.announced || !run.stalled(now) {
        return None;
    }
    run.announced = true;
    let stage = if sample.paint.as_ref().is_some_and(|pending| pending.closes_run) { "awaiting-paint" } else { "awaiting-output" };
    Some(Latency {
        kind: "typing-stalled-started",
        detail: path(sample.remote),
        total_us: now.saturating_sub(run.first.at),
        keys: Some(run.keys),
        stage: Some(stage),
        stages: None,
    })
}

fn abandon(sample: &Sample, now: u64) -> Option<Latency> {
    let run = sample.run.filter(|run| run.announced)?;
    Some(Latency {
        kind: "typing-stalled-ended",
        detail: path(sample.remote),
        total_us: now.saturating_sub(run.first.at),
        keys: Some(run.keys),
        stage: Some("abandoned"),
        stages: None,
    })
}

pub(crate) fn detach(route: u64) {
    let id = CURRENT.load(Relaxed);
    if id != 0 && ROUTE.load(Relaxed) == route && CURRENT.compare_exchange(id, 0, Relaxed, Relaxed).is_ok() {
        expire();
    }
}

pub fn unfocused() {
    FOCUS_EPOCH.fetch_add(1, Relaxed);
    if CURRENT.swap(0, Relaxed) != 0 {
        expire();
    }
}

/// The event loop is leaving; no later paint or watchdog tick will retire it.
pub fn finish_window() {
    let mut slot = SAMPLE.lock().unwrap_or_else(|e| e.into_inner());
    let line = slot.take().as_ref().and_then(|sample| abandon(sample, now_us()));
    CURRENT.store(0, Relaxed);
    HAS_SAMPLE.store(false, Relaxed);
    drop(slot);
    report(line);
}

pub fn expire() {
    if !HAS_SAMPLE.load(Relaxed) {
        return;
    }
    let now = now_us();
    let Ok(mut slot) = SAMPLE.try_lock() else { return };
    let Some(sample) = slot.as_mut() else { return };
    let line = if !awaiting(sample.id) || now.saturating_sub(sample.key.at) >= SAMPLE_US {
        let line = abandon(sample, now);
        CURRENT.store(0, Relaxed);
        *slot = None;
        HAS_SAMPLE.store(false, Relaxed);
        line
    } else if sample.run.is_some_and(|run| now.saturating_sub(run.first.at) >= SAMPLE_US) {
        let line = abandon(sample, now);
        sample.run = None;
        line
    } else {
        onset(sample, now)
    };
    drop(slot);
    report(line);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn echo(id: u64, received: u64, to_write: u64, to_read: u64, at: u64) -> Arrival {
        let newest = CoreOutput {
            id,
            received_us: received,
            read_us: received + to_write + to_read,
            receive_to_write_us: to_write,
            write_to_read_us: to_read,
            read_to_emit_us: 20_000,
            raced_write: false,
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

    #[test]
    fn typing_stalls_keep_the_oldest_key_and_report_the_stage_that_took_the_time() {
        static TIME: AtomicU64 = AtomicU64::new(1_000_000);
        static REPORTS: Mutex<Vec<Latency>> = Mutex::new(Vec::new());
        let _test = super::super::TEST_LOCK.lock().unwrap();
        enable(|| TIME.load(Relaxed), |line| REPORTS.lock().unwrap().push(line));
        let route = u64::MAX - 1;
        for (case, expected, delays) in [
            (0, "window-to-core", [5_998_000, 1_000, 1_000]),
            (1, "core-to-pty", [1_000, 5_998_000, 1_000]),
            (2, "waiting-for-cli-output", [1_000, 1_000, 5_998_000]),
        ] {
            let start = 1_000_000 + case * 10_000_000;
            TIME.store(start, Relaxed);
            let first = begin(route, false);
            assert_ne!(first & FIRST_KEY, 0);
            let mut last = first;
            for i in 1..40 {
                TIME.store(start + i * 150_000, Relaxed);
                last = begin(route, false);
                assert_eq!(last & FIRST_KEY, 0);
                expire();
            }
            let at = start + 6_000_000;
            let latest_received = if case == 0 { at - 1_000 } else { at - 149_000 };
            let latest_written = if case == 2 { latest_received + 1_000 } else { at - 500 };
            let mut arrived_output = echo(last, latest_received, latest_written - latest_received, at - latest_written, at);
            arrived_output.timing.first = echo(first, start + delays[0], delays[1], delays[2], at).timing.newest;
            TIME.store(at, Relaxed);
            let trace = arrived(route, arrived_output);
            assert_ne!(trace, 0);
            parsed(route, trace);
            assert_eq!(snapshot(route), trace);
            paint(trace);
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
        let silent = begin(route, false);
        TIME.store(50_000_000, Relaxed);
        expire();
        let latest = begin(route, false);
        assert_ne!(latest & FIRST_KEY, 0);
        assert!(!awaiting(silent));
        let output = echo(latest, 50_001_000, 1_000, 1_000, 50_010_000);
        TIME.store(output.at, Relaxed);
        let trace = arrived(route, output);
        assert_ne!(trace, 0);
        parsed(route, trace);
        paint(trace);
        let mut unanswered = None;
        for i in 0..40 {
            let key_at = 55_000_000 + i * 150_000;
            TIME.store(key_at, Relaxed);
            let id = begin(route, false);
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
            let trace = arrived(route, output);
            parsed(route, trace);
            paint(trace);
            expire();
        }
        assert!(REPORTS.lock().unwrap().is_empty());
        // A redraw without timing and a read that raced the first write cannot
        // end the burst. The genuine tagged output waits for parsing and paint.
        let start = 70_000_000;
        TIME.store(start, Relaxed);
        let first = begin(route, false);
        for i in 1..3 {
            TIME.store(start + i * 150_000, Relaxed);
            begin(route, false);
        }
        assert_eq!(arrived(route, Arrival { timing: Timing::default(), at: start + 350_000 }), 0);
        let mut racing = echo(first, start + 100, 1_000, 0, start + 355_000);
        racing.timing.newest.as_mut().unwrap().raced_write = true;
        assert_eq!(arrived(route, racing), 0);
        let pending = echo(first, start + 100, 1_000, 200, start + 370_000);
        let trace = arrived(route, pending);
        assert_ne!(trace, 0);
        TIME.store(start + 600_000, Relaxed);
        assert_eq!(begin(route, false), 0);
        expire();
        assert_eq!(snapshot(route), 0);
        assert_eq!(REPORTS.lock().unwrap()[0].stage, Some("awaiting-paint"));
        std::thread::scope(|scope| {
            let guard = SAMPLE.lock().unwrap();
            let (waiting, ready) = std::sync::mpsc::channel();
            scope.spawn(move || {
                waiting.send(()).unwrap();
                parsed(route, trace);
            });
            ready.recv().unwrap();
            drop(guard);
        });
        assert_eq!(snapshot(route), trace);
        TIME.store(start + 1_500_000, Relaxed);
        paint(trace);
        let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].keys, Some(4));
        assert_eq!(lines[1].stage, Some("window-to-paint"));

        // Three seconds between presses preserves the first. A gap over five
        // seconds closes an announced run as abandoned before replacing it.
        let start = 80_000_000;
        TIME.store(start, Relaxed);
        let first = begin(route, false);
        for i in 1..3 {
            TIME.store(start + i * 150_000, Relaxed);
            begin(route, false);
        }
        TIME.store(start + 600_000, Relaxed);
        expire();
        TIME.store(start + 3_300_000, Relaxed);
        assert_eq!(begin(route, false) & FIRST_KEY, 0);
        let trace = arrived(route, echo(first, start + 1_000, 1_000, 3_498_000, start + 3_505_000));
        assert_ne!(trace, 0);
        parsed(route, trace);
        TIME.store(start + 3_510_000, Relaxed);
        paint(trace);
        let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
        assert_eq!(lines[1].total_us, 3_510_000);
        assert_eq!(lines[1].keys, Some(4));
        let start = 90_000_000;
        for i in 0..3 {
            TIME.store(start + i * 150_000, Relaxed);
            begin(route, false);
        }
        TIME.store(start + 650_000, Relaxed);
        expire();
        TIME.store(start + 5_301_000, Relaxed);
        assert_ne!(begin(route, false) & FIRST_KEY, 0);
        let lines = std::mem::take(&mut *REPORTS.lock().unwrap());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].kind, "typing-stalled-ended");
        assert_eq!(lines[1].stage, Some("abandoned"));
        assert_eq!(lines[1].keys, Some(3));
        unfocused();
        let hidden = begin(route, false);
        detach(route);
        assert!(!awaiting(hidden));
        let other = begin(route + 1, false);
        detach(route);
        assert!(awaiting(other));
        unfocused();
        assert!(!awaiting(other));
        let timed_out = begin(route, false);
        TIME.fetch_add(SAMPLE_US, Relaxed);
        expire();
        assert!(!awaiting(timed_out));
        let refused = begin(route, false);
        assert!(!sending(refused, || false));
        assert!(!awaiting(refused));

        // The core missed the first tag. An echo of the middle key only
        // closes the run once painted, and only an onset needs an end line.
        for announced in [false, true] {
            let start = 170_000_000 + u64::from(announced) * 1_000_000;
            TIME.store(start, Relaxed);
            assert_ne!(begin(route, false) & FIRST_KEY, 0);
            TIME.store(start + 150_000, Relaxed);
            let middle = begin(route, false);
            TIME.store(start + 300_000, Relaxed);
            let newest = begin(route, false);
            let at = start + if announced { 600_000 } else { 350_000 };
            TIME.store(at, Relaxed);
            expire();
            assert_eq!(arrived(route, Arrival { timing: Timing::default(), at }), 0);
            let trace = arrived(route, echo(middle, start + 151_000, 1_000, 1_000, at));
            assert_ne!(trace, 0);
            parsed(route, trace);
            assert!(awaiting(newest));
            paint(trace);
            assert!(!awaiting(newest));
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
