use luna_window::diagnostics::keys::{pty_stage, CoreOutput, Timing, FIRST_KEY, SAMPLE_US};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

#[derive(Clone, Copy)]
pub(crate) struct Key {
    id: u64,
    received_us: u64,
}

thread_local! {
    static INPUT: Cell<Option<Key>> = const { Cell::new(None) };
}

pub(crate) fn dispatch(id: u64, run: impl FnOnce()) {
    INPUT.set((id != 0).then(|| Key { id, received_us: monotonic_us() }));
    run();
    INPUT.set(None);
}

pub(crate) fn take() -> Option<Key> {
    INPUT.take()
}

const RETURN_RACE_US: u64 = 2_000;
const WRITE_FAILED: u64 = u64::MAX;

struct Write {
    key: Key,
    first: (Key, Option<u64>),
    began: u64,
    candidate: bool,
}

pub(crate) enum Read {
    AfterWrite(Timing),
    DuringWrite { id: u64, at: u64 },
}

/// An echo this fast is in no record for its wait, and goes to the window
/// without the reader's part of it.
const READER_PART_US: u64 = 100_000;
/// A run of keys is recorded as unanswered this long after the last of them.
const UNANSWERED_US: u64 = 3_000_000;
/// The window's own number for a run (its keys.rs `RUN_KEYS`): a key or two
/// that a CLI has nothing to say to is no pause.
const RUN_KEYS: u32 = 3;

/// When a read returned, and when the reader had gone in for it, where a key
/// was waiting by then (else 0: it was there before the key).
#[derive(Clone, Copy)]
pub(crate) struct Seen {
    at: u64,
    entered: u64,
}

/// A run of keys the CLI has not answered, as the core sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unanswered {
    pub(super) waited_us: u64,
    pub(super) keys: u32,
    pub(super) stage: &'static str,
    /// Until the PTY took the first key, and how much of the wait since the
    /// reader was not back at the PTY. None while the PTY has not taken one.
    pub(super) core_to_pty_us: Option<u64>,
    pub(super) reader_busy_us: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Output {
    pending: AtomicBool,
    ended: AtomicU64,
    input: Mutex<Option<Write>>,
    /// Where the reader is: the low bit is set while it is out of the PTY's
    /// read, the rest is when it came or went, or 0 where no key waited then
    /// and the clock was not read. Written by the reader alone.
    reader: AtomicU64,
    /// The first key of the run last recorded as unanswered.
    recorded: AtomicU64,
}

/// The outputs of the sessions, for `watch`. The threads that carry a key
/// and its echo never take this lock.
static WATCHED: Mutex<Vec<Weak<Output>>> = Mutex::new(Vec::new());

/// Records each run of keys that has waited too long, once. On the core's
/// activity tick, so up to one of those late.
pub(crate) fn watch() {
    let watched: Vec<_> = {
        let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
        watched.retain(|output| output.strong_count() != 0);
        watched.iter().filter_map(Weak::upgrade).collect()
    };
    for output in watched {
        if let Some(run) = output.unanswered(monotonic_us) {
            super::unanswered(run);
        }
    }
}

impl Output {
    pub(crate) fn watched() -> Arc<Self> {
        let output = Arc::new(Self::default());
        WATCHED.lock().unwrap_or_else(|e| e.into_inner()).push(Arc::downgrade(&output));
        output
    }

    pub(crate) fn begin(&self, key: Key, now: u64) -> bool {
        let Ok(mut input) = self.input.try_lock() else { return false };
        let end = self.ended.swap(0, Ordering::Relaxed);
        let first = input
            .as_ref()
            .filter(|write| end != WRITE_FAILED && key.id & FIRST_KEY == 0 && key.id >> 32 == write.key.id >> 32)
            .map_or((key, None), |write| {
                let (first, wrote) = write.first;
                (first, wrote.or((first.id == write.key.id && end != 0).then_some(end)))
            });
        *input = Some(Write { key, first, began: now, candidate: false });
        self.pending.store(true, Ordering::Release);
        true
    }

    /// Only the PTY writer publishes this, after a successful `begin`.
    /// A concurrent read cannot prevent publication of the write time.
    pub(crate) fn written(&self, end: Option<u64>) {
        self.ended.store(end.unwrap_or(WRITE_FAILED), Ordering::Release);
    }

    fn clear(&self, input: &mut Option<Write>) {
        *input = None;
        self.pending.store(false, Ordering::Release);
    }

    /// One read of the PTY by its reader, `read`, with when it returned and
    /// when the reader had gone in for it, where a key waited.
    pub(crate) fn read<T>(&self, read: impl FnOnce() -> T) -> (T, Option<Seen>) {
        let entered = self.reading();
        let read = read();
        (read, self.read_stamp(entered))
    }

    /// The reader goes in for the next read: what `read_stamp` is given once
    /// that returns. The clock is read only while a key waits.
    fn reading(&self) -> u64 {
        let now = self.stamp();
        self.reader.store(now << 1, Ordering::Release);
        now
    }

    /// The read the reader went in for at `entered` has returned.
    fn read_stamp(&self, entered: u64) -> Option<Seen> {
        let at = self.stamp();
        self.reader.store(at << 1 | 1, Ordering::Release);
        (at != 0).then_some(Seen { at, entered })
    }

    fn stamp(&self) -> u64 {
        if self.pending.load(Ordering::Acquire) {
            monotonic_us()
        } else {
            0
        }
    }

    /// The run of keys that waits too long at `clock`'s time and was not
    /// recorded yet. It takes the lock the writer and the reader only try: for
    /// keys the PTY took, once the wait shows without it, and for a write
    /// under way at each look, as only the lock says when that began.
    /// A wait first seen past `SAMPLE_US` is none: the looks come every few
    /// seconds, so the PC slept.
    fn unanswered(&self, clock: impl Fn() -> u64) -> Option<Unanswered> {
        if !self.pending.load(Ordering::Acquire) {
            return None;
        }
        let waits = |since: u64| (UNANSWERED_US..=SAMPLE_US).contains(&clock().saturating_sub(since));
        let end = self.ended.load(Ordering::Acquire);
        if end == WRITE_FAILED || (end != 0 && !waits(end)) {
            return None;
        }
        let input = self.input.try_lock().ok()?;
        let write = input.as_ref()?;
        let end = self.ended.load(Ordering::Acquire);
        let reader = self.reader.load(Ordering::Acquire);
        let now = clock();
        let (first, wrote) = write.first;
        if end == WRITE_FAILED || !waits(if end == 0 { write.began } else { end }) || self.recorded.load(Ordering::Relaxed) == first.id {
            return None;
        }
        // The window numbers a run's keys two apart, its first one higher.
        let keys = (write.key.id as u32).wrapping_sub(first.id as u32).div_ceil(2) + 1;
        let waited_us = now.saturating_sub(first.received_us);
        let run = if end == 0 {
            Unanswered { waited_us, keys, stage: "core-to-pty", core_to_pty_us: None, reader_busy_us: None }
        } else {
            if keys < RUN_KEYS {
                return None;
            }
            let wrote = wrote.unwrap_or(end);
            let since = reader >> 1;
            let away = reader & 1 == 1;
            let busy = if away { now.saturating_sub(since.max(wrote)) } else { since.saturating_sub(wrote) };
            // A read has returned since the write: the answer is here, and the
            // reader has it in hand. Late is only what keeps it there.
            let answered = away && since > wrote;
            if answered && busy < READER_PART_US {
                return None;
            }
            Unanswered {
                waited_us,
                keys,
                stage: if answered { "reader-away" } else { pty_stage(now.saturating_sub(wrote), Some(busy)) },
                core_to_pty_us: Some(wrote.saturating_sub(first.received_us)),
                reader_busy_us: Some(busy),
            }
        };
        self.recorded.store(first.id, Ordering::Relaxed);
        Some(run)
    }

    pub(crate) fn read_at(&self, seen: Seen) -> Option<Read> {
        let now = seen.at;
        let mut input = self.input.try_lock().ok()?;
        let end = self.ended.load(Ordering::Acquire);
        if end == WRITE_FAILED {
            self.clear(&mut input);
            return None;
        }
        let write = input.as_mut()?;
        if end != 0 && end <= now {
            let timing = written_output(write, end, seen);
            self.clear(&mut input);
            return Some(Read::AfterWrite(timing));
        }
        if let Some(first) = write.first.1.filter(|&end| end <= now) {
            let timing = output(write.first.0, first, seen);
            // Output answered the first write while a later write was in progress.
            write.first = (write.key, None);
            return Some(Read::AfterWrite(Timing { newest: None, first: timing }));
        }
        // A read early in a short write can be its echo, but only keep it as
        // a candidate. The emitter can verify the call actually returned.
        if now.checked_sub(write.began)? <= RETURN_RACE_US && !write.candidate {
            write.candidate = true;
            return Some(Read::DuringWrite { id: write.key.id, at: now });
        }
        None
    }

    pub(crate) fn resolve(&self, read: Read) -> Option<Timing> {
        let (id, at) = match read {
            Read::AfterWrite(timing) => return Some(timing),
            Read::DuringWrite { id, at } => (id, at),
        };
        let mut input = self.input.try_lock().ok()?;
        let write = input.as_ref().filter(|write| write.key.id == id)?;
        let end = self.ended.load(Ordering::Acquire);
        if end == 0 || end == WRITE_FAILED {
            return None;
        }
        // Only a call that began and returned within this small window can
        // use the racing read. A blocked write always needs a later read.
        if end.saturating_sub(write.began) > RETURN_RACE_US {
            return None;
        }
        let mut timing = written_output(write, end.min(at), Seen { at, entered: 0 });
        if let Some(newest) = timing.newest.as_mut() {
            newest.raced_write = end > at;
        }
        if end <= at {
            self.clear(&mut input);
        }
        Some(timing)
    }
}

fn written_output(write: &Write, wrote: u64, read: Seen) -> Timing {
    let newest = output(write.key, wrote, read);
    let first = if write.first.0.id == write.key.id { None } else { write.first.1.and_then(|end| output(write.first.0, end, read)) };
    Timing { newest, first }
}

fn output(key: Key, write_us: u64, read: Seen) -> Option<CoreOutput> {
    let read_us = read.at;
    let write_to_read_us = read_us.checked_sub(write_us)?;
    CoreOutput {
        id: key.id,
        received_us: key.received_us,
        read_us,
        receive_to_write_us: write_us.checked_sub(key.received_us)?,
        write_to_read_us,
        read_to_emit_us: 0,
        raced_write: false,
        reader_busy_us: (write_to_read_us >= READER_PART_US).then(|| read.entered.saturating_sub(write_us)),
    }
    .bounded()
}

/// A session's keys, in `watch`'s list, that nothing has come of for longer
/// than it takes to record them.
#[cfg(test)]
pub(crate) fn unanswered_for_test() -> Arc<Output> {
    let output = Output::watched();
    let at = monotonic_us() - UNANSWERED_US - 1_000_000;
    for id in [1, 2, 4] {
        assert!(output.begin(Key { id, received_us: at }, at));
        output.written(Some(at));
    }
    output
}

#[cfg(test)]
impl Output {
    pub(crate) fn was_recorded(&self) -> bool {
        self.recorded.load(Ordering::Relaxed) != 0
    }
}

#[cfg(windows)]
pub(crate) fn monotonic_us() -> u64 {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    static FREQUENCY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let frequency = *FREQUENCY.get_or_init(|| {
        let mut value = 0;
        // SAFETY: the OS writes one i64.
        unsafe { QueryPerformanceFrequency(&mut value) }.map_or(1, |()| value.max(1) as u64)
    });
    let mut counter = 0;
    // SAFETY: the OS writes one i64. QPC uses the same counter for every
    // process on this Windows host.
    unsafe { QueryPerformanceCounter(&mut counter) }.map_or(0, |()| {
        let counter = counter.max(0) as u64;
        (counter / frequency) * 1_000_000 + (counter % frequency) * 1_000_000 / frequency
    })
}

#[cfg(unix)]
pub(crate) fn monotonic_us() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: time is a writable timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1_000_000 + time.tv_nsec as u64 / 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: u64) -> Key {
        Key { id, received_us: 100 }
    }

    fn seen(at: u64) -> Seen {
        Seen { at, entered: 0 }
    }

    /// `keys` keys of one run, as the window numbers them, each written.
    fn typed(output: &Output, first: u64, keys: u64) {
        for i in 0..keys {
            let at = 1_000 + i * 1_000;
            assert!(output.begin(Key { id: first + i * 2 - u64::from(i != 0), received_us: at }, at + 10));
            output.written(Some(at + 30));
        }
    }

    #[test]
    fn a_long_wait_says_how_much_of_it_the_reader_was_away() {
        let output = Output::default();
        let read = |at, entered| {
            output.begin(key(1), 200);
            output.written(Some(300));
            output.resolve(output.read_at(Seen { at, entered }).unwrap()).unwrap().newest.unwrap()
        };
        assert_eq!(read(2_000_300, 0).reader_busy_us, Some(0), "it was in the read before the key came");
        assert_eq!(read(2_000_300, 250).reader_busy_us, Some(0), "it went in while the key was written");
        assert_eq!(read(2_000_300, 1_500_300).reader_busy_us, Some(1_500_000));
        assert_eq!(read(50_000, 40_000).reader_busy_us, None, "no record is written of so short a wait");
        let echo = serde_json::to_value(read(50_000, 40_000)).unwrap();
        assert!(echo.get("reader_busy_us").is_none(), "an ordinary echo goes out as before: {echo}");
    }

    #[test]
    fn the_reader_reads_the_clock_only_while_a_key_waits() {
        let output = Output::default();
        assert_eq!(output.reading(), 0);
        assert!(output.read_stamp(0).is_none());
        assert_eq!(output.reader.load(Ordering::Relaxed), 1, "away, since no known time");
        assert_eq!(output.reading(), 0);
        assert_eq!(output.reader.load(Ordering::Relaxed), 0);
        output.begin(key(1), 200);
        output.written(Some(300));
        let entered = output.reading();
        assert_ne!(entered, 0);
        assert_eq!(output.reader.load(Ordering::Relaxed), entered << 1);
        let seen = output.read_stamp(entered).unwrap();
        assert_eq!(output.reader.load(Ordering::Relaxed), seen.at << 1 | 1);
        assert_eq!(seen.entered, entered);
    }

    /// The PTY's reader reads through this alone (pty/spawn.rs), so it cannot
    /// go in unseen.
    #[test]
    fn a_read_shows_the_reader_in_it_and_out_of_it() {
        let output = Output::default();
        output.begin(key(1), 200);
        output.written(Some(300));
        let (entered, seen) = output.read(|| {
            let reader = output.reader.load(Ordering::Relaxed);
            assert!(reader != 0 && reader & 1 == 0, "in the read, since a known time");
            reader >> 1
        });
        assert_eq!(seen.unwrap().entered, entered);
        assert_eq!(output.reader.load(Ordering::Relaxed) & 1, 1);
    }

    /// A PC that slept right after a key: hours are no wait of the CLI's.
    #[test]
    fn a_wait_first_seen_after_a_sleep_is_not_recorded() {
        let output = Output::default();
        typed(&output, 1, 3);
        assert_eq!(output.unanswered(|| 4_030 + SAMPLE_US), None);
        let writing = Output::default();
        writing.begin(key(1), 200);
        assert_eq!(writing.unanswered(|| 201 + SAMPLE_US), None);
        assert!(writing.unanswered(|| 200 + SAMPLE_US).is_some());
    }

    #[test]
    fn a_run_without_an_answer_is_recorded_once() {
        let output = Output::default();
        typed(&output, 1, 4);
        let last = 4_030;
        assert_eq!(output.unanswered(|| last + UNANSWERED_US - 1), None);
        let run = output.unanswered(|| last + UNANSWERED_US).unwrap();
        assert_eq!(
            run,
            Unanswered {
                waited_us: last + UNANSWERED_US - 1_000,
                keys: 4,
                stage: "waiting-for-cli-output",
                core_to_pty_us: Some(30),
                reader_busy_us: Some(0)
            }
        );
        assert_eq!(output.unanswered(|| last + UNANSWERED_US * 2), None, "once a run");
        assert!(output.read_at(seen(last + UNANSWERED_US * 2)).is_some(), "and its answer is still timed");
        assert_eq!(output.unanswered(|| last + UNANSWERED_US * 3), None, "answered");
        // A key or two that nothing comes of is no pause.
        typed(&output, 101, 2);
        assert_eq!(output.unanswered(|| last + UNANSWERED_US), None);
        typed(&output, 201, 3);
        assert_eq!(output.unanswered(|| last + UNANSWERED_US).unwrap().keys, 3);
    }

    #[test]
    fn a_run_without_an_answer_says_where_the_reader_is() {
        let now = 10_000_000;
        // The first key was written at 1,030.
        for (reader, busy, stage) in [
            (0, 0, "waiting-for-cli-output"),
            (500 << 1, 0, "waiting-for-cli-output"),
            (2_001_030 << 1, 2_000_000, "waiting-for-cli-output"),
            (6_001_030 << 1, 6_000_000, "reader-away"),
            (1, now - 1_030, "reader-away"),
            (900 << 1 | 1, now - 1_030, "reader-away"),
            (4_000_000 << 1 | 1, 6_000_000, "reader-away"),
            // It has had the answer for a second.
            (9_000_000 << 1 | 1, 1_000_000, "reader-away"),
        ] {
            let output = Output::default();
            typed(&output, 1, 3);
            output.reader.store(reader, Ordering::Relaxed);
            let run = output.unanswered(|| now).unwrap();
            assert_eq!((run.reader_busy_us, run.stage), (Some(busy), stage), "{reader}");
        }
        // The answer has only just come: no run without one, unless it stays.
        let output = Output::default();
        typed(&output, 1, 3);
        output.reader.store((now - 10) << 1 | 1, Ordering::Relaxed);
        assert_eq!(output.unanswered(|| now), None);
        assert_eq!(output.unanswered(|| now + READER_PART_US).unwrap().stage, "reader-away");
    }

    #[test]
    fn a_key_the_pty_does_not_take_is_recorded_whatever_the_run() {
        let output = Output::default();
        output.begin(key(1), 200);
        assert_eq!(output.unanswered(|| 200 + UNANSWERED_US - 1), None);
        let run = output.unanswered(|| 200 + UNANSWERED_US).unwrap();
        assert_eq!((run.stage, run.keys, run.core_to_pty_us, run.reader_busy_us), ("core-to-pty", 1, None, None));
        assert_eq!(output.unanswered(|| 200 + UNANSWERED_US * 2), None);
        let failed = Output::default();
        failed.begin(key(1), 200);
        failed.written(None);
        assert_eq!(failed.unanswered(|| 200 + UNANSWERED_US), None);
    }

    #[test]
    fn output_during_a_blocked_write_does_not_consume_the_sample() {
        let output = Output::default();
        output.begin(key(1), 200);
        let early = output.read_at(seen(300)).unwrap();
        assert!(output.read_at(seen(600_000)).is_none());
        output.written(Some(1_000_000));
        assert!(output.resolve(early).is_none());
        let tagged = output.resolve(output.read_at(seen(1_000_100)).unwrap()).unwrap().newest.unwrap();
        assert_eq!(tagged.id, 1);
        assert_eq!(tagged.write_to_read_us, 100);
        assert!(output.read_at(seen(1_000_200)).is_none());
    }

    #[test]
    fn output_racing_a_short_write_can_use_its_read_timestamp() {
        let output = Output::default();
        output.begin(key(1), 200);
        let echo = output.read_at(seen(300)).unwrap();
        output.written(Some(400));
        let tagged = output.resolve(echo).unwrap().newest.unwrap();
        assert_eq!(tagged.receive_to_write_us, 200);
        assert_eq!(tagged.write_to_read_us, 0);
        assert!(tagged.raced_write);
        let following = output.resolve(output.read_at(seen(450)).unwrap()).unwrap().newest.unwrap();
        assert_eq!(following.id, tagged.id);
        assert!(!following.raced_write);
    }

    #[test]
    fn newest_written_key_wins_and_expired_timing_is_omitted_at_source() {
        let output = Output::default();
        output.begin(key(1), 200);
        output.written(Some(300));
        output.begin(key(2), 400);
        output.written(Some(500));
        assert_eq!(output.resolve(output.read_at(seen(600)).unwrap()).unwrap().newest.unwrap().id, 2);
        output.begin(key(3), 700);
        output.written(Some(SAMPLE_US + 600));
        assert!(output.resolve(output.read_at(seen(SAMPLE_US + 700)).unwrap()).unwrap().newest.is_none());
        output.begin(key(4), 800);
        output.written(None);
        assert!(output.read_at(seen(900)).is_none());
    }

    #[test]
    fn preserves_first_receive_and_write_through_a_run() {
        let output = Output::default();
        output.begin(key(1), 200);
        output.written(Some(300));
        output.begin(Key { id: 2, received_us: 400 }, 450);
        output.written(Some(500));
        let timing = output.resolve(output.read_at(seen(6_000_000)).unwrap()).unwrap();
        let first = timing.first.unwrap();
        assert_eq!((first.id, first.received_us, first.receive_to_write_us), (1, 100, 200));
        assert_eq!(first.write_to_read_us, 5_999_700);
        assert_eq!(timing.newest.unwrap().id, 2);
        output.begin(key(4), 200);
        output.written(Some(300));
        output.begin(key(5), 400);
        output.written(Some(500));
        let timing = output.resolve(output.read_at(seen(600)).unwrap()).unwrap();
        assert_eq!(timing.newest.unwrap().id, 5);
        assert!(timing.first.is_none(), "a marked start discards the old run");
    }
}
