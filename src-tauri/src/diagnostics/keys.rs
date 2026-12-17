use luna_window::diagnostics::keys::{CoreOutput, Timing, FIRST_KEY};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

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

#[derive(Default)]
pub(crate) struct Output {
    pending: AtomicBool,
    ended: AtomicU64,
    input: Mutex<Option<Write>>,
}

impl Output {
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

    pub(crate) fn read_stamp(&self) -> Option<u64> {
        self.pending.load(Ordering::Acquire).then(monotonic_us)
    }

    pub(crate) fn read_at(&self, now: u64) -> Option<Read> {
        let mut input = self.input.try_lock().ok()?;
        let end = self.ended.load(Ordering::Acquire);
        if end == WRITE_FAILED {
            self.clear(&mut input);
            return None;
        }
        let write = input.as_mut()?;
        if end != 0 && end <= now {
            let timing = written_output(write, end, now);
            self.clear(&mut input);
            return Some(Read::AfterWrite(timing));
        }
        if let Some(first) = write.first.1.filter(|&end| end <= now) {
            let timing = output(write.first.0, first, now);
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
        let mut timing = written_output(write, end.min(at), at);
        if let Some(newest) = timing.newest.as_mut() {
            newest.raced_write = end > at;
        }
        if end <= at {
            self.clear(&mut input);
        }
        Some(timing)
    }
}

fn written_output(write: &Write, wrote: u64, read: u64) -> Timing {
    let newest = output(write.key, wrote, read);
    let first = if write.first.0.id == write.key.id { None } else { write.first.1.and_then(|end| output(write.first.0, end, read)) };
    Timing { newest, first }
}

fn output(key: Key, write_us: u64, read_us: u64) -> Option<CoreOutput> {
    CoreOutput {
        id: key.id,
        received_us: key.received_us,
        read_us,
        receive_to_write_us: write_us.checked_sub(key.received_us)?,
        write_to_read_us: read_us.checked_sub(write_us)?,
        read_to_emit_us: 0,
        raced_write: false,
    }
    .bounded()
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
    use luna_window::diagnostics::keys::SAMPLE_US;

    fn key(id: u64) -> Key {
        Key { id, received_us: 100 }
    }

    #[test]
    fn output_during_a_blocked_write_does_not_consume_the_sample() {
        let output = Output::default();
        output.begin(key(1), 200);
        let early = output.read_at(300).unwrap();
        assert!(output.read_at(600_000).is_none());
        output.written(Some(1_000_000));
        assert!(output.resolve(early).is_none());
        let tagged = output.resolve(output.read_at(1_000_100).unwrap()).unwrap().newest.unwrap();
        assert_eq!(tagged.id, 1);
        assert_eq!(tagged.write_to_read_us, 100);
        assert!(output.read_at(1_000_200).is_none());
    }

    #[test]
    fn output_racing_a_short_write_can_use_its_read_timestamp() {
        let output = Output::default();
        output.begin(key(1), 200);
        let echo = output.read_at(300).unwrap();
        output.written(Some(400));
        let tagged = output.resolve(echo).unwrap().newest.unwrap();
        assert_eq!(tagged.receive_to_write_us, 200);
        assert_eq!(tagged.write_to_read_us, 0);
        assert!(tagged.raced_write);
        let following = output.resolve(output.read_at(450).unwrap()).unwrap().newest.unwrap();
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
        assert_eq!(output.resolve(output.read_at(600).unwrap()).unwrap().newest.unwrap().id, 2);
        output.begin(key(3), 700);
        output.written(Some(SAMPLE_US + 600));
        assert!(output.resolve(output.read_at(SAMPLE_US + 700).unwrap()).unwrap().newest.is_none());
        output.begin(key(4), 800);
        output.written(None);
        assert!(output.read_at(900).is_none());
    }

    #[test]
    fn preserves_first_receive_and_write_through_a_run() {
        let output = Output::default();
        output.begin(key(1), 200);
        output.written(Some(300));
        output.begin(Key { id: 2, received_us: 400 }, 450);
        output.written(Some(500));
        let timing = output.resolve(output.read_at(6_000_000).unwrap()).unwrap();
        let first = timing.first.unwrap();
        assert_eq!((first.id, first.received_us, first.receive_to_write_us), (1, 100, 200));
        assert_eq!(first.write_to_read_us, 5_999_700);
        assert_eq!(timing.newest.unwrap().id, 2);
        output.begin(key(4), 200);
        output.written(Some(300));
        output.begin(key(5), 400);
        output.written(Some(500));
        let timing = output.resolve(output.read_at(600).unwrap()).unwrap();
        assert_eq!(timing.newest.unwrap().id, 5);
        assert!(timing.first.is_none(), "a marked start discards the old run");
    }
}
