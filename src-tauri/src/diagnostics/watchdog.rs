use super::{record, SLOW};
use luna_window::{diagnostics as ui, Mailbox};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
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

#[derive(Default)]
struct WatchState {
    freeze: Option<(u64, ui::Activity)>,
    epoch: u64,
    resumed_at: u64,
}

impl WatchState {
    fn inspect(
        &mut self,
        now: u64,
        last_round: u64,
        waiting: bool,
        (epoch, suppressed): (u64, bool),
        activity: ui::Activity,
        longest: Option<(ui::Activity, u64)>,
    ) -> Option<(&'static str, ui::Activity, u64)> {
        let changed = self.epoch != epoch;
        self.epoch = epoch;
        if changed || suppressed {
            self.freeze = None;
            self.resumed_at = now;
            return None;
        }
        let last_round = last_round.max(self.resumed_at);
        if let Some((start, stalled)) = self.freeze {
            if last_round > start {
                self.freeze = None;
                let duration = longest.filter(|(activity, _)| *activity == stalled).map_or(last_round - start, |(_, took)| took);
                return Some(("window-freeze-ended", stalled, duration));
            }
            return None;
        }
        if let Some((finished, took)) = longest {
            return Some(("window-freeze-ended", finished, took));
        }
        let waited = now.saturating_sub(last_round);
        if last_round != 0 && waiting && waited >= SLOW.as_millis() as u64 {
            self.freeze = Some((last_round, activity));
            return Some(("window-freeze-started", activity, waited));
        }
        None
    }
}

pub(crate) fn watch_window(mailbox: Mailbox) -> Watch {
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = stopped.clone();
    let thread = thread::Builder::new().name("luna-window-watchdog".into()).spawn(move || {
        let waiting = Arc::new(AtomicBool::new(false));
        let mut state = WatchState::default();
        let mut boot_gap = super::context::sleep_gap_ms();
        while !stop.load(Relaxed) {
            ui::keys::expire();
            super::context::cpu_tick();
            let now = ui::elapsed_ms();
            let gap = super::context::sleep_gap_ms();
            if gap.saturating_sub(boot_gap) >= 100 {
                ui::resumed();
            }
            boot_gap = gap;
            let suppressed = ui::suppressed();
            if let Some((kind, activity, duration)) = state.inspect(
                now,
                ui::last_round(),
                waiting.load(Relaxed),
                (ui::suppression_epoch(), suppressed),
                ui::activity(),
                ui::longest_since_tick(),
            ) {
                record(kind, label(activity), duration);
            }
            if !suppressed && !waiting.swap(true, Relaxed) {
                let waiting = waiting.clone();
                if !mailbox.run_on_ui(move || {
                    ui::came_round();
                    waiting.store(false, Relaxed);
                }) {
                    break;
                }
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
    use ui::Activity::{Clipboard, Dispatch};

    #[test]
    fn starts_at_last_round_and_keeps_stalled_activity_on_recovery() {
        let mut state = WatchState::default();
        assert_eq!(state.inspect(599, 100, true, (0, false), Clipboard, None), None);
        assert_eq!(state.inspect(600, 100, true, (0, false), Clipboard, None), Some(("window-freeze-started", Clipboard, 500)));
        assert_eq!(state.inspect(850, 100, true, (0, false), Clipboard, None), None);
        assert_eq!(
            state.inspect(1100, 900, false, (0, false), Dispatch, Some((Clipboard, 800))),
            Some(("window-freeze-ended", Clipboard, 800))
        );
    }

    #[test]
    fn a_completed_block_uses_the_window_activity_not_the_current_one() {
        let mut state = WatchState::default();
        assert_eq!(
            state.inspect(750, 740, false, (0, false), Dispatch, Some((Clipboard, 505))),
            Some(("window-freeze-ended", Clipboard, 505))
        );
    }

    #[test]
    fn suppression_discards_a_probe_crossing_the_modal_or_resume_boundary() {
        let mut state = WatchState::default();
        assert_eq!(state.inspect(600, 100, true, (1, true), Dispatch, None), None);
        assert_eq!(state.inspect(1200, 1000, false, (2, false), Dispatch, Some((Clipboard, 900))), None);
    }
}
