//! Where the window's thread spends its processor time, for the load bench
//! (load.rs): its own cycles (`QueryThreadCycleTime`, so what else the PC
//! runs does not count), each charged to the one part it is in. Marked from
//! root.rs (a frame begins), mod.rs and element.rs (the terminal's parts) and
//! the patched gpui_platform_windows' draw observer (upload, present, the frame's
//! end). Off, a mark is one thread-local read; the app's exe has none.

use std::cell::RefCell;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Part {
    /// Between frames: messages, wakes, timers.
    Outside,
    /// gpui's own of a frame, and the other views': layout, cached views
    /// replayed, the scene sorted.
    Gpui,
    /// The panes' `render`.
    Render,
    /// The Term's cells copied out under its lock.
    Copy,
    /// The copy made into quads and shaped glyphs.
    Build,
    /// Those painted into gpui's scene.
    Paint,
    /// The scene's buffers filled and its draw calls made.
    Upload,
    Present,
}

pub const PARTS: [(Part, &str); 8] = [
    (Part::Outside, "outside"),
    (Part::Gpui, "gpui"),
    (Part::Render, "render"),
    (Part::Copy, "copy"),
    (Part::Build, "build"),
    (Part::Paint, "paint"),
    (Part::Upload, "upload"),
    (Part::Present, "present"),
];

/// What was counted between `start` and `stop`.
#[derive(Clone, Default)]
pub struct Totals {
    pub cycles: [u64; PARTS.len()],
    /// Frames drawn anew, and presents, which a frame shown again as it was
    /// makes too.
    pub frames: u64,
    pub presents: u64,
    /// Panes rendered over all the frames.
    pub panes: u64,
    /// Key to the end of the present that shows its echo.
    pub keys_ms: Vec<f64>,
}

#[derive(Default)]
struct Recorder {
    on: bool,
    last: u64,
    stack: Vec<Part>,
    totals: Totals,
    /// Keys posted and not on screen yet: when, and the column their echo
    /// leaves the cursor in.
    keys: Vec<(Instant, usize)>,
    /// The focused pane's cursor as the frame being drawn has it.
    cursor: Option<usize>,
}

thread_local! {
    static RECORDER: RefCell<Recorder> = RefCell::default();
}

/// This thread's cycles so far; elsewhere than on Windows, wall time.
pub fn cycles() -> u64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::GetCurrentThread;
        use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
        let mut n = 0;
        // SAFETY: the calling thread's pseudo handle and an out-parameter of ours.
        let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut n) };
        n
    }
    #[cfg(not(windows))]
    {
        static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
    }
}

impl Recorder {
    fn charge(&mut self) {
        let now = cycles();
        let part = self.stack.last().copied().unwrap_or(Part::Outside);
        self.totals.cycles[part as usize] += now.saturating_sub(self.last);
        self.last = now;
    }
}

fn with(f: impl FnOnce(&mut Recorder)) {
    RECORDER.with(|r| {
        let mut r = r.borrow_mut();
        if r.on {
            r.charge();
            f(&mut r);
        }
    });
}

pub fn start() {
    RECORDER.with(|r| *r.borrow_mut() = Recorder { on: true, last: cycles(), ..Recorder::default() });
}

pub fn stop() -> Totals {
    with(|r| r.on = false);
    RECORDER.with(|r| std::mem::take(&mut r.borrow_mut().totals))
}

/// The window's root renders: a frame begins, and lasts until its present.
pub fn frame() {
    with(|r| {
        r.stack.clear();
        r.stack.push(Part::Gpui);
        r.totals.frames += 1;
        r.cursor = None;
    });
}

/// In `part` until the guard goes.
#[must_use]
pub fn part(part: Part) -> Guard {
    with(|r| {
        r.stack.push(part);
        r.totals.panes += u64::from(part == Part::Render);
    });
    Guard
}

pub struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        with(|r| {
            r.stack.pop();
        });
    }
}

/// The draw observer's word (`gpui_platform_windows::observe_draws`).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn drawing(present: bool, enter: bool) {
    with(|r| match (present, enter) {
        (false, true) => r.stack.push(Part::Upload),
        (true, true) => r.stack.push(Part::Present),
        (true, false) => {
            r.stack.pop();
            r.totals.presents += 1;
        }
        (false, false) => {
            r.stack.clear();
            if let Some(shown) = r.cursor.take()
                && let Some(last) = r.keys.iter().rposition(|(_, col)| *col == shown)
            {
                r.totals.keys_ms.extend(r.keys.drain(..=last).map(|(at, _)| at.elapsed().as_secs_f64() * 1000.0));
            }
        }
    });
}

/// A key goes to the window now; its echo leaves the cursor in column `col`.
pub fn key(col: usize) {
    with(|r| r.keys.push((Instant::now(), col)));
}

/// The frame being drawn shows the focused pane with its cursor in `col`.
pub fn cursor(col: Option<usize>) {
    with(|r| r.cursor = col);
}
