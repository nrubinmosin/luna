//! How much disk the copies Luna makes of what sessions said may take. Of the
//! files it writes for its sessions (said.rs `note_file`), these (`copy_file`)
//! stand in the conversation too: past `BUDGET` the oldest are emptied, a line
//! in each saying where its text is. Any other file may be all there is of a
//! text, and goes with the week alone (pty/probe.rs `prune_notes`).

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// What a copy's name ends in.
pub(super) const COPY: &str = ".copy.md";

/// What the copies may take before the oldest go: a report runs to some tens
/// of kilobytes, so tens of thousands of them in a week.
const BUDGET: u64 = 1 << 30;

/// The bytes written after which they are looked at again, ahead of the sweep.
const LOOK_AFTER: u64 = BUDGET / 4;

/// How the line left in place of a copy begins; the line is shorter than
/// `WORTH`, and a copy no longer than that stays.
const GONE: &str = "Luna let this copy go to make room.";
const WORTH: u64 = 1024;

/// Whether the file at `path` holds what it was written with.
pub(super) fn stands(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    meta.is_file() && (meta.len() > WORTH || std::fs::read(path).is_ok_and(|text| !text.starts_with(GONE.as_bytes())))
}

/// `bytes` more of copies were written in `notes`.
pub(super) fn written(notes: &Path, bytes: u64) {
    static SINCE: AtomicU64 = AtomicU64::new(0);
    if SINCE.fetch_add(bytes, Ordering::Relaxed) + bytes < LOOK_AFTER {
        return;
    }
    SINCE.store(0, Ordering::Relaxed);
    let notes = notes.to_path_buf();
    // Where no thread starts, the sweep comes by.
    let _ = std::thread::Builder::new().name("report-files".into()).spawn(move || hold(&notes));
}

/// Holds the copies in `notes` to `BUDGET`.
pub(crate) fn hold(notes: &Path) {
    let (gone, bytes) = make_room(notes, BUDGET);
    if gone > 0 {
        crate::log::info("agents", &format!("emptied the {gone} oldest copies of answers, {} MB: past {} MB", bytes >> 20, BUDGET >> 20));
    }
}

/// Empties the oldest copies once they are past `budget`, down to three
/// quarters of it: how many, and what they held.
fn make_room(notes: &Path, budget: u64) -> (usize, u64) {
    // A real folder, never a link to one.
    let folders = std::fs::read_dir(notes).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    let files = folders.flat_map(|dir| std::fs::read_dir(dir.path()).into_iter().flatten().flatten());
    let mut copies: Vec<_> = files
        .filter(|file| file.file_name().to_str().is_some_and(|name| name.ends_with(COPY)))
        .filter_map(|file| {
            let meta = file.metadata().ok().filter(|m| m.is_file() && m.len() > WORTH)?;
            Some((meta.modified().ok()?, meta.len(), file.path()))
        })
        .collect();
    let all: u64 = copies.iter().map(|(_, bytes, _)| bytes).sum();
    let (mut gone, mut freed) = (0, 0);
    if all <= budget {
        return (gone, freed);
    }
    copies.sort();
    for (_, bytes, path) in copies {
        if all - freed <= budget / 4 * 3 {
            break;
        }
        // In place, which a full disk does not refuse.
        if std::fs::write(&path, let_go(&path)).is_ok() {
            (gone, freed) = (gone + 1, freed + bytes);
        }
    }
    (gone, freed)
}

fn let_go(path: &Path) -> String {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let of = name.trim_end_matches(COPY).rsplit_once('-').map_or(name, |(id, _)| id);
    format!(
        "{GONE} What it held is still in the conversation of session {of}: luna_report_get gives its report, luna_message_list with since: 0 all it said. \
         If that session is deleted, luna_run_list names its transcript."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::delivery::{with_notes_at, Reader};
    use crate::agents::said::{answer_file_of, note_file, Said};
    use std::time::{Duration, SystemTime};

    /// The oldest copies go, as many as it takes; what may be the only copy of a
    /// text never does, however old and large.
    #[test]
    fn only_copies_make_room_and_the_oldest_first() {
        let tmp = tempfile::tempdir().unwrap();
        let notes = tmp.path().join("agents");
        let answer = |n: usize| Said::one_turn(vec![format!("Report {n}. {}", "x".repeat(10 * 1024))]);
        let copy = |n: usize| with_notes_at(&notes, || answer_file_of(Reader("reader"), "kid", &answer(n), "").unwrap());
        let aged = |path: &Path, hours: u64| {
            let at = SystemTime::now() - Duration::from_secs(hours * 3600);
            std::fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap();
        };
        let words = "n".repeat(50 * 1024);
        let only = with_notes_at(&notes, || note_file(Reader("reader"), "kid", &words).unwrap());
        let mixed = with_notes_at(&notes, || answer_file_of(Reader("reader"), "kid", &answer(0), "\n\nNever delivered.").unwrap());
        aged(&only, 100);
        aged(&mixed, 99);
        let copies: Vec<_> = (1..=4).map(copy).collect();
        copies.iter().zip([10, 40, 30, 20]).for_each(|(path, hours)| aged(path, hours));
        assert_eq!(make_room(&notes, 50 * 1024).0, 0, "the others do not count");
        assert_eq!(make_room(&notes, 40 * 1024).0, 2, "down to three quarters");
        assert_eq!(copies.iter().map(|path| stands(path)).collect::<Vec<_>>(), [true, false, false, true]);
        assert!(std::fs::read_to_string(&only).unwrap() == words && stands(&mixed));

        // Whoever opens one that went is told where its text is.
        let left = std::fs::read_to_string(&copies[1]).unwrap();
        assert!(left.contains("session kid") && left.contains("luna_report_get") && left.contains("luna_run_list"), "{left}");
        assert!(left.contains("luna_message_list with since: 0"), "{left}");
        assert!((left.len() as u64) < WORTH);
        assert_eq!(make_room(&notes, 0).0, 2, "what is left of one is not taken again");
        // Named again, the answer is there again.
        assert_eq!(copy(2), copies[1]);
        assert!(std::fs::read_to_string(&copies[1]).unwrap().starts_with("Report 2."));
    }
}
