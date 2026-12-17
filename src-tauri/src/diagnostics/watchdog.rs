use super::{record, SLOW};
use luna_window::{diagnostics as ui, Mailbox};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::{self, Thread};
use std::time::Duration;

// Two samples per threshold give an onset while a multi-second stall is
// still in progress. There is only one probe waiting in the UI queue.
const TICK: Duration = Duration::from_millis(250);

pub(crate) struct Watch {
    stopped: Arc<AtomicBool>,
    thread: Option<Thread>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stopped.store(true, Relaxed);
        if let Some(thread) = &self.thread {
            thread.unpark();
        }
    }
}

struct Probe {
    posted: u64,
    epoch: u64,
    acknowledged: Arc<AtomicU64>,
    omitted: bool,
    began: Option<ui::Activity>,
}

impl Probe {
    fn inspect(
        &mut self,
        now: u64,
        acknowledged: u64,
        suppressed: bool,
        activity: ui::Activity,
    ) -> Option<(&'static str, ui::Activity, u64)> {
        if suppressed {
            self.omitted = true;
        }
        let waited = now.saturating_sub(self.posted);
        if let Some(began) = self.began {
            if acknowledged != 0 || self.omitted {
                self.began = None;
                let end = if acknowledged == 0 { now } else { acknowledged };
                return Some(("window-freeze-ended", began, end.saturating_sub(self.posted)));
            }
        } else if !self.omitted && waited >= SLOW.as_millis() as u64 {
            if acknowledged == 0 {
                self.began = Some(activity);
                return Some(("window-freeze-started", activity, waited));
            }
            let duration = acknowledged.saturating_sub(self.posted);
            if duration >= SLOW.as_millis() as u64 {
                return Some(("window-freeze-ended", activity, duration));
            }
        }
        None
    }
}

pub(crate) fn watch_window(mailbox: Mailbox) -> Watch {
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = stopped.clone();
    let thread = thread::Builder::new().name("luna-window-watchdog".into()).spawn(move || {
        let mut probe: Option<Probe> = None;
        let mut boot_gap = super::context::sleep_gap_ms();
        while !stop.load(Relaxed) {
            ui::keys::expire();
            let now = ui::elapsed_ms();
            let gap = super::context::sleep_gap_ms();
            if gap.saturating_sub(boot_gap) >= 100 {
                ui::resumed();
            }
            boot_gap = gap;
            if let Some(p) = &mut probe {
                let acknowledged = p.acknowledged.load(Relaxed);
                let suppressed = ui::suppressed() || ui::suppression_epoch() != p.epoch;
                if let Some((kind, activity, duration)) = p.inspect(now, acknowledged, suppressed, ui::activity()) {
                    record(kind, label(activity), duration);
                }
                if acknowledged != 0 {
                    probe = None;
                }
            }
            if probe.is_none() && !ui::suppressed() {
                let acknowledged = Arc::new(AtomicU64::new(0));
                let ack = acknowledged.clone();
                if !mailbox.run_on_ui(move || ack.store(ui::elapsed_ms().max(1), Relaxed)) {
                    break;
                }
                probe = Some(Probe { posted: now, epoch: ui::suppression_epoch(), acknowledged, omitted: false, began: None });
            }
            thread::park_timeout(TICK);
        }
    });
    Watch { stopped, thread: thread.ok().map(|j| j.thread().clone()) }
}

fn label(activity: ui::Activity) -> &'static str {
    use ui::Activity::*;
    match activity {
        Dispatch => "window-dispatch",
        RenderWindow => "render-window",
        RenderTerminal => "render-terminal",
        PaintTerminal => "paint-terminal",
        HostEvent => "host-event",
        DesktopAction => "desktop-action",
        SendCommand => "send-command",
        LinkLock => "link-lock",
        Clipboard => "clipboard",
        SaveState => "save-state",
        WindowShow => "show-window",
        NativeMessage => "native-message",
        Draw => "gpu-draw",
        Present => "gpu-present",
        TestFreeze => "test-freeze",
        TerminalLock => "terminal-grid-lock",
        ReadFile => "read-file",
        KeyDispatch => "dispatch-key",
        RenderBoard => "render-board",
        RenderSidebar => "render-sidebar",
        RenderSettings => "render-settings",
        RenderDialog => "render-dialog",
        CoreStateEvent => "host-event-core-state",
        StatusEvent => "host-event-status",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe() -> Probe {
        Probe { posted: 100, epoch: 0, acknowledged: Arc::new(AtomicU64::new(0)), omitted: false, began: None }
    }

    #[test]
    fn starts_before_recovery_and_uses_the_stalled_activity_on_recovery() {
        let mut probe = probe();
        assert_eq!(probe.inspect(599, 0, false, ui::Activity::Clipboard), None);
        assert_eq!(probe.inspect(600, 0, false, ui::Activity::Clipboard), Some(("window-freeze-started", ui::Activity::Clipboard, 500)));
        assert_eq!(probe.inspect(850, 0, false, ui::Activity::Clipboard), None);
        assert_eq!(probe.inspect(1100, 900, false, ui::Activity::Dispatch), Some(("window-freeze-ended", ui::Activity::Clipboard, 800)));
    }

    #[test]
    fn a_suppressed_probe_stays_suppressed_through_its_acknowledgment() {
        let mut probe = probe();
        assert_eq!(probe.inspect(600, 0, true, ui::Activity::Dispatch), None);
        assert_eq!(probe.inspect(1200, 1000, false, ui::Activity::Dispatch), None);
    }
}
