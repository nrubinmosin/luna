//! Samples the newest key and the start of a run of unanswered input.
//! PTY output is a byte stream, so the association is temporal.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

const SLOW_US: u64 = 500_000;
pub const SAMPLE_US: u64 = 60_000_000;
const RUN_GAP_US: u64 = 2_000_000;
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
struct Run {
    first: u64,
    at: u64,
    keys: u32,
    announced: bool,
}

impl Run {
    fn stalled(self, now: u64) -> bool {
        self.keys >= RUN_KEYS && (SLOW_US..=SAMPLE_US).contains(&now.saturating_sub(self.at))
    }
}

struct Sample {
    id: u64,
    route: u64,
    remote: bool,
    key: u64,
    run: Option<Run>,
    output: Option<Arrival>,
    parsed: bool,
    focus_epoch: u64,
}

pub type Stages = [Option<u64>; 5];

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
static ROUTE: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);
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
    let key = match INPUT_AT.get() {
        0 => now_us(),
        at => at,
    };
    let previous = slot.as_ref().filter(|s| s.route == route && s.focus_epoch == focus_epoch && awaiting(s.id));
    if previous.is_some_and(|s| s.output.is_some()) {
        return 0;
    }
    let run = previous
        .filter(|s| key.saturating_sub(s.key) < RUN_GAP_US)
        .and_then(|s| s.run)
        .filter(|run| key.saturating_sub(run.at) < SAMPLE_US);
    let sequence = (NEXT.fetch_add(1, Relaxed) << 1) & u64::from(u32::MAX);
    let id = (u64::from(std::process::id()) << 32) | sequence | if run.is_none() { FIRST_KEY } else { 0 };
    let run = run.map_or(Run { first: id, at: key, keys: 1, announced: false }, |mut run| {
        run.keys = run.keys.saturating_add(1);
        run
    });
    *slot = Some(Sample { id, route, remote, key, run: Some(run), output: None, parsed: false, focus_epoch });
    ROUTE.store(route, Relaxed);
    CURRENT.store(id, Relaxed);
    id
}

pub(crate) fn sending(id: u64, send: impl FnOnce() -> bool) -> bool {
    WIRE_ID.set(id);
    let sent = send();
    WIRE_ID.set(0);
    if !sent && id != 0 {
        let _ = CURRENT.compare_exchange(id, 0, Relaxed, Relaxed);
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

/// The parser calls this only for live bytes it is about to queue. Even an
/// untagged frame ends the silence. It cannot provide a first-key split.
pub(crate) fn arrived(route: u64, output: Arrival) -> u64 {
    if !tracking() {
        return 0;
    }
    let mut slot = SAMPLE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(sample) = slot.as_mut().filter(|s| s.route == route && awaiting(s.id) && s.output.is_none()) else { return 0 };
    // Bytes already emitted before this run began cannot answer it. Native
    // peers share the host clock; guest peers have only the arrival time.
    if !sample.remote
        && let Some(emitted) = output.timing.newest.or(output.timing.first).map(|key| key.read_us)
        && sample.run.is_some_and(|run| emitted < run.at)
    {
        return 0;
    }
    if !sample.run.is_some_and(|run| run.keys >= RUN_KEYS && output.at.saturating_sub(run.at) <= SAMPLE_US) {
        sample.run = None;
    }
    if sample.run.is_some() || output.timing.newest.is_some_and(|key| key.id == sample.id) {
        sample.output = Some(output);
        return sample.id;
    }
    0
}

pub(crate) fn parsed(route: u64, id: u64) {
    if awaiting(id)
        && let Ok(mut slot) = SAMPLE.try_lock()
        && let Some(sample) = slot.as_mut().filter(|s| s.route == route && s.id == id)
    {
        sample.parsed = true;
    }
}

pub(crate) fn snapshot(route: u64) -> u64 {
    if CURRENT.load(Relaxed) != 0
        && let Ok(slot) = SAMPLE.try_lock()
        && let Some(sample) = slot.as_ref().filter(|s| s.route == route && s.parsed && s.focus_epoch == FOCUS_EPOCH.load(Relaxed))
    {
        return sample.id;
    }
    0
}

pub(crate) fn paint(id: u64) {
    if !awaiting(id) {
        return;
    }
    let Ok(mut slot) = SAMPLE.try_lock() else { return };
    if !awaiting(id) {
        return;
    }
    let Some(sample) = slot.take_if(|s| s.id == id && s.parsed && s.output.is_some() && s.focus_epoch == FOCUS_EPOCH.load(Relaxed)) else {
        return;
    };
    CURRENT.store(0, Relaxed);
    drop(slot);
    if let Some(report) = REPORT.get() {
        for line in completed(&sample, now_us()).into_iter().flatten() {
            report(line);
        }
    }
}

fn path(remote: bool) -> &'static str {
    if remote { "environment-round-trip-link" } else { "this-pc" }
}

fn completed(sample: &Sample, paint: u64) -> [Option<Latency>; 2] {
    let Some(output) = sample.output else { return [None, None] };
    let total = paint.saturating_sub(sample.key);
    let newest = output.timing.newest.filter(|core| core.id == sample.id).and_then(|core| {
        (SLOW_US..=SAMPLE_US).contains(&total).then(|| Latency {
            kind: "key-to-paint",
            detail: path(sample.remote),
            total_us: total,
            keys: None,
            stage: None,
            stages: Some(stages(sample.remote, sample.key, core, output.at, paint)),
        })
    });
    let run = sample.run.filter(|run| run.stalled(paint)).map(|run| {
        let stages = [output.timing.first, output.timing.newest]
            .into_iter()
            .flatten()
            .find(|core| core.id == run.first)
            .map(|core| stages(sample.remote, run.at, core, output.at, paint));
        let stage = stages.map_or("unconfirmed", |values| slowest(sample.remote, values));
        Latency {
            kind: "typing-stalled-ended",
            detail: path(sample.remote),
            total_us: paint.saturating_sub(run.at),
            keys: Some(run.keys),
            stage: Some(stage),
            stages,
        }
    });
    [newest, run]
}

fn slowest(remote: bool, stages: Stages) -> &'static str {
    let links = if remote { ["environment-link", "output-batch"] } else { ["window-to-core", "output-to-window"] };
    [links[0], "core-to-pty", "pty-to-output", links[1], "window-to-paint"]
        .into_iter()
        .zip(stages)
        .filter_map(|(name, time)| time.map(|time| (name, time)))
        .max_by_key(|(_, time)| *time)
        .map_or("unconfirmed", |(name, _)| name)
}

fn stages(remote: bool, key: u64, core: CoreOutput, arrival: u64, paint: u64) -> Stages {
    let paint = paint.saturating_sub(arrival);
    if remote {
        let link = arrival
            .saturating_sub(key)
            .saturating_sub(core.receive_to_write_us)
            .saturating_sub(core.write_to_read_us)
            .saturating_sub(core.read_to_emit_us);
        [Some(link), Some(core.receive_to_write_us), Some(core.write_to_read_us), Some(core.read_to_emit_us), Some(paint)]
    } else {
        [
            core.received_us.checked_sub(key),
            Some(core.receive_to_write_us),
            Some(core.write_to_read_us),
            arrival.checked_sub(core.read_us),
            Some(paint),
        ]
    }
}

fn onset(sample: &mut Sample, now: u64) -> Option<Latency> {
    let run = sample.run.as_mut()?;
    if sample.output.is_some() || run.announced || !run.stalled(now) {
        return None;
    }
    run.announced = true;
    Some(Latency {
        kind: "typing-stalled-started",
        detail: path(sample.remote),
        total_us: now.saturating_sub(run.at),
        keys: Some(run.keys),
        stage: Some("awaiting-output"),
        stages: None,
    })
}

fn cancel_sample(matches: impl FnOnce(&Sample) -> bool) {
    if CURRENT.load(Relaxed) != 0
        && let Ok(mut slot) = SAMPLE.try_lock()
        && slot.take_if(|sample| matches(sample)).is_some()
    {
        CURRENT.store(0, Relaxed);
    }
}

pub(crate) fn detach(route: u64) {
    let id = CURRENT.load(Relaxed);
    if id != 0 && ROUTE.load(Relaxed) == route {
        let _ = CURRENT.compare_exchange(id, 0, Relaxed, Relaxed);
    }
}

pub fn unfocused() {
    FOCUS_EPOCH.fetch_add(1, Relaxed);
    CURRENT.store(0, Relaxed);
}

pub fn expire() {
    let now = now_us();
    cancel_sample(|sample| now.saturating_sub(sample.run.map_or(sample.key, |run| run.at)) >= SAMPLE_US);
    if !tracking() {
        return;
    }
    let report = SAMPLE.try_lock().ok().and_then(|mut slot| onset(slot.as_mut().filter(|sample| awaiting(sample.id))?, now));
    if let (Some(report), Some(line)) = (REPORT.get(), report) {
        report(line);
    }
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
        };
        Arrival { timing: Timing { newest: Some(newest), first: None }, at }
    }

    #[test]
    fn same_host_stages_add_up_to_key_to_paint() {
        let output = echo(1, 20_000, 100_000, 400_000, 560_000);
        assert_eq!(
            stages(false, 10_000, output.timing.newest.unwrap(), output.at, 600_000),
            [Some(10_000), Some(100_000), Some(400_000), Some(40_000), Some(40_000)]
        );
    }

    #[test]
    fn guest_stages_use_durations_even_with_a_different_clock_origin() {
        let output = echo(1, 100_000_000, 100_000, 400_000, 560_000);
        assert_eq!(
            stages(true, 10_000, output.timing.newest.unwrap(), output.at, 600_000),
            [Some(30_000), Some(100_000), Some(400_000), Some(20_000), Some(40_000)]
        );
    }

    #[test]
    fn typing_stalls_keep_the_oldest_key_and_report_the_stage_that_took_the_time() {
        static TIME: AtomicU64 = AtomicU64::new(1_000_000);
        static REPORTS: Mutex<Vec<Latency>> = Mutex::new(Vec::new());
        let _test = super::super::tests::SERIAL.lock().unwrap();
        enable(|| TIME.load(Relaxed), |line| REPORTS.lock().unwrap().push(line));
        let route = u64::MAX - 1;
        for (case, expected, delays) in [
            (0, "window-to-core", [5_998_000, 1_000, 1_000]),
            (1, "core-to-pty", [1_000, 5_998_000, 1_000]),
            (2, "pty-to-output", [1_000, 1_000, 5_998_000]),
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
            assert_eq!(arrived(route, arrived_output), last);
            parsed(route, last);
            assert_eq!(snapshot(route), last);
            paint(last);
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
        assert_eq!(arrived(route, output), latest);
        parsed(route, latest);
        paint(latest);
        for i in 0..40 {
            let key_at = 55_000_000 + i * 150_000;
            TIME.store(key_at, Relaxed);
            let id = begin(route, false);
            // Prompt untagged output also breaks the unanswered run.
            let output = if i % 2 == 0 {
                echo(id, key_at + 1_000, 1_000, 1_000, key_at + 5_000)
            } else {
                Arrival { timing: Timing::default(), at: key_at + 5_000 }
            };
            TIME.store(output.at, Relaxed);
            let trace = arrived(route, output);
            parsed(route, trace);
            paint(trace);
            expire();
        }
        assert!(REPORTS.lock().unwrap().is_empty());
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
    }
}
