use luna_window::diagnostics::keys::CoreOutput;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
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

#[derive(Default)]
pub(crate) struct Output {
    pending: AtomicBool,
    input: Mutex<Option<(Key, Option<u64>)>>,
}

impl Output {
    pub(crate) fn arm(&self, key: Key) {
        let Ok(mut input) = self.input.try_lock() else { return };
        *input = Some((key, None));
        self.pending.store(true, Ordering::Release);
    }

    pub(crate) fn written(&self, key: Key, ok: bool) {
        let Ok(mut input) = self.input.try_lock() else { return };
        if let Some((_, write_us)) = input.as_mut().filter(|(pending, _)| pending.id == key.id) {
            if ok {
                *write_us = Some(monotonic_us());
            } else {
                *input = None;
                self.pending.store(false, Ordering::Release);
            }
        }
    }

    pub(crate) fn read(&self) -> Option<CoreOutput> {
        if !self.pending.load(Ordering::Acquire) {
            return None;
        }
        let mut input = self.input.try_lock().ok()?;
        self.pending.store(false, Ordering::Release);
        let (key, written_us) = input.take()?;
        let read_us = monotonic_us();
        // The CLI can emit while its write is still returning. In that case
        // input reached the PTY by this read. The separate write incident
        // measures the entire OS call.
        let write_us = written_us.unwrap_or(read_us);
        let write_to_read_us = read_us.saturating_sub(write_us);
        (write_to_read_us < 60_000_000).then_some(CoreOutput {
            id: key.id,
            received_us: key.received_us,
            read_us,
            receive_to_write_us: write_us.saturating_sub(key.received_us),
            write_to_read_us,
            read_to_emit_us: 0,
        })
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
