//! The pane's way into its session: keys and pastes (`write_session`) and the
//! PTY's size (`resize_session`), sent on the window's thread in the order
//! they are made. Only while the session runs, as the page's `ptySender`
//! gates them: before its start answers, or after it exited, there is no
//! session to take them, and a write would come back as "no such session".
//! The size is kept meanwhile and sent once it runs. Input (keys, pastes,
//! the mouse, focus) waits on a gate of its own besides (`set_typing`): a
//! reattach takes none until the session's modes are parsed, while the
//! replies to queries in what it replays already go.
//!
//! A size the host refused to hand over (the core's line was full for a
//! moment) is not taken for sent: the pane is asked to try again
//! (`Io::new`'s `retry`), so a size is never left stuck at one the PTY never got.
//!
//! While a divider is dragged (`hold`), the size goes at most once every
//! `HELD_GAP`, a refused one tried again included, and the last one as the
//! divider is let go: every size makes the CLI paint its whole screen again
//! (0.19's sizing.ts did the same).

use crate::host::{Attachment, cmd};
use futures::channel::mpsc::UnboundedSender;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

/// How often a size goes at most while the pane's size is held.
pub const HELD_GAP: Duration = Duration::from_millis(80);
// A key's UTF-8 or escape sequence is small. A paste keeps the original
// zero request ID even if its encoded frame uses the entire wire budget.
const TRACE_KEY_MAX: usize = 16;

fn trace_route(data: &str, trace: Option<(u64, bool)>) -> Option<(u64, bool)> {
    trace.filter(|_| !data.is_empty() && data.len() <= TRACE_KEY_MAX)
}

/// A PTY's size: cells, and the grid in device pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
    pub width: u16,
    pub height: u16,
}

pub struct Io {
    host: RefCell<Attachment>,
    id: String,
    live: Cell<bool>,
    /// Input goes, while live (`set_typing`).
    typing: Cell<bool>,
    /// The size the pane last laid out at, and the last one the host took.
    size: Cell<Option<PtySize>>,
    sent: Cell<Option<PtySize>>,
    /// Generation and backlog end cleared by this attachment. A refused
    /// nudge leaves them for the next resize the host accepts.
    pending_reattach: Cell<Option<[u64; 2]>>,
    /// Told when a size was refused: the pane calls `flush_size` a moment later.
    retry: UnboundedSender<Option<u64>>,
    /// A divider is being dragged (`hold`), and when a size last went since.
    held: Cell<bool>,
    held_sent: Cell<Option<Instant>>,
}

impl Io {
    pub fn new(host: Attachment, id: String, retry: UnboundedSender<Option<u64>>) -> Io {
        Io {
            host: RefCell::new(host),
            id,
            live: Cell::new(false),
            typing: Cell::new(false),
            size: Cell::new(None),
            sent: Cell::new(None),
            pending_reattach: Cell::new(None),
            retry,
            held: Cell::new(false),
            held_sent: Cell::new(None),
        }
    }

    pub fn bind(&self, host: Attachment) {
        self.pending_reattach.set(None);
        *self.host.borrow_mut() = host;
    }

    pub fn relay(&self) -> Option<u64> {
        self.host.borrow().revision()
    }

    /// The session runs (or no longer does). Coming alive sends the size the
    /// pane is at, unless that was sent already; it takes no input until
    /// `set_typing`.
    pub fn set_live(&self, live: bool) {
        self.live.set(live);
        self.typing.set(false);
        if live {
            self.flush_size();
        } else {
            // A session started again is told its size afresh.
            self.sent.set(None);
            self.pending_reattach.set(None);
        }
    }

    /// The session, live, takes input (or no longer does): its modes, which
    /// keys and pastes are encoded by, are known.
    pub fn set_typing(&self, on: bool) {
        self.typing.set(on && self.live.get());
    }

    /// Whether input goes now: anything typed meanwhile is dropped, not
    /// encoded against modes not known yet.
    pub fn takes_input(&self) -> bool {
        self.live.get() && self.typing.get() && self.host.borrow().ensure_current().is_ok()
    }

    /// Input for the session: dropped while it takes none.
    pub fn write(&self, data: &str) -> bool {
        self.write_timed(data, None)
    }

    pub fn write_timed(&self, data: &str, trace: Option<(u64, bool)>) -> bool {
        self.takes_input() && self.write_as(data, false, None, trace, false)
    }

    pub fn write_undo(&self, trace: Option<(u64, bool)>) -> bool {
        // An older core can ignore the request. There are no fallback bytes
        // it could send as a key.
        self.takes_input() && self.write_as("", false, None, trace, true)
    }

    pub fn write_generation(&self, data: &str, generation: u64) -> bool {
        self.takes_input() && self.write_as(data, false, Some(generation), None, false)
    }

    /// A reply to the program's query (a size, a color, the device's
    /// attributes): sent with `reply`, so the core does not count it as a
    /// person typing (pty/control.rs `write_session`); while the session
    /// runs, input or not. The theme's report goes the same way. False when
    /// it was not sent.
    pub fn reply(&self, relay: Option<u64>, data: &str) -> bool {
        self.relay() == relay && self.write_as(data, true, None, None, false)
    }

    fn write_as(&self, data: &str, reply: bool, generation: Option<u64>, trace: Option<(u64, bool)>, undo: bool) -> bool {
        if !self.live.get() || (data.is_empty() && !undo) {
            return false;
        }
        let args = if undo {
            json!({ "id": self.id, "data": "", "undo": true })
        } else if reply {
            json!({ "id": self.id, "data": data, "reply": true })
        } else if let Some(generation) = generation {
            json!({ "id": self.id, "data": data, "generation": generation })
        } else {
            json!({ "id": self.id, "data": data })
        };
        let trace = if undo { trace } else { trace_route(data, trace) };
        let trace = trace.map_or(0, |(route, remote)| crate::diagnostics::keys::begin(route, remote));
        crate::diagnostics::keys::sending(trace, || match self.host.borrow().send(cmd::WRITE_SESSION, args) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("write_session: {e}");
                false
            }
        })
    }

    /// The pane laid out at `size` at `now` (the executor's clock): sent when
    /// it differs from the last sent, and while held, no sooner than
    /// `HELD_GAP` after the last.
    pub fn resize(&self, size: PtySize, now: Instant) {
        self.size.set(Some(size));
        if self.sent.get() != Some(size) {
            self.flush_due(now);
        }
    }

    /// A size the host refused, tried again at `now`: while held, as a new
    /// size is, no sooner than `HELD_GAP` after the last; one held back then
    /// goes with the next frame's or as the divider is let go.
    pub fn retry_size(&self, now: Instant) {
        self.flush_due(now);
    }

    fn flush_due(&self, now: Instant) {
        if self.held.get() {
            if self.held_sent.get().is_some_and(|at| now.duration_since(at) < HELD_GAP) {
                return;
            }
            self.held_sent.set(Some(now));
        }
        self.flush_size();
    }

    /// A divider is dragged (or let go of): letting go sends the size the
    /// pane is at now.
    pub fn hold(&self, on: bool) {
        if self.held.replace(on) && !on {
            self.held_sent.set(None);
            self.flush_size();
        }
    }

    pub fn size(&self) -> Option<PtySize> {
        self.size.get()
    }

    /// The size the pane is at, unless the host has it already.
    pub fn flush_size(&self) {
        let Some(size) = self.size.get() else { return };
        if self.live.get() && self.sent.get() != Some(size) {
            self.send_size(size, None);
        }
    }

    /// `size` sent as it is, whatever was sent before: the repaint nudge's
    /// row less and back.
    pub fn send_size(&self, size: PtySize, reattach: Option<[u64; 2]>) {
        if !self.live.get() || size.cols < 1 || size.rows < 1 {
            return;
        }
        let mut args = json!({
            "id": self.id,
            "cols": size.cols,
            "rows": size.rows,
            "pixelWidth": size.width,
            "pixelHeight": size.height,
        });
        if reattach.is_some() {
            self.pending_reattach.set(reattach);
        }
        if let Some(snapshot) = self.pending_reattach.get() {
            args["reattach"] = json!(snapshot);
        }
        match self.host.borrow().send(cmd::RESIZE_SESSION, args) {
            Ok(()) => {
                self.sent.set(Some(size));
                self.pending_reattach.set(None);
            }
            Err(e) => {
                log::warn!("resize_session: {e}");
                // Whatever went before, the host does not have this one.
                self.sent.set(None);
                if self.host.borrow().ensure_current().is_ok() {
                    let _ = self.retry.unbounded_send(self.relay());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::FakeHost;

    #[test]
    fn diagnostics_only_trace_short_keys_and_reuse_the_write_admission_checks() {
        use std::sync::atomic::Ordering::Relaxed;
        let _test = crate::diagnostics::TEST_LOCK.lock().unwrap();
        let host = FakeHost::new();
        let h: std::sync::Arc<dyn crate::host::Host> = host.clone();
        let (retry, _asked) = futures::channel::mpsc::unbounded();
        let io = Io::new(Attachment::capture(&h), "c".into(), retry);
        io.set_live(true);
        io.set_typing(true);
        assert_eq!(trace_route("x", Some((1, true))), Some((1, true)));
        assert_eq!(trace_route("x", None), None, "clipboard input has no route to trace");
        let paste = "a".repeat(8 * 1024 * 1024 - 100);
        assert_eq!(trace_route(&paste, Some((1, true))), None);
        let before = host.attachment_checks.load(Relaxed);
        assert!(io.write("x"));
        let plain = host.attachment_checks.load(Relaxed) - before;
        let before = host.attachment_checks.load(Relaxed);
        assert!(io.write_timed("x", Some((1, true))));
        assert_eq!(host.attachment_checks.load(Relaxed) - before, plain);
    }

    #[test]
    fn refused_reattach_goes_once_with_the_next_accepted_size_in_the_same_attachment() {
        let host = FakeHost::new();
        host.reconnect(1);
        let h: std::sync::Arc<dyn crate::host::Host> = host.clone();
        let (retry, _asked) = futures::channel::mpsc::unbounded();
        let io = Io::new(Attachment::capture(&h), "c".into(), retry);
        let full = PtySize { cols: 80, rows: 24, ..Default::default() };
        let short = PtySize { rows: 23, ..full };
        io.resize(full, Instant::now());
        io.set_live(true);
        let sent = || host.sends_of(cmd::RESIZE_SESSION).last().unwrap()["reattach"].clone();

        host.refuse(cmd::RESIZE_SESSION, 1);
        io.send_size(short, Some([7, 100]));
        io.retry_size(Instant::now());
        assert_eq!(sent(), json!([7, 100]));
        io.send_size(full, None);
        assert!(sent().is_null());

        host.refuse(cmd::RESIZE_SESSION, 2);
        io.send_size(short, Some([7, 200]));
        io.retry_size(Instant::now());
        io.send_size(full, None);
        assert_eq!(sent(), json!([7, 200]));

        host.refuse(cmd::RESIZE_SESSION, 1);
        io.send_size(short, Some([7, 300]));
        io.set_live(false);
        io.set_live(true);
        assert!(sent().is_null(), "a new generation on the same relay");

        host.refuse(cmd::RESIZE_SESSION, 1);
        io.send_size(short, Some([8, 400]));
        host.reconnect(2);
        io.bind(Attachment::capture(&h));
        io.retry_size(Instant::now());
        assert!(sent().is_null(), "a replacement relay");
    }

    /// While held, a size refused and tried again keeps to `HELD_GAP` as a
    /// new one does; let go, the pane's size goes at once.
    #[test]
    fn a_held_size_and_its_retry_go_at_most_once_a_gap() {
        let host = FakeHost::new();
        let (retry, mut asked) = futures::channel::mpsc::unbounded();
        let h: std::sync::Arc<dyn crate::host::Host> = host.clone();
        let io = Io::new(Attachment::capture(&h), "c".into(), retry);
        io.set_live(true);
        let sent = || host.sends_of(cmd::RESIZE_SESSION).iter().map(|a| a["cols"].as_u64().unwrap()).collect::<Vec<_>>();
        let size = |cols: u16| PtySize { cols, rows: 24, width: cols * 8, height: 24 * 16 };
        let t0 = Instant::now();
        io.hold(true);
        io.resize(size(80), t0);
        assert_eq!(sent(), [80]);
        io.resize(size(81), t0 + HELD_GAP / 2);
        assert_eq!(sent(), [80], "inside the gap");
        host.refuse(cmd::RESIZE_SESSION, 1);
        io.resize(size(82), t0 + HELD_GAP);
        assert!(asked.try_recv().is_ok(), "refused: a retry is asked for");
        io.retry_size(t0 + HELD_GAP + HELD_GAP / 2);
        assert_eq!(sent(), [80], "the retry keeps to the gap too");
        io.retry_size(t0 + HELD_GAP * 2);
        assert_eq!(sent(), [80, 82]);
        io.resize(size(83), t0 + HELD_GAP * 2);
        io.hold(false);
        assert_eq!(sent(), [80, 82, 83], "let go: the size it is at");
    }
}
