//! What never reached a helper: text queued for it that it went without, or a
//! first turn a core's going cut off before it got anywhere.

use crate::agents::delivery::Reader;
use crate::agents::registry::{label, parent_of, reg};
use crate::agents::said::note_file;
use crate::mcp::size;

/// Whether what `caller` is to hear of `id` is all there will be: it was asked, a core
/// went before it got started, and nothing has that but Luna (`background::never_started`).
/// No turn is coming to answer it.
pub(super) fn lost_whole(caller: &str, id: &str) -> bool {
    parent_of(id).as_deref() == Some(caller) && crate::background::never_started(id)
}

/// The count that hands over a debt on a first turn lost: past a turn that went with a
/// core. A question asked since is no such debt, and still waits for its turn.
pub(super) fn lost_count(caller: &str, id: &str) -> u32 {
    let count = crate::activity::turn_state(id).map(|t| t.turns_ended).or_else(|| crate::activity::turns_counted(id)).unwrap_or(0);
    let cut = reg()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .owed
        .get(&(caller.to_string(), id.to_string()))
        .filter(|o| o.cut_short)
        .map(|o| o.baseline.saturating_add(1));
    count.max(cut.unwrap_or(0))
}

/// What never reached `id` that `caller` is to hear of: what the helper keeps for
/// it (`background::undelivered_for`).
pub(super) fn undelivered_for(id: &str, caller: &str, parent: bool) -> Vec<String> {
    crate::background::undelivered_for(id, caller, parent)
}

/// What `take_undelivered` took off, for a cancel to put back.
pub(super) struct Undelivered {
    pub(super) queued: Vec<crate::background::Queued>,
}

/// Takes off the queued losses the caller was told.
pub(super) fn take_undelivered_ids(id: &str, caller: &str, parent: bool, ids: Option<&[String]>) -> Undelivered {
    Undelivered { queued: crate::background::take_undelivered_for(id, caller, parent, ids) }
}

pub(super) fn put_undelivered_back(id: &str, taken: Undelivered) {
    crate::background::put_back(id, taken.queued);
}

/// What never reached a helper (`undelivered_for`), as its answer file ends on
/// it: labeled so that it is not read as anything the helper said.
pub(super) fn undelivered_text(lost: &[String]) -> String {
    let mut text = format!(
        "NOT DELIVERED: {} meant for this helper when Luna's core stopped its turn or its CLI went. It never acted on them unless marked; send again what still matters. \
         Word for word, oldest first (the first is its opening prompt, if it never got started):",
        count_of(lost)
    );
    for (i, message) in lost.iter().enumerate() {
        text.push_str(&format!("\n\n--- message {} of {} ---\n\n{message}", i + 1, lost.len()));
    }
    text
}

/// Words that end a sentence in a notice, with a stop unless they bring their
/// own: a CLI's error mostly does ("…pick a different model.").
pub(super) fn sentence(words: &str) -> String {
    let words = words.trim_end();
    if words.ends_with(['.', '!', '?', '…']) {
        words.to_string()
    } else {
        format!("{words}.")
    }
}

fn count_of(messages: &[String]) -> String {
    match messages.len() {
        1 => "1 message".to_string(),
        n => format!("{n} messages"),
    }
}

/// The notice's words on what never reached the helper, from the file that
/// holds it; `after_answer` when the file opens on the answer instead.
pub(super) fn undelivered_line(lost: &[String], after_answer: bool, file: Option<&std::path::Path>) -> String {
    if lost.is_empty() {
        return String::new();
    }
    let at = match file {
        Some(_) if after_answer => ", at the end of that file; ".to_string(),
        Some(path) => format!(", in {}; ", path.display()),
        None => "; luna_message_list gives them, ".to_string(),
    };
    format!("{}.", undelivered_said(lost, &at))
}

/// What a line says of `lost`, which is `at`: what never arrived is to be sent
/// again, and what may have arrived only once that is looked into.
fn undelivered_said(lost: &[String], at: &str) -> String {
    let maybe = lost.iter().filter(|told| crate::background::may_have_reached(told)).count();
    match (lost.len() - maybe, maybe) {
        (_, 0) => format!(" Not delivered: {} queued for it{at}send again what still matters", count_of(lost)),
        (0, _) => format!(" It MAY have got {} before its turn was cut off{at}check what it did before sending again", count_of(lost)),
        (_, n) => format!(
            " Not delivered for certain: {} sent to it{at}send again what still matters, but it MAY have got {n} of them, marked so: \
             check what it did before sending those again",
            count_of(lost)
        ),
    }
}

/// The same for a notice with no file to name: the words themselves, on one
/// line and cut to what a notice should cost, a share of that for each so that
/// a long one hides no other.
pub(super) fn undelivered_inline(lost: &[String]) -> String {
    const MOST: usize = 2000;
    let share = MOST / lost.len().max(1);
    let said = lost.iter().map(|text| {
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let flat: String = flat.chars().filter(|c| !c.is_control()).collect();
        let shown: String = flat.chars().take(share).collect();
        let cut = if shown.len() < flat.len() { "… (cut)" } else { "" };
        format!("\"{shown}{cut}\"")
    });
    format!("{}: {}", undelivered_said(lost, "; "), said.collect::<Vec<_>>().join(", "))
}

/// The same for a tool result: where they are, or them, cut as any words are
/// that one result carries, should no file take them. Only what `caller` itself
/// is to hear of.
pub(super) fn undelivered_note(caller: &str, id: &str) -> (Option<String>, Vec<String>) {
    let parent = parent_of(id).as_deref() == Some(caller);
    let (ids, lost): (Vec<_>, Vec<_>) = crate::background::undelivered_snapshot(id, caller, parent).into_iter().unzip();
    if lost.is_empty() {
        return (None, ids);
    }
    let text = undelivered_text(&lost);
    let whole = lost_whole(caller, id);
    let note = match note_file(Reader(caller), id, &text) {
        Some(path) if whole => {
            format!(
                "It never got started: Luna's core restarted before its first turn got anywhere; {}. Send again what still matters.",
                never_started_what(&lost, Some(&path))
            )
        }
        Some(path) => undelivered_line(&lost, false, Some(&path)).trim_start().to_string(),
        None => size::cut(&text, size::ANSWER / 4, "no file could be written for them"),
    };
    (Some(note), ids)
}

/// How a notice says what it gives back of a helper that never got started.
pub(super) fn never_started_what(lost: &[String], file: Option<&std::path::Path>) -> String {
    match (lost.len(), file) {
        (_, None) => "its prompt was not kept".to_string(),
        (1, Some(path)) => format!("its prompt is in {}", path.display()),
        (n, Some(path)) => {
            format!("its prompt and {} are in {}", count_of(&lost[1.min(n)..]).replace("message", "queued message"), path.display())
        }
    }
}

/// A helper leaves with text that never reached it and nobody told: somebody's
/// words all the same, so to a file the log names, in no session's folder.
/// Whether the file was written.
pub fn undelivered_left(id: &str, lost: &[crate::background::Queued]) -> bool {
    if lost.is_empty() {
        return true;
    }
    let lost: Vec<String> = lost.iter().map(crate::background::Queued::told).collect();
    let lost = lost.as_slice();
    let file = note_file(Reader::NOBODY, id, &undelivered_text(lost));
    let written = file.is_some();
    crate::log::warn(
        "agents",
        &format!(
            "{} went with {} nobody was told of: {}",
            label(id),
            count_of(lost),
            file.map_or("not written".into(), |p| p.display().to_string())
        ),
    );
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::delivery::{notes_of, with_notes_at};
    use crate::agents::owed::{hand_over, owe_from};
    use crate::agents::registry::{reg, register};
    use crate::agents::teardown::forget;
    use crate::agents::test_support::notice_for;
    use crate::provider::Provider;

    /// Text that may have arrived is told as such wherever it is told: in the
    /// notice's line, with a file or without, and in the file left for nobody.
    #[test]
    fn text_that_may_have_arrived_is_never_said_to_be_undelivered() {
        use crate::background::Queued;
        let sure = Queued::new(None, "for certain".into());
        let maybe = Queued { maybe_reached: true, ..Queued::new(None, "perhaps".into()) };
        let path = std::path::Path::new("f.md");
        let lines = |lost: &[&Queued]| {
            let lost: Vec<String> = lost.iter().map(|q| q.told()).collect();
            let line = |file, after| undelivered_line(&lost, after, file);
            [line(Some(path), false), line(Some(path), true), line(None, false), undelivered_inline(&lost)]
        };
        for line in lines(&[&maybe]) {
            assert!(line.contains("MAY have got 1 message") && line.contains("check what it did before sending again"), "{line}");
            assert!(!line.contains("Not delivered") && !line.contains("send again what"), "{line}");
        }
        for line in lines(&[&sure, &maybe]) {
            assert!(line.contains("2 messages") && line.contains("MAY have got 1 of them"), "{line}");
        }
        for line in lines(&[&sure]) {
            assert!(line.contains("Not delivered: 1 message") && !line.contains("MAY"), "{line}");
        }

        let tmp = tempfile::tempdir().unwrap();
        let left = with_notes_at(tmp.path(), || {
            assert!(undelivered_left("mr-helper", &[sure, maybe]));
            let file = std::fs::read_dir(notes_of("")).unwrap().next().unwrap().unwrap().path();
            std::fs::read_to_string(file).unwrap()
        });
        let (first, second) = left.split_once("--- message 2 of 2 ---").unwrap();
        assert!(!first.contains("MAY have reached it") && second.contains("MAY have reached it"), "{left}");
    }

    #[test]
    fn what_never_reached_a_helper_goes_only_to_its_sender_and_a_cancel_brings_it_back() {
        register("qs-child", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("qs-parent"), false, serde_json::json!({}));
        crate::background::take_up_for_test("qs-child", "C:\\p", 3, &[], None);
        crate::background::lose_for_test("qs-child", "qs-a", "a's private words");
        crate::background::lose_for_test("qs-child", "qs-b", "b's words");
        owe_from("qs-b", "qs-child", 3, 0);
        let line = notice_for("qs-b", "qs-child", 4).0.unwrap();
        assert!(line.contains("Not delivered: 1 message"), "{line}");
        let file = line.split(", in ").nth(1).and_then(|l| l.split(';').next()).unwrap();
        let held = std::fs::read_to_string(file).unwrap();
        assert!(std::path::Path::new(file).starts_with(notes_of("qs-b")), "in its sender's folder, not its parent's: {file}");
        let _ = std::fs::remove_file(file);
        assert!(held.contains("b's words") && !held.contains("a's private"), "{held}");
        assert!(undelivered_note("qs-nobody", "qs-child").0.is_none(), "another reader hears nothing of it");
        assert!(undelivered_note("qs-parent", "qs-child").0.is_none(), "nor does its parent, of what others sent");

        // Handed over, it is gone; a cancel crossing the response brings it back.
        let of_a = || crate::background::undelivered_for("qs-child", "qs-a", false);
        assert_eq!(of_a(), ["a's private words"]);
        let undo = hand_over("qs-a", "qs-child", 5, None);
        let later = hand_over("qs-a", "qs-child", 5, None);
        drop(later);
        assert!(of_a().is_empty());
        assert_eq!(crate::background::undelivered_for("qs-child", "qs-b", false), ["b's words"], "b's stays");
        undo();
        assert_eq!(of_a(), ["a's private words"]);

        crate::background::remove("qs-child");
        forget("qs-child");
        reg().lock().unwrap().owed.retain(|(_, s), _| s != "qs-child");
    }
}
