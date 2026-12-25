//! A text file of this environment, for the viewer of the window on it.
//!
//! The viewer's own reader does the work (native/files.rs), so the limits are
//! those of This PC: a regular file reached through no link, on a local
//! filesystem, text only, 2 MiB. Any file the core's user may read is read,
//! which is what the environment's chats can read already.

use crate::boundary::AbsPath;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Mutex;

pub(super) const NEEDS_GUEST_UI: &str = "Reading an environment's files requires an environment window connection";
const BUSY: &str = "The environment is still reading other files. Try again in a moment.";
const STILL: &str = "The environment is still reading this file. Try again in a moment.";
/// Each call has a thread of its own, and one on a filesystem that stopped
/// answering keeps it.
const AT_ONCE: usize = 4;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    path: AbsPath,
}

fn asked(args: Value) -> Result<String, String> {
    let Args { path } = super::parse(args)?;
    crate::core_volume::root().ok_or("An environment's files are only read in a Docker environment")?;
    Ok(path.into())
}

pub(super) fn read(args: Value) -> Result<Value, String> {
    READING.text(&asked(args)?)
}

pub(super) fn modified(args: Value) -> Result<Value, String> {
    READING.time(&asked(args)?)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask {
    Text,
    Time,
}

/// The calls under way. A file is asked for its text once at a time, and for
/// its time once: the window gives up on a file that does not answer and asks
/// again, and each of those would leave one more thread behind.
struct Reading(Mutex<Vec<(Ask, String)>>);

static READING: Reading = Reading(Mutex::new(Vec::new()));

impl Reading {
    fn text(&self, path: &str) -> Result<Value, String> {
        let _slot = self.slot(Ask::Text, path)?;
        fitting(crate::native::files::read_contents(path)?)
    }

    fn time(&self, path: &str) -> Result<Value, String> {
        let _slot = self.slot(Ask::Time, path)?;
        Ok(crate::native::files::modified(path).into())
    }

    fn slot<'a>(&'a self, ask: Ask, path: &'a str) -> Result<Slot<'a>, String> {
        let mut taken = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if taken.iter().any(|(a, p)| *a == ask && p == path) {
            return Err(STILL.into());
        }
        if taken.len() >= AT_ONCE {
            return Err(BUSY.into());
        }
        taken.push((ask, path.to_owned()));
        Ok(Slot { reading: self, ask, path })
    }
}

struct Slot<'a> {
    reading: &'a Reading,
    ask: Ask,
    path: &'a str,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.reading.0.lock().unwrap_or_else(|e| e.into_inner()).retain(|(ask, path)| (*ask, path.as_str()) != (self.ask, self.path));
    }
}

/// Text of mostly control characters is six times as long in JSON. Said here
/// in words for the person: the link's own refusal speaks of frames.
fn fitting(contents: Value) -> Result<Value, String> {
    // Room for the answer's own envelope.
    const ENVELOPE: usize = 1024;
    let size = serde_json::to_vec(&contents).map_err(|e| e.to_string())?.len();
    if size > crate::ipc::MAX_FRAME - ENVELOPE {
        return Err("the file has too many control characters to display".into());
    }
    Ok(contents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_an_environments_window_asks_for_its_files() {
        for cmd in ["read_guest_text_file", "guest_text_file_modified"] {
            assert_eq!(super::super::lane(cmd), Some(super::super::Lane::Call));
            assert!(!super::super::in_order(cmd), "a slow disk would hold up the keystrokes");
            // This PC's window, and every connection without an inspected guest.
            assert_eq!(super::super::dispatch(cmd, json!({"path":"/etc/hosts"})), Err(NEEDS_GUEST_UI.into()));
        }
        // And no core outside an environment, whoever asks.
        for ask in [read, modified] {
            assert!(ask(json!({"path": std::env::temp_dir()})).unwrap_err().contains("only read in a Docker environment"));
            for bad in [json!({"path":"notes.txt"}), json!({"path":"/work/../etc/hosts"}), json!({"path":"/a","follow":true}), json!({})] {
                assert!(ask(bad).unwrap_err().contains("bad arguments"));
            }
        }
    }

    #[test]
    fn reads_beyond_the_cap_are_refused_until_one_ends() {
        let reading = Reading(Mutex::default());
        // Refused before the disk is asked: this one names no file.
        let other = if cfg!(windows) { "C:/work/notes.txt" } else { "/work/notes.txt" };
        let mut held: Vec<_> = ["/a", "/b", "/c", "/d"].iter().map(|path| reading.slot(Ask::Text, path).unwrap()).collect();
        assert_eq!(held.len(), AT_ONCE);
        assert_eq!(reading.text(other), Err(BUSY.into()));
        assert_eq!(reading.time(other), Err(BUSY.into()));
        held.pop();
        assert_ne!(reading.text(other), Err(BUSY.into()));
        assert_eq!(reading.time(other), Ok(Value::Null));
        drop(held);
        assert!(reading.0.lock().unwrap().is_empty());
    }

    /// However often the window asks for it again, a file that does not
    /// answer leaves room for the others.
    #[test]
    fn a_stuck_file_never_takes_every_slot() {
        let reading = Reading(Mutex::default());
        let _stuck = [reading.slot(Ask::Text, "/stuck").unwrap(), reading.slot(Ask::Time, "/stuck").unwrap()];
        for _ in 0..2 * AT_ONCE {
            assert_eq!(reading.text("/stuck"), Err(STILL.into()));
            assert_eq!(reading.time("/stuck"), Err(STILL.into()));
        }
        assert!(reading.slot(Ask::Text, "/other").is_ok());
    }

    #[test]
    fn an_answer_too_long_for_the_link_is_refused_in_words() {
        let file = |text: String| json!({ "text": text });
        assert!(fitting(file("x".repeat(luna_window::FILE_MAX as usize))).is_ok());
        assert!(fitting(file("\u{20ac}".repeat(luna_window::FILE_MAX as usize))).is_ok(), "all of it Windows-1252");
        assert!(fitting(file("\u{1}".repeat(luna_window::FILE_MAX as usize))).unwrap_err().contains("control characters"));
    }

    /// The environment's reader refuses what This PC's does.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_guest_file_is_read_with_the_viewers_limits() {
        use crate::native::files::{modified, read_contents};
        let root = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("luna-guest-file-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let at = |name: &str| root.join(name).to_str().unwrap().to_owned();
        let read = |name: &str| read_contents(&at(name));
        std::fs::write(at("notes.md"), "# One\ntwo\n").unwrap();
        let reply = read("notes.md").unwrap();
        assert_eq!((&reply["text"], &reply["lineCount"]), (&json!("# One\ntwo\n"), &json!(2)));
        assert!(luna_window::guest_wire::valid_reply("read_guest_text_file", &reply), "the window takes what the core sends");
        let time = modified(&at("notes.md")).unwrap();
        assert_eq!(reply["modified"], time);
        assert!(luna_window::guest_wire::valid_reply("guest_text_file_modified", &json!(time)));

        std::fs::write(at("latin.txt"), b"caf\xe9").unwrap();
        assert!(luna_window::guest_wire::valid_reply("read_guest_text_file", &read("latin.txt").unwrap()));
        std::fs::write(at("logo.png"), b"\x89PNG\0").unwrap();
        assert_eq!(read("logo.png").unwrap_err(), "not a text file");
        std::fs::write(at("large.txt"), vec![b'x'; luna_window::FILE_MAX as usize + 1]).unwrap();
        assert!(read("large.txt").unwrap_err().contains("display limit"));
        std::os::unix::fs::symlink(at("notes.md"), at("link.md")).unwrap();
        std::os::unix::fs::symlink(&root, at("up")).unwrap();
        for refused in ["link.md", "up/notes.md", "up"] {
            assert!(read(refused).is_err(), "{refused}");
            assert_eq!(modified(&at(refused)), None, "{refused}");
        }
        assert_eq!(read("missing.md").unwrap_err(), "file does not exist");
        assert_eq!(modified(&at("missing.md")), None);
        for special in ["/proc/self/environ", "/dev/null", "/sys/kernel/notes"] {
            assert!(read_contents(special).is_err(), "{special}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
