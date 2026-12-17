//! Samples the newest key of the focused pane until output can be painted.
//! PTY output is a byte stream, so the association is temporal.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

const SLOW_US: u64 = 500_000;
pub const SAMPLE_US: u64 = 60_000_000;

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

#[derive(Clone, Copy)]
pub struct Arrival {
    pub core: CoreOutput,
    pub at: u64,
}

struct Sample {
    id: u64,
    route: u64,
    remote: bool,
    key: u64,
    output: Option<Arrival>,
    parsed: bool,
    focus_epoch: u64,
}

type Report = fn(&'static str, u64, [Option<u64>; 5]);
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
    let Ok(mut slot) = SAMPLE.try_lock() else {
        CURRENT.store(0, Relaxed);
        return 0;
    };
    let focus_epoch = FOCUS_EPOCH.load(Relaxed);
    if slot
        .as_ref()
        .is_some_and(|sample| sample.route == route && sample.focus_epoch == focus_epoch && sample.output.is_some() && awaiting(sample.id))
    {
        return 0;
    }
    let id = (u64::from(std::process::id()) << 32) | (NEXT.fetch_add(1, Relaxed) & u64::from(u32::MAX));
    let key = match INPUT_AT.get() {
        0 => now_us(),
        at => at,
    };
    *slot = Some(Sample { id, route, remote, key, output: None, parsed: false, focus_epoch });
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

pub(crate) fn arrived(route: u64, output: Arrival) {
    if awaiting(output.core.id)
        && let Ok(mut slot) = SAMPLE.try_lock()
        && let Some(sample) = slot.as_mut().filter(|s| s.route == route && s.id == output.core.id && s.output.is_none())
    {
        sample.output = Some(output);
    }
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
    let paint = now_us();
    let total = paint.saturating_sub(sample.key);
    if !(SLOW_US..=SAMPLE_US).contains(&total) {
        return;
    }
    let Some(output) = sample.output else { return };
    let (detail, stages) = stages(&sample, output, paint);
    if let Some(report) = REPORT.get() {
        report(detail, total, stages);
    }
}

fn stages(sample: &Sample, output: Arrival, paint: u64) -> (&'static str, [Option<u64>; 5]) {
    let core = output.core;
    let paint = paint.saturating_sub(output.at);
    if sample.remote {
        let link = output
            .at
            .saturating_sub(sample.key)
            .saturating_sub(core.receive_to_write_us)
            .saturating_sub(core.write_to_read_us)
            .saturating_sub(core.read_to_emit_us);
        (
            "environment-round-trip-link",
            [Some(link), Some(core.receive_to_write_us), Some(core.write_to_read_us), Some(core.read_to_emit_us), Some(paint)],
        )
    } else {
        (
            "this-pc",
            [
                core.received_us.checked_sub(sample.key),
                Some(core.receive_to_write_us),
                Some(core.write_to_read_us),
                output.at.checked_sub(core.read_us),
                Some(paint),
            ],
        )
    }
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
    cancel_sample(|sample| now_us().saturating_sub(sample.key) >= SAMPLE_US);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(remote: bool) -> (Sample, Arrival) {
        let output = Arrival {
            core: CoreOutput {
                id: 1,
                received_us: if remote { 100_000_000 } else { 20_000 },
                read_us: if remote { 100_500_000 } else { 520_000 },
                receive_to_write_us: 100_000,
                write_to_read_us: 400_000,
                read_to_emit_us: 20_000,
            },
            at: 560_000,
        };
        (Sample { id: 1, route: 4, remote, key: 10_000, output: Some(output), parsed: true, focus_epoch: 0 }, output)
    }

    #[test]
    fn same_host_stages_add_up_to_key_to_paint() {
        let (sample, output) = sample(false);
        assert_eq!(stages(&sample, output, 600_000), ("this-pc", [Some(10_000), Some(100_000), Some(400_000), Some(40_000), Some(40_000)]));
    }

    #[test]
    fn guest_stages_use_durations_even_with_a_different_clock_origin() {
        let (sample, output) = sample(true);
        assert_eq!(
            stages(&sample, output, 600_000),
            ("environment-round-trip-link", [Some(30_000), Some(100_000), Some(400_000), Some(20_000), Some(40_000)])
        );
    }

    #[test]
    fn live_sample_tracks_latest_key_and_cancels_on_hide_or_timeout() {
        static TIME: AtomicU64 = AtomicU64::new(1_000_000);
        static REPORTS: Mutex<Vec<u64>> = Mutex::new(Vec::new());
        let _test = super::super::tests::SERIAL.lock().unwrap();
        enable(|| TIME.load(Relaxed), |_, total, _| REPORTS.lock().unwrap().push(total));
        let route = 4;
        let first = begin(route, false);
        let second = begin(route, false);
        assert_ne!(first, second);
        assert!(!awaiting(first), "the silent key is superseded");
        TIME.store(7_000_000, Relaxed);
        expire();
        assert!(awaiting(second));
        let (_, mut echo) = sample(false);
        echo.core.id = first;
        arrived(route, echo);
        parsed(route, first);
        assert_eq!(snapshot(route), 0);
        echo.core.id = second;
        arrived(route, echo);
        parsed(route, second);
        assert_eq!(snapshot(route), second);
        paint(second);
        assert_eq!(*REPORTS.lock().unwrap(), [6_000_000]);
        let hidden = begin(route, false);
        detach(route);
        assert!(!awaiting(hidden));
        let other = begin(route + 1, false);
        detach(route);
        assert!(awaiting(other));
        unfocused();
        assert!(!awaiting(other));
        let timed_out = begin(route, false);
        TIME.store(7_000_000 + SAMPLE_US, Relaxed);
        expire();
        assert!(!awaiting(timed_out));
        let held = begin(route, false);
        assert!(!sending(held, || false));
        assert!(!awaiting(held));
        assert_eq!(*REPORTS.lock().unwrap(), [6_000_000]);
    }
}
