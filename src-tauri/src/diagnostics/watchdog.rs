use super::{freeze_record, SLOW};
use luna_window::{diagnostics as ui, Mailbox};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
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
        ui::keys::finish_window();
        if let Some(thread) = &self.thread {
            thread.unpark();
        }
    }
}

#[derive(Clone, Copy)]
struct ProbeAge {
    posted: u64,
    replied: Option<u64>,
    work: (ui::Activity, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Finding {
    kind: &'static str,
    activity: ui::Activity,
    duration: u64,
    tasks: Option<u64>,
}

#[derive(Default)]
struct WatchState {
    freeze: Option<(u64, ui::Activity, bool)>,
    epoch: u64,
    resumed_at: u64,
}

impl WatchState {
    fn inspect(
        &mut self,
        now: u64,
        last_round: u64,
        probe: Option<ProbeAge>,
        (epoch, suppressed): (u64, bool),
        activity: ui::Activity,
        longest: Option<(ui::Activity, u64)>,
    ) -> Option<Finding> {
        let changed = self.epoch != epoch;
        self.epoch = epoch;
        if changed || suppressed {
            self.freeze = None;
            self.resumed_at = now;
            return None;
        }
        let last_round = last_round.max(self.resumed_at);
        let probe = probe.filter(|probe| probe.posted >= self.resumed_at);
        if let Some((start, stalled, busy)) = self.freeze {
            if busy {
                let probe = probe?;
                let end = probe.replied?;
                self.freeze = None;
                return Some(Finding {
                    kind: "window-freeze-ended",
                    activity: probe.work.0,
                    duration: end.saturating_sub(start),
                    tasks: Some(probe.work.1),
                });
            }
            if last_round > start {
                self.freeze = None;
                let duration = longest.filter(|(activity, _)| *activity == stalled).map_or(last_round - start, |(_, took)| took);
                return Some(Finding { kind: "window-freeze-ended", activity: stalled, duration, tasks: None });
            }
            return None;
        }
        if let Some((activity, duration)) = longest {
            return Some(Finding { kind: "window-freeze-ended", activity, duration, tasks: None });
        }
        let threshold = SLOW.as_millis() as u64;
        let probe = probe?;
        if probe.replied.is_none() && last_round != 0 && activity != ui::Activity::Dispatch && now.saturating_sub(last_round) >= threshold {
            self.freeze = Some((last_round, activity, false));
            return Some(Finding { kind: "window-freeze-started", activity, duration: now - last_round, tasks: None });
        }
        let duration = probe.replied.unwrap_or(now).saturating_sub(probe.posted);
        if duration < threshold {
            return None;
        }
        let kind = if probe.replied.is_none() {
            self.freeze = Some((probe.posted, probe.work.0, true));
            "window-freeze-started"
        } else {
            "window-freeze-ended"
        };
        let (activity, tasks) = if probe.work.1 == 0 { (activity, None) } else { (probe.work.0, Some(probe.work.1)) };
        Some(Finding { kind, activity, duration, tasks })
    }
}

type Reply = OnceLock<(u64, ui::WorkTotals)>;

struct Probe {
    posted: u64,
    epoch: u64,
    work: ui::WorkTotals,
    reply: Arc<Reply>,
}

pub(crate) fn watch_window(mailbox: Mailbox) -> Watch {
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = stopped.clone();
    let thread = thread::Builder::new().name("luna-window-watchdog".into()).spawn(move || {
        let mut probe: Option<Probe> = None;
        let mut state = WatchState::default();
        let mut boot_gap = super::context::sleep_gap_ms();
        while !stop.load(Relaxed) {
            ui::keys::expire();
            super::context::cpu_tick();
            let gap = super::context::sleep_gap_ms();
            if gap.saturating_sub(boot_gap) >= 100 {
                ui::resumed();
            }
            boot_gap = gap;
            let epoch = ui::suppression_epoch();
            let suppressed = ui::suppressed();
            let reply = probe.as_ref().and_then(|probe| probe.reply.get()).copied();
            let age = probe.as_ref().filter(|probe| probe.epoch == epoch).map(|probe| {
                let work = reply.map_or_else(ui::work_totals, |(_, work)| work).since(probe.work);
                ProbeAge { posted: probe.posted, replied: reply.map(|(at, _)| at), work }
            });
            if let Some(finding) =
                state.inspect(ui::elapsed_ms(), ui::last_round(), age, (epoch, suppressed), ui::activity(), ui::longest_since_tick())
            {
                freeze_record(finding.kind, label(finding.activity), finding.duration, finding.tasks);
            }
            if reply.is_some() {
                probe = None;
            }
            if !suppressed && probe.is_none() {
                let reply = Arc::new(Reply::new());
                let ack = reply.clone();
                ui::probe_active(true);
                probe = Some(Probe { posted: ui::elapsed_ms(), epoch, work: ui::work_totals(), reply });
                if !mailbox.run_on_ui(move || {
                    ui::probe_active(false);
                    let work = ui::work_totals();
                    let _ = ack.set((ui::came_round(), work));
                }) {
                    break;
                }
            }
            thread::park_timeout(TICK);
        }
        ui::probe_active(false);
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
        TestBusy => "test-busy",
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
    use ui::Activity::{Clipboard, Dispatch, StatusEvent};

    fn probe(posted: u64, replied: Option<u64>, work: (ui::Activity, u64)) -> Option<ProbeAge> {
        Some(ProbeAge { posted, replied, work })
    }

    #[test]
    fn starts_at_last_round_and_keeps_stalled_activity_on_recovery() {
        let mut state = WatchState::default();
        let pending = probe(200, None, (Dispatch, 0));
        assert_eq!(state.inspect(599, 100, pending, (0, false), Clipboard, None), None);
        assert_eq!(
            state.inspect(600, 100, pending, (0, false), Clipboard, None),
            Some(Finding { kind: "window-freeze-started", activity: Clipboard, duration: 500, tasks: None })
        );
        assert_eq!(state.inspect(850, 100, pending, (0, false), Clipboard, None), None);
        assert_eq!(
            state.inspect(1100, 900, probe(200, Some(905), (Clipboard, 1)), (0, false), Dispatch, Some((Clipboard, 800))),
            Some(Finding { kind: "window-freeze-ended", activity: Clipboard, duration: 800, tasks: None })
        );
    }

    #[test]
    fn fresh_breadcrumbs_cannot_hide_a_busy_window_or_inflate_a_short_probe() {
        let mut state = WatchState::default();
        assert_eq!(state.inspect(850, 830, probe(500, Some(750), (StatusEvent, 2)), (0, false), Dispatch, None), None);
        assert_eq!(state.inspect(1499, 1400, probe(1000, None, (StatusEvent, 4)), (0, false), StatusEvent, None), None);
        assert_eq!(
            state.inspect(1500, 1499, probe(1000, None, (StatusEvent, 5)), (0, false), StatusEvent, None),
            Some(Finding { kind: "window-freeze-started", activity: StatusEvent, duration: 500, tasks: Some(5) })
        );
        assert_eq!(
            state.inspect(7100, 7095, probe(1000, Some(7000), (StatusEvent, 60)), (0, false), Dispatch, None),
            Some(Finding { kind: "window-freeze-ended", activity: StatusEvent, duration: 6000, tasks: Some(60) })
        );
    }

    #[test]
    fn a_completed_block_uses_the_window_activity_not_the_current_one() {
        let mut state = WatchState::default();
        assert_eq!(
            state.inspect(750, 740, None, (0, false), Dispatch, Some((Clipboard, 505))),
            Some(Finding { kind: "window-freeze-ended", activity: Clipboard, duration: 505, tasks: None })
        );
    }

    #[test]
    fn suppression_discards_a_probe_crossing_the_modal_or_resume_boundary() {
        let mut state = WatchState::default();
        let pending = probe(200, None, (Dispatch, 0));
        assert_eq!(state.inspect(600, 100, pending, (1, true), Dispatch, None), None);
        assert_eq!(state.inspect(1200, 1000, pending, (2, false), Dispatch, Some((Clipboard, 900))), None);
        assert_eq!(state.inspect(1300, 1000, pending, (2, false), Dispatch, None), None);
    }
}
