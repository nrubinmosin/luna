use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

mod queue;

use queue::Queue;

const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// A message past this is cut, and says so: part of it can be what a CLI or
/// a file gave, of any length.
const MAX_MESSAGE: usize = 16 * 1024;

/// In the data dir, with everything else of Luna's.
fn resolve_path() -> PathBuf {
    let dir = crate::paths::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir.join("luna.log")
}

static PATH: OnceLock<PathBuf> = OnceLock::new();
static ROLE: OnceLock<&'static str> = OnceLock::new();

pub fn path() -> &'static PathBuf {
    PATH.get_or_init(resolve_path)
}

/// For a process that runs from somewhere other than the app's own folder —
/// the core from its copy, the exit watcher — and writes to the app's log all
/// the same. Before the first line, or it has no effect.
pub fn set_path(p: PathBuf) {
    let _ = PATH.set(p);
}

/// Tags every line this process writes, so two processes sharing the file
/// can be told apart: `[core/pty]` against the window's `[pty]`.
pub fn set_role(role: &'static str) {
    let _ = ROLE.set(role);
}

fn lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn stamp() -> String {
    jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

/// `message` with nothing in it that ends the line, or that a terminal the file
/// is read in would act on: part of it can be what a chat sent.
fn one_line(message: &str) -> String {
    let mut line = String::with_capacity(message.len().min(MAX_MESSAGE));
    let mut chars = message.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if line.len() >= MAX_MESSAGE {
            line.push_str(&format!(" … [cut here: {} bytes more]", message.len() - at));
            break;
        }
        match c {
            '\r' if chars.peek().is_some_and(|(_, next)| *next == '\n') => {}
            '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => line.push_str(" ⏎ "),
            '\t' => line.push(c),
            c if c.is_control() => line.extend(c.escape_default()),
            c => line.push(c),
        }
    }
    line
}

/// Appends one line. Never returns an error: logging must not be able to break
/// the thing it is logging. The file exists for post-mortems, so INFO goes in
/// too: a session's start, exit and deletion, each MCP call, the awake hold —
/// what a night is read back from once the sessions involved are gone. It is
/// events, never chatter on a timer and never what is said in a chat, so the
/// two generations hold weeks. Every line carries the version that wrote it:
/// the file outlives updates, and a warning means little without knowing
/// which build it came from.
///
/// In the window and the core the line goes through the queue (`start_queue`),
/// so that no caller waits for the file longer than a moment. Any other
/// process of Luna's writes it here and now.
pub fn write(level: &str, source: &str, message: &str) {
    put(&stamp(), level, source, message);
}

pub(crate) fn write_at(at: jiff::Timestamp, level: &str, source: &str, message: &str) {
    let at = jiff::ZonedDateTime::new(at, jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M:%S%.3f").to_string();
    put(&at, level, source, message);
}

fn put(at: &str, level: &str, source: &str, message: &str) {
    let line = line(at, level, source, message);
    match QUEUE.get() {
        Some(queue) => queue.offer(at, level, line),
        None => drop(append(&[line])),
    }
}

/// Records a notice whose caller needs to know whether the append succeeded,
/// so it is made here and not queued: the settings' alone, which are about to
/// be written to the same folder.
pub(crate) fn write_checked(level: &str, source: &str, message: &str) -> std::io::Result<()> {
    append(&[line(&stamp(), level, source, message)]).map_err(|(_, e)| e)
}

static QUEUE: OnceLock<Queue> = OnceLock::new();

/// From here on this process's lines go through a queue and a thread of its
/// own (queue.rs). For the window and the core, before their first line: they
/// have threads that must not wait for the file. Without the thread, lines are
/// written by their callers as before.
pub fn start_queue() {
    let (ready, wait) = std::sync::mpsc::channel::<()>();
    let started = std::thread::Builder::new().name("luna-log".into()).spawn(move || {
        let _ = wait.recv();
        if let Some(queue) = QUEUE.get() {
            queue.write_out(append, stamp, |text| line(&stamp(), "WARN", "log", text));
        }
    });
    if started.is_ok() {
        let _ = QUEUE.set(Queue::new(queue::ROOM));
    }
    drop(ready);
}

/// Waits until every line written so far was tried, for as long as a way out
/// has left for it (`lifecycle::deadline`). Every way out of the window and
/// the core passes here: `lifecycle::end_process`, the end of `run`
/// (`Flushed`), and where the process may be ended before either.
pub fn flush() {
    flush_until(crate::lifecycle::deadline());
}

fn flush_until(until: Instant) {
    if let Some(queue) = QUEUE.get() {
        queue.flush(crate::lifecycle::left(until));
    }
}

/// Flushes the log as it is dropped. As a panic unwinds, its hook has.
pub struct Flushed;

impl Drop for Flushed {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            flush();
        }
    }
}

fn line(at: &str, level: &str, source: &str, message: &str) -> String {
    let source = match ROLE.get() {
        Some(role) => format!("{role}/{source}"),
        None => source.to_string(),
    };
    format!("{} {} {:<5} [{}] {}\n", at, env!("CARGO_PKG_VERSION"), level, source, one_line(message))
}

/// Writes `lines`, each made by `line`. Where it fails, how many are written.
fn append(lines: &[impl AsRef<str>]) -> Result<(), (usize, std::io::Error)> {
    let p = path();
    let _guard = lock().lock().unwrap_or_else(|e| e.into_inner());
    // Other processes of this Luna (its exit watcher) write here too: the
    // rotation and the append happen under a lock file, so no line is lost to
    // a rename in the middle of it.
    // Each file made private as it is made, and one there that is not this
    // user's alone moved aside (`secret::open_private`): the data dir's pass
    // at start covers only what is there by then, and a luna.log put in its
    // place after a rotation would have every later line.
    let file_lock = crate::secret::open_private(&p.with_extension("log.lock"));
    let _file_guard = file_lock.as_ref().ok().filter(|f| f.lock().is_ok());

    // Keep one generation around so a long session cannot fill the disk.
    if std::fs::metadata(p).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(p, p.with_extension("log.1"));
    }

    let mut f = crate::secret::append_private(p).map_err(|e| (0, e))?;
    append_whole(&mut f, cut_short(p), lines)?;
    // What was moved aside, this file included, said here and not as it
    // happened: the log's own file is opened the same way.
    for note in crate::secret::take_notes() {
        let _ = f.write_all(line(&stamp(), "WARN", "app", &note).as_bytes());
    }
    Ok(())
}

/// Whether the file at `p` ends in a piece of a line: an append that failed
/// part way (a full disk), or a process ended in the middle of one. This
/// process's or another's, so it is read off the file and not remembered. The
/// handle the log is appended through cannot read.
fn cut_short(p: &Path) -> bool {
    let last = || -> std::io::Result<u8> {
        let mut f = std::fs::File::open(p)?;
        f.seek(SeekFrom::End(-1))?;
        let mut byte = [0];
        f.read_exact(&mut byte)?;
        Ok(byte[0])
    };
    // An empty file has no last byte.
    last().is_ok_and(|byte| byte != b'\n')
}

/// Writes `lines` to `f`, on a line of their own where it is `cut` short. One
/// write for each: appends from two processes interleave between writes, never
/// inside one. Where it fails, how many are in it whole.
fn append_whole(f: &mut impl Write, cut: bool, lines: &[impl AsRef<str>]) -> Result<(), (usize, std::io::Error)> {
    if cut {
        f.write_all(b"\n").map_err(|e| (0, e))?;
    }
    for (n, line) in lines.iter().enumerate() {
        f.write_all(line.as_ref().as_bytes()).map_err(|e| (n, e))?;
    }
    Ok(())
}

/// The line that opens every run, so a restart — and an update with it — is
/// plain in the file. Written whatever the level filter says.
pub fn start(message: &str) {
    write("START", "app", message);
}

pub fn info(source: &str, message: &str) {
    write("INFO", source, message);
}

pub fn warn(source: &str, message: &str) {
    write("WARN", source, message);
}

pub fn error(source: &str, message: &str) {
    write("ERROR", source, message);
}

/// A panic in a worker thread would otherwise vanish silently.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let where_ = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_else(|| "unknown".into());
        let text = format!("{info} at {where_}");
        error("panic", &text);
        // The process may end here (an abort, the main thread's panic).
        let until = crate::lifecycle::deadline();
        flush_until(until);
        crate::lifecycle::note_panic(&text, until);
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_stays_on_its_line_and_moves_no_cursor() {
        assert_eq!(one_line("a\nb\r\nc\rd\u{2028}e"), "a ⏎ b ⏎ c ⏎ d ⏎ e");
        assert_eq!(one_line("x\u{1b}[2Ky\u{8}\u{9b}\tz"), "x\\u{1b}[2Ky\\u{8}\\u{9b}\tz");
        assert_eq!(one_line("café → [\"b\"]"), "café → [\"b\"]");
    }

    /// An append that fails part way leaves a piece of its line, counted with
    /// those not written, and the next line starts on one of its own.
    #[test]
    fn a_line_after_a_piece_of_one_is_on_its_own() {
        /// A disk with room for so many bytes more.
        struct Disk(std::fs::File, usize);
        impl Write for Disk {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                let n = self.0.write(&bytes[..bytes.len().min(self.1)])?;
                self.1 -= n;
                Ok(n)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("luna.log");
        let put = |room, lines: &[&str]| {
            let file = std::fs::File::options().create(true).append(true).open(&path).unwrap();
            append_whole(&mut Disk(file, room), cut_short(&path), lines).map_err(|(whole, _)| whole)
        };
        assert_eq!(put(6, &["one\n", "two\n", "three\n"]), Err(1));
        assert_eq!(put(0, &["four\n"]), Err(0), "no room for the end of the piece");
        assert_eq!(put(100, &["five\n", "six\n"]), Ok(()));
        assert_eq!(put(100, &["seven\n"]), Ok(()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntw\nfive\nsix\nseven\n");
    }

    /// However long a message is, its line is bounded and says what is not in
    /// it, escapes that make it longer counted in.
    #[test]
    fn a_message_too_long_is_cut_and_says_so() {
        let whole = "é".repeat(MAX_MESSAGE / 2);
        assert_eq!(one_line(&whole), whole);
        let cut = one_line(&"é".repeat(1 << 20));
        assert!(cut.ends_with(&format!("é … [cut here: {} bytes more]", (2 << 20) - MAX_MESSAGE)), "{}", cut.len());
        assert!(cut.len() < MAX_MESSAGE + 64);
        assert!(one_line(&"\u{1b}".repeat(1 << 20)).len() < MAX_MESSAGE + 64);
    }
}
