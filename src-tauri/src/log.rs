use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// In the data dir, with everything else of Luna's.
fn resolve_path() -> PathBuf {
    let dir = crate::paths::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir.join("luna.log")
}

static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
static ROLE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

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
    static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn stamp() -> String {
    jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S%.3f").to_string()
}

/// `message` with nothing in it that ends the line, or that a terminal the file
/// is read in would act on: part of it can be what a chat sent.
fn one_line(message: &str) -> String {
    let mut line = String::with_capacity(message.len());
    for c in message.replace("\r\n", "\n").chars() {
        match c {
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
pub fn write(level: &str, source: &str, message: &str) {
    let _ = write_checked(level, source, message);
}

/// Records a notice whose caller needs to know whether the append succeeded.
pub(crate) fn write_checked(level: &str, source: &str, message: &str) -> std::io::Result<()> {
    append(&stamp(), level, source, message)
}

pub(crate) fn write_at(at: jiff::Timestamp, level: &str, source: &str, message: &str) {
    let at = jiff::ZonedDateTime::new(at, jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M:%S%.3f").to_string();
    let _ = append(&at, level, source, message);
}

fn append(at: &str, level: &str, source: &str, message: &str) -> std::io::Result<()> {
    let p = path();
    let _guard = lock().lock().map_err(|_| std::io::Error::other("log lock is poisoned"))?;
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

    {
        let mut f = crate::secret::append_private(p)?;
        // One write for each line: appends from two processes interleave
        // between writes, never inside one.
        let mut put = |at: &str, level: &str, source: &str, message: &str| {
            let one_line = one_line(message);
            let source = match ROLE.get() {
                Some(role) => format!("{role}/{source}"),
                None => source.to_string(),
            };
            let line = format!("{} {} {:<5} [{}] {}\n", at, env!("CARGO_PKG_VERSION"), level, source, one_line);
            f.write_all(line.as_bytes())
        };
        put(at, level, source, message)?;
        // What was moved aside, this file included, said here and not as it
        // happened: the log's own file is opened the same way.
        for note in crate::secret::take_notes() {
            let _ = put(&stamp(), "WARN", "app", &note);
        }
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
        crate::lifecycle::note_panic(&text);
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
}
