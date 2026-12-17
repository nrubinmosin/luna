//! Payload-free activity markers shared with the host's watchdog.

pub mod keys;

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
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
        ][index]
    }
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static MODAL: AtomicU32 = AtomicU32::new(0);
static SUPPRESSION_EPOCH: AtomicU64 = AtomicU64::new(0);
static RESUMED: AtomicU64 = AtomicU64::new(0);
static VISIBLE: AtomicBool = AtomicBool::new(false);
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
    gpui_windows::observe_draws(|present, enter| {
        let slot = if present { &PRESENT } else { &DRAW };
        if enter {
            slot.set(Some(doing(if present { Activity::Present } else { Activity::Draw })));
        } else {
            slot.take();
        }
    });
}

pub fn elapsed_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub fn activity() -> Activity {
    Activity::from_index(CURRENT.load(Relaxed))
}

pub struct Breadcrumb(Option<usize>);

pub fn doing(activity: Activity) -> Breadcrumb {
    Breadcrumb(UI.get().then(|| CURRENT.swap(activity as usize, Relaxed)))
}

impl Drop for Breadcrumb {
    fn drop(&mut self) {
        if let Some(previous) = self.0 {
            CURRENT.store(previous, Relaxed);
        }
    }
}

pub fn visible(visible: bool) {
    VISIBLE.store(visible, Relaxed);
    if !visible {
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
mod tests {
    use super::*;

    #[test]
    fn windows_modal_loops_file_dialogs_resume_and_hidden_idle_invalidate_probes() {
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
