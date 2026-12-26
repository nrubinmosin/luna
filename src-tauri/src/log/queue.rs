//! The lines on their way to the log file, so that whoever writes one never
//! waits for the file: another process of this Luna may hold its lock, and
//! the drive it is on may not answer for seconds.
//!
//! One thread writes the queue out (`write_out`). A caller waits `PATIENCE`
//! at most for its line to be in the file, which is as good as at once while
//! the file answers: a line it wrote before a crash is then where a crash
//! cannot reach it. The first caller past that marks the file as `behind`,
//! and nobody waits for the file again until the queue is empty. What is
//! still in the queue when the process is killed goes with it.
//!
//! The queue is bounded (`Room`). A line there is no room for is dropped and
//! counted, as one the file refuses is, and a line of the log's own says how
//! many and between which times, once the file takes one again (`Lost`).

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// How long a caller waits for the file.
const PATIENCE: Duration = Duration::from_millis(10);
/// Lines written in one go.
const BATCH: usize = 64;

/// What the queue holds at most. INFO and DIAG lines are refused with a
/// quarter of it still free: a flood of them leaves room for what went wrong.
#[derive(Clone, Copy)]
pub(super) struct Room {
    pub(super) lines: usize,
    pub(super) bytes: usize,
}

pub(super) const ROOM: Room = Room { lines: 1024, bytes: 1 << 20 };

thread_local! {
    /// This is the queue's own thread: a line it logs (a panic in the append)
    /// is counted as refused, not queued, or each try at it could make the next.
    static OWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The lines that never got into the file, until a line there says so.
#[derive(Clone, Default)]
struct Lost {
    from: String,
    to: String,
    /// By level, for want of room.
    full: Vec<(String, u64)>,
    /// Refused by the file, and what it said last.
    refused: u64,
    why: String,
    /// The line saying so was refused as well: tried again with the next.
    tried: bool,
}

impl Lost {
    fn text(&self) -> String {
        let mut parts = Vec::new();
        if !self.full.is_empty() {
            let by_level: Vec<String> = self.full.iter().map(|(level, n)| format!("{n} {level}")).collect();
            parts.push(format!("{} dropped while the log file did not answer", by_level.join(", ")));
        }
        if self.refused != 0 {
            parts.push(format!("{} the log file refused ({})", self.refused, self.why));
        }
        format!("lines are missing from {} to {}: {}", self.from, self.to, parts.join("; "))
    }

    /// `later` counted in.
    fn and(mut self, later: Option<Lost>) -> Lost {
        let Some(later) = later else { return self };
        for (level, n) in later.full {
            self.count(&level, n);
        }
        self.refused += later.refused;
        if !later.why.is_empty() {
            self.why = later.why;
        }
        self.to = later.to;
        self
    }

    fn count(&mut self, level: &str, n: u64) {
        match self.full.iter_mut().find(|(l, _)| l == level) {
            Some((_, had)) => *had += n,
            None => self.full.push((level.to_owned(), n)),
        }
    }
}

#[derive(Default)]
struct State {
    /// The lines not in the file yet, whole and ending in a newline. The
    /// first is line number `written`, counted from the start.
    lines: VecDeque<Arc<str>>,
    bytes: usize,
    written: u64,
    /// The file did not take a line in time, and has not caught up since.
    behind: bool,
    lost: Option<Lost>,
    /// The `lost` whose line is being written now.
    saying: Option<Lost>,
}

impl State {
    fn end(&self) -> u64 {
        self.written + self.lines.len() as u64
    }

    fn lose(&mut self, at: &str) -> &mut Lost {
        let lost = self.lost.get_or_insert_with(|| Lost { from: at.to_owned(), ..Lost::default() });
        at.clone_into(&mut lost.to);
        lost.tried = false;
        lost
    }

    /// Nothing before `end` is left to try, a line on what was lost included.
    fn tried(&self, end: u64) -> bool {
        self.written >= end && self.saying.is_none() && self.lost.as_ref().is_none_or(|l| l.tried)
    }
}

pub(super) struct Queue {
    state: Mutex<State>,
    moved: Condvar,
    room: Room,
    /// `PATIENCE`, but for a test.
    patience: Duration,
}

impl Queue {
    pub(super) fn new(room: Room) -> Queue {
        Queue { state: Mutex::default(), moved: Condvar::new(), room, patience: PATIENCE }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'a>(&'a self, st: MutexGuard<'a, State>, within: Duration, done: impl Fn(&State) -> bool) -> MutexGuard<'a, State> {
        self.moved.wait_timeout_while(st, within, |s| !done(s)).unwrap_or_else(|e| e.into_inner()).0
    }

    /// Takes `line`, written at `at`, or counts it as lost where there is no
    /// room. Back once it is in the file, or once `PATIENCE` ran out.
    pub(super) fn offer(&self, at: &str, level: &str, line: String) {
        let mut st = self.lock();
        if OWN.get() {
            st.lose(at).refused += 1;
            return;
        }
        let share = |all: usize| if matches!(level, "INFO" | "DIAG") { all / 4 * 3 } else { all };
        if st.lines.len() >= share(self.room.lines) || st.bytes + line.len() > share(self.room.bytes) {
            st.lose(at).count(level, 1);
            self.moved.notify_all();
            return;
        }
        st.bytes += line.len();
        st.lines.push_back(line.into());
        let end = st.end();
        self.moved.notify_all();
        if !st.behind {
            st = self.wait(st, self.patience, |s| s.written >= end || s.behind);
            st.behind |= st.written < end;
        }
    }

    /// Before the process goes: waits, `within` at most, until every line so
    /// far was tried. Whether they are all in the file, with none missing.
    pub(super) fn flush(&self, within: Duration) -> bool {
        if OWN.get() {
            return false;
        }
        let st = self.lock();
        let end = st.end();
        let st = self.wait(st, within, |s| s.tried(end));
        st.tried(end) && st.lost.is_none()
    }

    /// The writer's thread, for the life of the process: every line into the
    /// file by `append`, which says how many it wrote where it fails. `now`
    /// is a line's time, `own` makes a line of the log's own of a text.
    pub(super) fn write_out(
        &self,
        mut append: impl FnMut(&[Arc<str>]) -> Result<(), (usize, io::Error)>,
        now: fn() -> String,
        own: fn(&str) -> String,
    ) {
        OWN.set(true);
        // A panic in it must not end the thread every later line needs.
        let mut append = |lines: &[Arc<str>]| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| append(lines))).unwrap_or_else(|why| {
                let why = why.downcast_ref::<String>().map(String::as_str).or(why.downcast_ref::<&str>().copied()).unwrap_or_default();
                Err((0, io::Error::other(format!("the append panicked: {why}"))))
            })
        };
        loop {
            let mut st = self.lock();
            st = self.moved.wait_while(st, |s| s.tried(s.end())).unwrap_or_else(|e| e.into_inner());
            if st.lines.is_empty() {
                let Some(lost) = st.lost.take() else { continue };
                st.saying = Some(lost.clone());
                drop(st);
                let said = append(&[own(&lost.text()).into()]);
                let mut st = self.lock();
                let lost = st.saying.take();
                if said.is_err() {
                    let again = lost.unwrap_or_default().and(st.lost.take());
                    st.lost = Some(Lost { tried: true, ..again });
                }
                self.moved.notify_all();
                continue;
            }
            let batch: Vec<Arc<str>> = st.lines.iter().take(BATCH).cloned().collect();
            drop(st);
            let refused = append(&batch).err();
            let at = now();
            let mut st = self.lock();
            if let Some((wrote, why)) = refused {
                let lost = st.lose(&at);
                lost.refused += (batch.len() - wrote.min(batch.len())) as u64;
                lost.why = why.to_string();
            } else if let Some(lost) = &mut st.lost {
                lost.tried = false;
            }
            for line in &batch {
                st.bytes -= line.len();
                st.lines.pop_front();
            }
            st.written += batch.len() as u64;
            st.behind &= !st.lines.is_empty();
            self.moved.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(20);

    /// A file as slow as the test wants: the append says it began, then waits
    /// to be let go on, one word a batch, or for good once the test hangs up.
    struct SlowFile {
        queue: Arc<Queue>,
        file: Arc<Mutex<Vec<String>>>,
        began: Receiver<()>,
        go: Sender<()>,
    }

    fn slow_file(room: Room) -> SlowFile {
        let queue = Arc::new(Queue::new(room));
        let file = Arc::new(Mutex::new(Vec::new()));
        let ((tell, began), (go, wait)) = (channel(), channel::<()>());
        let (q, f) = (Arc::clone(&queue), Arc::clone(&file));
        std::thread::spawn(move || {
            q.write_out(
                move |lines| {
                    let _ = tell.send(());
                    if wait.recv().is_err() {
                        std::thread::park();
                    }
                    f.lock().unwrap().extend(lines.iter().map(|l| l.trim_end().to_string()));
                    Ok(())
                },
                || "later".into(),
                own,
            )
        });
        SlowFile { queue, file, began, go }
    }

    fn own(text: &str) -> String {
        format!("WARN {text}\n")
    }

    fn quick(queue: &Queue, level: &str, line: &str) {
        let started = Instant::now();
        queue.offer("now", level, format!("{line}\n"));
        assert!(started.elapsed() < Duration::from_secs(2), "{line} waited {:?} for the file", started.elapsed());
    }

    /// A file that does not answer holds up nobody who writes a line, and has
    /// every line, in order, once it answers.
    #[test]
    fn a_file_that_does_not_answer_holds_up_no_caller() {
        let slow = slow_file(ROOM);
        quick(&slow.queue, "WARN", "0");
        slow.began.recv_timeout(LONG).unwrap();
        for n in 1..200 {
            quick(&slow.queue, "INFO", &n.to_string());
        }
        assert!(slow.file.lock().unwrap().is_empty(), "the file has not answered");
        for _ in 0..8 {
            slow.go.send(()).unwrap();
        }
        assert!(slow.queue.flush(LONG));
        assert_eq!(*slow.file.lock().unwrap(), (0..200).map(|n| n.to_string()).collect::<Vec<_>>());
    }

    /// A line is in a file that answers before its caller goes on, however
    /// slow within its patience: a crash right after has nothing to take.
    #[test]
    fn a_line_is_in_a_file_that_answers_before_its_caller_goes_on() {
        let queue = Arc::new(Queue { patience: LONG, ..Queue::new(ROOM) });
        let file: Arc<Mutex<Vec<String>>> = Arc::default();
        let (q, f) = (Arc::clone(&queue), Arc::clone(&file));
        std::thread::spawn(move || {
            q.write_out(
                move |lines| {
                    std::thread::sleep(Duration::from_millis(30));
                    f.lock().unwrap().extend(lines.iter().map(|l| l.trim_end().to_string()));
                    Ok(())
                },
                || "later".into(),
                own,
            )
        });
        for n in 0..5 {
            queue.offer("now", "ERROR", format!("{n}\n"));
            assert_eq!(file.lock().unwrap().len(), n + 1, "line {n} is not in the file yet");
        }
    }

    /// Full, the queue drops what comes next, INFO before what went wrong,
    /// and the file says how many of which.
    #[test]
    fn a_full_queue_drops_the_newest_and_the_log_says_how_many() {
        let slow = slow_file(Room { lines: 8, bytes: 1 << 20 });
        for n in 0..10 {
            quick(&slow.queue, "INFO", &format!("info {n}"));
        }
        for n in 0..5 {
            quick(&slow.queue, "WARN", &format!("warn {n}"));
        }
        for _ in 0..4 {
            slow.go.send(()).unwrap();
        }
        assert!(slow.queue.flush(LONG));
        let file = slow.file.lock().unwrap().clone();
        assert_eq!(
            file,
            [
                "info 0",
                "info 1",
                "info 2",
                "info 3",
                "info 4",
                "info 5",
                "warn 0",
                "warn 1",
                "WARN lines are missing from now to now: 4 INFO, 3 WARN dropped while the log file did not answer",
            ]
        );
    }

    /// The bytes are bounded as the lines are.
    #[test]
    fn the_bytes_are_bounded_too() {
        let slow = slow_file(Room { lines: 100, bytes: 100 });
        quick(&slow.queue, "WARN", &"x".repeat(80));
        quick(&slow.queue, "WARN", "there is no room for this one");
        let st = slow.queue.lock();
        assert_eq!((st.lines.len(), st.lost.as_ref().unwrap().full.clone()), (1, vec![("WARN".to_string(), 1)]));
    }

    /// A flush of a file that does not answer is over in its time, and of one
    /// that does, once the lines are there.
    #[test]
    fn a_flush_waits_no_longer_than_it_is_given() {
        let slow = slow_file(ROOM);
        quick(&slow.queue, "INFO", "exiting");
        let started = Instant::now();
        assert!(!slow.queue.flush(Duration::from_millis(50)));
        assert!(started.elapsed() < LONG / 2, "{:?}", started.elapsed());
        slow.go.send(()).unwrap();
        assert!(slow.queue.flush(LONG));
        assert_eq!(*slow.file.lock().unwrap(), ["exiting"]);
    }

    /// What the file refuses is no success of a flush, and the next line it
    /// takes is followed by one that says how many are missing. A panic in the
    /// append is counted with them, what the hook says of it as well: it ends
    /// nothing, and makes no line of its own that could panic again.
    #[test]
    fn refused_lines_are_counted_and_a_panic_does_not_end_the_writer() {
        let queue = Arc::new(Queue::new(ROOM));
        let file: Arc<Mutex<Vec<String>>> = Arc::default();
        let calls = Arc::new(Mutex::new(0));
        let (q, f, c) = (Arc::clone(&queue), Arc::clone(&file), Arc::clone(&calls));
        std::thread::spawn(move || {
            let hook = Arc::clone(&q);
            q.write_out(
                move |lines| {
                    *c.lock().unwrap() += 1;
                    match lines[0].trim_end() {
                        "taken" => {}
                        "panics" => {
                            // As the panic hook has it, on this thread.
                            hook.offer("later", "ERROR", "a panic\n".into());
                            hook.flush(LONG);
                            std::panic::resume_unwind(Box::new("in the append"))
                        }
                        _ if f.lock().unwrap().is_empty() => return Err((0, io::Error::other("the disk is full"))),
                        _ => {}
                    }
                    f.lock().unwrap().extend(lines.iter().map(|l| l.trim_end().to_string()));
                    Ok(())
                },
                || "later".into(),
                own,
            )
        });
        for (line, tries) in [("refused", 2), ("panics", 4)] {
            queue.offer("now", "WARN", format!("{line}\n"));
            assert!(!queue.flush(LONG), "{line}: it is not in the file");
            assert_eq!(*calls.lock().unwrap(), tries, "the line, and once the one saying it is missing");
        }
        queue.offer("now", "WARN", "taken\n".into());
        assert!(queue.flush(LONG));
        assert_eq!(
            *file.lock().unwrap(),
            ["taken", "WARN lines are missing from later to later: 3 the log file refused (the append panicked: in the append)"]
        );
    }
}
