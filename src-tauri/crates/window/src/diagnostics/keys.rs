//! One outstanding sample of the focused terminal's input. More keys may
//! pass while it is outstanding. The correlation is with subsequent output
//! from the PTY, which can include a concurrent CLI redraw.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

const SLOW_US: u64 = 500_000;
const NO_OUTPUT_US: u64 = 5_000_000;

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
}

type Report = fn(&'static str, u64, [Option<u64>; 5]);
static REPORT: OnceLock<Report> = OnceLock::new();
static CLOCK: OnceLock<fn() -> u64> = OnceLock::new();
static SAMPLE: Mutex<Option<Sample>> = Mutex::new(None);
static CURRENT: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static WIRE_ID: Cell<u64> = const { Cell::new(0) };
    static INPUT_AT: Cell<u64> = const { Cell::new(0) };
}

pub struct InputTime(u64);

/// Scope the timestamp to a platform input message or a terminal key handler.
/// Nested handlers keep the earlier timestamp.
pub fn input_time(age_us: u64) -> InputTime {
    let previous = INPUT_AT.get();
    if previous == 0 && CURRENT.load(Relaxed) == 0 {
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
    if CURRENT.load(Relaxed) != 0 || CLOCK.get().is_none() {
        return 0;
    }
    let Ok(mut slot) = SAMPLE.try_lock() else { return 0 };
    if slot.is_some() {
        return 0;
    }
    let id = (u64::from(std::process::id()) << 32) | (NEXT.fetch_add(1, Relaxed) & u64::from(u32::MAX));
    let key = match INPUT_AT.get() {
        0 => now_us(),
        at => at,
    };
    *slot = Some(Sample { id, route, remote, key, output: None, parsed: false });
    CURRENT.store(id, Relaxed);
    id
}

pub(crate) fn sending(id: u64, send: impl FnOnce() -> bool) -> bool {
    WIRE_ID.set(id);
    let sent = send();
    WIRE_ID.set(0);
    if !sent && id != 0 {
        cancel_sample(|sample| sample.id == id);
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
        && let Some(sample) = slot.as_ref().filter(|s| s.route == route && s.parsed)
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
    let Some(sample) = slot.take_if(|s| s.id == id && s.parsed && s.output.is_some()) else { return };
    CURRENT.store(0, Relaxed);
    drop(slot);
    let paint = now_us();
    let total = paint.saturating_sub(sample.key);
    if total < SLOW_US {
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
    cancel_sample(|sample| sample.route == route);
}

pub fn expire() {
    if CURRENT.load(Relaxed) == 0 {
        return;
    }
    let Ok(mut slot) = SAMPLE.try_lock() else { return };
    let now = now_us();
    let Some(sample) = slot.take_if(|sample| {
        let elapsed = now.saturating_sub(sample.key);
        elapsed >= NO_OUTPUT_US && (sample.output.is_none() || elapsed >= 60_000_000)
    }) else {
        return;
    };
    CURRENT.store(0, Relaxed);
    drop(slot);
    if sample.output.is_none() {
        super::report("key-no-output", if sample.remote { "environment" } else { "this-pc" }, now.saturating_sub(sample.key) / 1000);
    }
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
        (Sample { id: 1, route: 4, remote, key: 10_000, output: Some(output), parsed: true }, output)
    }

    #[test]
    fn same_host_stages_add_up_to_key_to_paint() {
        let (sample, output) = sample(false);
        assert_eq!(
            stages(&sample, output, 600_000),
            ("this-pc", [Some(10_000), Some(100_000), Some(400_000), Some(40_000), Some(40_000)])
        );
    }

    #[test]
    fn guest_stages_use_durations_even_with_a_different_clock_origin() {
        let (sample, output) = sample(true);
        assert_eq!(
            stages(&sample, output, 600_000),
            ("environment-round-trip-link", [Some(30_000), Some(100_000), Some(400_000), Some(20_000), Some(40_000)])
        );
    }
}
