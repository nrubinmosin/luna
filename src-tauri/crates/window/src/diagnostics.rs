//! Payload-free activity markers shared with the host's watchdog.

pub mod keys;

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Mutex, OnceLock};
use std::thread::Thread;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(usize)]
pub enum Activity {
    #[default]
    Dispatch,
    RenderWindow,
    RenderTerminal,
    PaintTerminal,
    HostEvent,
    DesktopAction,
    SendCommand,
    LinkLock,
    Clipboard,
    SaveState,
    WindowShow,
    NativeMessage,
    Draw,
    Present,
    TestFreeze,
    TerminalLock,
    ReadFile,
    KeyDispatch,
    RenderBoard,
    RenderSidebar,
    RenderSettings,
    RenderDialog,
    CoreStateEvent,
    StatusEvent,
    TestBusy,
}

impl Activity {
    pub fn from_index(index: usize) -> Self {
        [
            Self::Dispatch,
            Self::RenderWindow,
            Self::RenderTerminal,
            Self::PaintTerminal,
            Self::HostEvent,
            Self::DesktopAction,
            Self::SendCommand,
            Self::LinkLock,
            Self::Clipboard,
            Self::SaveState,
            Self::WindowShow,
            Self::NativeMessage,
            Self::Draw,
            Self::Present,
            Self::TestFreeze,
            Self::TerminalLock,
            Self::ReadFile,
            Self::KeyDispatch,
            Self::RenderBoard,
            Self::RenderSidebar,
            Self::RenderSettings,
            Self::RenderDialog,
            Self::CoreStateEvent,
            Self::StatusEvent,
            Self::TestBusy,
        ][index]
    }
}

const ACTIVITIES: usize = Activity::TestBusy as usize + 1;
static PROBING: AtomicBool = AtomicBool::new(false);
static TASKS: AtomicU64 = AtomicU64::new(0);
static WORK_MS: [AtomicU64; ACTIVITIES] = [const { AtomicU64::new(0) }; ACTIVITIES];

#[derive(Clone, Copy, Default)]
pub struct WorkTotals {
    tasks: u64,
    ms: [u64; ACTIVITIES],
}

impl WorkTotals {
    pub fn since(self, before: Self) -> (Activity, u64) {
        let kind = (0..ACTIVITIES).max_by_key(|&i| self.ms[i].saturating_sub(before.ms[i])).unwrap_or(0);
        let kind = if self.ms[kind] == before.ms[kind] { Activity::Dispatch } else { Activity::from_index(kind) };
        (kind, self.tasks.saturating_sub(before.tasks))
    }
}

pub fn probe_active(active: bool) {
    PROBING.store(active, Relaxed);
}

pub fn work_totals() -> WorkTotals {
    WorkTotals { tasks: TASKS.load(Relaxed), ms: std::array::from_fn(|i| WORK_MS[i].load(Relaxed)) }
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static LAST_ROUND: AtomicU64 = AtomicU64::new(0);
static LONGEST: AtomicU64 = AtomicU64::new(0);
const ACTIVITY_BITS: u32 = 8;
static MODAL: AtomicU32 = AtomicU32::new(0);
static SUPPRESSION_EPOCH: AtomicU64 = AtomicU64::new(0);
static RESUMED: AtomicU64 = AtomicU64::new(0);
static VISIBLE: AtomicBool = AtomicBool::new(false);
// The watchdog while it rests (`rest`). `RESTING`, and `CURRENT` and
// `VISIBLE` where they end a rest, are `SeqCst`: the watchdog sets the one and
// then reads the others, the window's thread the other way round, and one of
// the two has to see what the other wrote.
static RESTING: AtomicBool = AtomicBool::new(false);
static WATCHER: Mutex<Option<Thread>> = Mutex::new(None);
static COUNTS: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();

thread_local! {
    static UI: Cell<bool> = const { Cell::new(false) };
    #[cfg(windows)]
    static DRAW: Cell<Option<Breadcrumb>> = const { Cell::new(None) };
    #[cfg(windows)]
    static PRESENT: Cell<Option<Breadcrumb>> = const { Cell::new(None) };
}

pub fn start_ui() {
    START.get_or_init(Instant::now);
    UI.set(true);
    visible(true);
    #[cfg(windows)]
    gpui_platform_windows::observe_draws(|present, enter| {
        let slot = if present { &PRESENT } else { &DRAW };
        if enter {
            slot.set(Some(doing(if present { Activity::Present } else { Activity::Draw })));
        } else {
            slot.take();
        }
    });
    // A GPU that is behind no longer holds the window (vendor/PATCHES.md,
    // 7), so no freeze record names it: the frame that waits for it does.
    #[cfg(windows)]
    gpui_platform_windows::observe_frames_put_off(|ended, held| {
        let kind = if ended { "frame-put-off-ended" } else { "frame-put-off-started" };
        report(kind, "gpu-present", held.as_millis() as u64);
    });
}

pub fn elapsed_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub fn activity() -> Activity {
    Activity::from_index(CURRENT.load(Relaxed))
}

pub fn came_round() -> u64 {
    let now = elapsed_ms().max(1);
    LAST_ROUND.store(now, Relaxed);
    now
}

pub fn last_round() -> u64 {
    LAST_ROUND.load(Relaxed)
}

pub fn longest_since_tick() -> Option<(Activity, u64)> {
    let packed = LONGEST.swap(0, Relaxed);
    (packed != 0).then(|| (Activity::from_index((packed & 255) as usize), packed >> ACTIVITY_BITS))
}

pub struct Breadcrumb(Option<Work>);

struct Work {
    activity: Activity,
    previous: usize,
    since: u64,
    epoch: u64,
}

pub fn doing(activity: Activity) -> Breadcrumb {
    Breadcrumb(UI.get().then(|| {
        let previous = CURRENT.swap(activity as usize, SeqCst);
        let since = if previous == Activity::Dispatch as usize { came_round() } else { elapsed_ms() };
        if previous == Activity::Dispatch as usize {
            rouse();
        }
        Work { activity, previous, since, epoch: suppression_epoch() }
    }))
}

/// Asked by the watchdog, on its thread, before a long sleep: true while the
/// window is hidden and its thread at nothing, and then this thread is
/// unparked as soon as work starts there or the window shows. False, with no
/// rest taken, while there is something to watch.
pub fn rest() -> bool {
    *WATCHER.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::thread::current());
    RESTING.store(true, SeqCst);
    let idle = !VISIBLE.load(SeqCst) && CURRENT.load(SeqCst) == Activity::Dispatch as usize;
    if !idle {
        RESTING.store(false, SeqCst);
    }
    idle
}

fn rouse() {
    if RESTING.load(SeqCst)
        && RESTING.swap(false, SeqCst)
        && let Some(watcher) = WATCHER.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
    {
        watcher.unpark();
    }
}

impl Drop for Breadcrumb {
    fn drop(&mut self) {
        let Some(work) = self.0.take() else { return };
        let now = if work.previous == Activity::Dispatch as usize { came_round() } else { elapsed_ms() };
        let duration = now.saturating_sub(work.since);
        if work.previous == Activity::Dispatch as usize && PROBING.load(Relaxed) {
            WORK_MS[work.activity as usize].fetch_add(duration, Relaxed);
            TASKS.fetch_add(1, Relaxed);
        }
        if duration >= 500 && work.epoch == suppression_epoch() && MODAL.load(Relaxed) == 0 {
            let packed = (duration << ACTIVITY_BITS) | (work.activity as u64);
            let _ = LONGEST.try_update(Relaxed, Relaxed, |old| (packed >> ACTIVITY_BITS > old >> ACTIVITY_BITS).then_some(packed));
        }
        CURRENT.store(work.previous, Relaxed);
    }
}

pub fn visible(visible: bool) {
    VISIBLE.store(visible, SeqCst);
    if visible {
        rouse();
    } else {
        keys::unfocused();
        SUPPRESSION_EPOCH.fetch_add(1, Relaxed);
    }
}

pub fn is_visible() -> bool {
    VISIBLE.load(Relaxed)
}

pub fn modal(enter: bool) {
    if enter {
        MODAL.fetch_add(1, Relaxed);
        SUPPRESSION_EPOCH.fetch_add(1, Relaxed);
    } else {
        let _ = MODAL.try_update(Relaxed, Relaxed, |n| n.checked_sub(1));
    }
}

pub struct NativeDialog(bool);

pub fn native_dialog() -> NativeDialog {
    let active = UI.get();
    if active {
        modal(true);
    }
    NativeDialog(active)
}

impl Drop for NativeDialog {
    fn drop(&mut self) {
        if self.0 {
            modal(false);
        }
    }
}

pub fn resumed() {
    RESUMED.store(elapsed_ms().max(1), Relaxed);
    SUPPRESSION_EPOCH.fetch_add(1, Relaxed);
}

pub fn suppression_epoch() -> u64 {
    SUPPRESSION_EPOCH.load(Relaxed)
}

pub fn resume_ms() -> Option<u64> {
    let time = RESUMED.load(Relaxed);
    (time != 0).then_some(time)
}

pub fn suppressed() -> bool {
    MODAL.load(Relaxed) != 0 || (!is_visible() && activity() == Activity::Dispatch)
}

pub fn counts(chats: usize, working: usize, environments: usize) {
    COUNTS.store(
        (chats.min(0x1f_ffff) as u64) | ((working.min(0x1f_ffff) as u64) << 21) | ((environments.min(0x1f_ffff) as u64) << 42),
        Relaxed,
    );
}

pub fn last_counts() -> (u64, u64, u64) {
    let counts = COUNTS.load(Relaxed);
    (counts & 0x1f_ffff, (counts >> 21) & 0x1f_ffff, counts >> 42)
}

type Report = fn(&'static str, &'static str, u64);
static REPORT: OnceLock<Report> = OnceLock::new();

pub fn set_reporter(report: Report) {
    let _ = REPORT.set(report);
}

pub fn report(kind: &'static str, detail: &'static str, value: u64) {
    if let Some(report) = REPORT.get() {
        report(kind, detail, value);
    }
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether a rest taken on a thread of its own is ended by `wake`, well
    /// before the rest would have run out.
    fn ends_a_rest(wake: impl FnOnce()) -> bool {
        let (resting, rested) = std::sync::mpsc::channel();
        let watcher = std::thread::spawn(move || {
            let taken = rest();
            resting.send(taken).unwrap();
            let since = Instant::now();
            // A park may return for no reason.
            while taken && RESTING.load(SeqCst) && since.elapsed().as_secs() < 30 {
                std::thread::park_timeout(std::time::Duration::from_secs(30));
            }
            since.elapsed().as_secs() < 30
        });
        assert!(rested.recv().unwrap(), "there was nothing to watch");
        wake();
        watcher.join().unwrap()
    }

    #[test]
    fn a_watchdog_rests_only_over_a_hidden_idle_window_and_work_or_a_show_ends_it() {
        let _test = TEST_LOCK.lock().unwrap();
        start_ui();
        assert!(!rest(), "the window shows");
        visible(false);
        {
            let _working = doing(Activity::HostEvent);
            assert!(!rest(), "its thread is at work");
        }
        assert!(ends_a_rest(|| visible(true)), "the show");
        visible(false);
        assert!(ends_a_rest(|| drop(doing(Activity::HostEvent))), "work of a hidden window");
    }

    #[test]
    fn windows_modal_loops_file_dialogs_resume_and_hidden_idle_invalidate_probes() {
        let _test = TEST_LOCK.lock().unwrap();
        start_ui();
        assert!(!suppressed());
        let before_menu = suppression_epoch();
        modal(true);
        assert!(suppressed());
        modal(false);
        assert!(!suppressed());
        assert_ne!(before_menu, suppression_epoch());

        let before_dialog = suppression_epoch();
        {
            let _dialog = native_dialog();
            assert!(suppressed());
        }
        assert!(!suppressed());
        assert_ne!(before_dialog, suppression_epoch());

        let before_resume = suppression_epoch();
        resumed();
        assert!(resume_ms().is_some());
        assert_ne!(before_resume, suppression_epoch());

        visible(false);
        assert!(suppressed());
        {
            let _working = doing(Activity::HostEvent);
            assert!(!suppressed());
        }
        assert!(suppressed());
    }
}
