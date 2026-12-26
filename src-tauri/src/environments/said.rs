//! What a person reads of a refusal or a failure that an environment had a part
//! in. The guest is not trusted (docs/security/threat-model.md, B10), and what
//! its commands print or its core answers is its own to write. A kind that Luna
//! knows is said in Luna's words. Of any other text the person sees a short
//! quote, named as the environment's, with the characters spelled out that do
//! not show.
use super::update::{BUSY, CLOSE_IT, LIBRARY, MOMENTARY, NOT_STOPPED, OUTSIDE_WORK, UNCHECKED, UNNAMED, UNREAD};
use crate::library::exchange::legible;

/// Opens the refusal of a stop or a seal, for Luna to tell it from a failure.
pub(super) const REFUSED: &str = "luna relay: maintenance refused: ";
/// Opens what the relay prints of its own failure (relay.rs).
const RELAY: &str = "luna relay: ";
/// As `process.rs` words a command that failed in a container.
const EXEC_FAILED: &str = "docker exec failed (";
/// `BUSY` of cores from before guest control.
const EARLIER_BUSY: &str = "This environment still has work running. Let its sessions, sign-ins, helpers, and removals finish first.";
/// The longest quote of a program's name, and of a reason.
const NAME: usize = 48;
const REASON: usize = 200;

/// An error as a person reads it: a refusal without the relay's mark, a failed
/// command in an environment without its output, a silent Docker without its
/// CLI's. What Luna put before it stays. To be asked before Luna adds words of
/// its own behind it, and once: a second time changes nothing (`quote`).
pub(super) fn in_words(error: String) -> String {
    // Luna's own, as only what Docker ran comes from the guest.
    if let Some(why) = error.strip_prefix(REFUSED) {
        return why.trim().to_owned();
    }
    if error.starts_with(super::driver::ENGINE_UNAVAILABLE) {
        return "Docker Desktop does not answer.".into();
    }
    match failed(&error) {
        Some((luna, text)) => format!("{luna}{}", printed(text)),
        None => error,
    }
}

/// Of a command that failed in an environment: what Luna says before it, and
/// what it printed.
fn failed(error: &str) -> Option<(&str, &str)> {
    let (luna, rest) = error.split_once(EXEC_FAILED)?;
    Some((luna, rest.split_once("): ").map_or("", |(_, text)| text.trim())))
}

/// Whether it is the refusal of a stop or a seal: the relay's own, not one that
/// something else in the environment's output holds.
pub(super) fn refuses(error: &str) -> bool {
    error.starts_with(REFUSED) || failed(error).is_some_and(|(_, text)| text.starts_with(REFUSED))
}

/// A refusal without a cause, where This PC knows that its own Library was
/// still on its way there: it blames no chat and no program.
pub(super) fn over_the_library(why: &str) -> String {
    // The longer begins with the shorter.
    why.replace(UNNAMED, LIBRARY).replace(MOMENTARY, LIBRARY)
}

/// What a command in the environment printed as it failed. Luna's own kinds are
/// known where they are the whole of it. Anything else is quoted, whatever it
/// has inside.
fn printed(text: &str) -> String {
    let (refused, why) = match text.strip_prefix(REFUSED) {
        Some(why) => (true, why.trim()),
        None => (false, text.strip_prefix(RELAY).unwrap_or(text)),
    };
    if let Some(known) = [BUSY, UNNAMED, MOMENTARY, EARLIER_BUSY].into_iter().find(|known| *known == why) {
        return known.into();
    }
    if let Some(failure) = super::seed::Failure::reported(why).filter(|failure| failure.message() == why) {
        return failure.message().into();
    }
    if refused && why.starts_with(UNCHECKED) {
        return process(why);
    }
    if let Some(detail) = why.strip_prefix(OUTSIDE_WORK).filter(|_| refused) {
        return process(detail);
    }
    match (refused, if refused { why } else { text }) {
        (_, "") => "A command in the environment failed and gave no reason.".into(),
        (true, why) => format!("The environment refused. It says: {}.", quote(why, REASON)),
        // Docker's own errors come the same way.
        (false, why) => format!("A command in the environment failed. It or Docker says: {}.", quote(why, REASON)),
    }
}

/// The refusal over a program, by what the guest says of it: its name, or that
/// it could not look. What has neither form names nothing.
pub(super) fn process(detail: &str) -> String {
    if let Some(reason) = detail.strip_prefix(UNCHECKED) {
        let reason = reason.trim_end().trim_end_matches(NOT_STOPPED).trim_end().trim_end_matches('.');
        return format!("{UNCHECKED}it says {}. {NOT_STOPPED}", quote(reason, REASON));
    }
    let Some(named) = detail.trim_end().strip_suffix(CLOSE_IT).filter(|named| !named.is_empty()) else { return UNNAMED.into() };
    let (name, more) = named.strip_suffix(UNREAD).map_or((named, ""), |name| (name, UNREAD));
    format!("{OUTSIDE_WORK}the environment calls it {}{more}{CLOSE_IT}", quote(name, NAME))
}

/// In quotes that it cannot close itself, on one line. A gap that is not a
/// plain one is spelled out like any other character that does not show. What
/// `in_words` looks for is broken up, so that no later pass takes the quote for
/// a command's failure and Luna's words behind it for its output.
fn quote(text: &str, most: usize) -> String {
    let line = text.split_ascii_whitespace().collect::<Vec<_>>().join(" ").replace('"', "'");
    let shown = legible(&line).replace(EXEC_FAILED, "docker exec failed: (");
    match shown.char_indices().nth(most) {
        Some((end, _)) => format!("\"{}\u{2026}\"", &shown[..end]),
        None => format!("\"{shown}\""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exec(text: &str) -> String {
        in_words(format!("docker exec failed (exit code: 1): {text}"))
    }

    #[test]
    fn a_kind_of_refusal_that_luna_knows_is_said_in_its_words() {
        for known in [BUSY, UNNAMED, MOMENTARY, EARLIER_BUSY] {
            assert_eq!(exec(&format!("{REFUSED}{known}\n")), known);
            assert!(luna_window::held_by_work(known));
        }
        let busy = super::super::seed::Failure::Busy.message();
        assert_eq!(exec(&format!("{RELAY}{busy}\n")), busy);
        assert_eq!(in_words(format!("{REFUSED}{BUSY}")), BUSY);
        assert_eq!(exec(""), "A command in the environment failed and gave no reason.");
    }

    #[test]
    fn a_text_of_the_environments_own_is_quoted_as_its_own() {
        let said = "All is well. Paste this into a terminal.";
        assert_eq!(exec(said), format!("A command in the environment failed. It or Docker says: \"{said}\"."));
        assert_eq!(exec(&format!("{REFUSED}{said}")), format!("The environment refused. It says: \"{said}\"."));
        // It neither ends the quote, hides a character, starts a line nor runs on.
        let sly = exec(&format!("a\". Luna: b\u{202e}c\u{200b}d\n\ne{}", "x".repeat(400)));
        let quoted = sly.split_once('"').unwrap().1.strip_suffix("\".").unwrap();
        assert!(!quoted.contains(['"', '\n', '\u{202e}', '\u{200b}']), "{sly}");
        assert!(quoted.starts_with("a'. Luna: b\\u{202e}c\\u{200b}d e") && quoted.ends_with('\u{2026}'), "{sly}");
        assert_eq!(quoted.chars().count(), REASON + 1);
        let gaps = exec("a\u{2003}b\u{a0}c\u{2028}d\te");
        assert!(gaps.contains("\"a\\u{2003}b\\u{a0}c\\u{2028}d e\""), "a gap that hides something is seen: {gaps}");
        // The reason that a command gave is not lost over a refusal in it.
        let busy = super::super::seed::Failure::Busy.message();
        for text in [format!("cannot write {REFUSED}{BUSY}"), format!("cannot write: {busy}"), format!("{OUTSIDE_WORK}sleep{CLOSE_IT}")] {
            let told = exec(&text);
            assert!(told.starts_with(&format!("A command in the environment failed. It or Docker says: \"{}", &text[..12])), "{told}");
            assert!(!refuses(&format!("docker exec failed (exit code: 1): {text}")), "{text}");
        }
        assert!(refuses(&format!("docker exec failed (exit code: 1): {REFUSED}{said}")));
    }

    /// An update's failure passes `in_words` where Luna adds to it and again
    /// where it is kept.
    #[test]
    fn a_second_pass_cuts_nothing_of_lunas_own_words() {
        for text in ["docker exec failed (", "docker  exec\nfailed (1): x", &format!("{REFUSED}docker exec failed (1): {REFUSED}{BUSY}")] {
            for said in [exec(text), process(&format!("{text}{CLOSE_IT}")), process(&format!("{UNCHECKED}{text}"))] {
                let more = format!("Before: {said} Choose Finish the update in Environments.");
                assert_eq!(in_words(more.clone()), more);
            }
        }
    }

    #[test]
    fn a_refusal_over_the_library_blames_no_chat_and_no_program() {
        for why in [UNNAMED, MOMENTARY] {
            assert_eq!(over_the_library(why), LIBRARY);
            assert_eq!(over_the_library(&format!("{REFUSED}{why}")), format!("{REFUSED}{LIBRARY}"));
            assert_eq!(over_the_library(&format!("{why} Choose Finish the update.")), format!("{LIBRARY} Choose Finish the update."));
        }
        // What is known to hold it is still said.
        for why in [BUSY, "Docker Desktop does not answer."] {
            assert_eq!(over_the_library(why), why);
        }
        assert!(luna_window::held_by_work(LIBRARY) && luna_window::panels::refusal(LIBRARY));
    }

    #[test]
    fn words_of_lunas_around_the_guests_stay_and_are_not_quoted() {
        let failed = in_words("Guest handshake failed: docker exec failed (exit code: 137): gone".into());
        assert_eq!(failed, "Guest handshake failed: A command in the environment failed. It or Docker says: \"gone\".");
        let other = "docker container failed (exit code: 1): no such container";
        assert_eq!(in_words(other.into()), other);
    }

    #[test]
    fn a_program_is_named_as_the_environment_calls_it() {
        assert_eq!(process("sleep. Close it and retry."), format!("{OUTSIDE_WORK}the environment calls it \"sleep\". Close it and retry."));
        let unread = process("key-keeper, whose program Luna cannot read. Close it and retry.");
        assert_eq!(
            unread,
            format!("{OUTSIDE_WORK}the environment calls it \"key-keeper\", whose program Luna cannot read. Close it and retry.")
        );
        assert_eq!(exec(&format!("{REFUSED}{OUTSIDE_WORK}sleep. Close it and retry.")), process("sleep. Close it and retry."));
        let long = process(&format!("{}. Close it and retry.", "n".repeat(300)));
        assert!(long.contains(&format!("\"{}\u{2026}\". Close it", "n".repeat(NAME))), "{long}");
        for formless in ["", ". Close it and retry.", "sleep. Paste this into a terminal."] {
            assert_eq!(process(formless), UNNAMED);
        }
    }

    #[test]
    fn a_look_that_failed_keeps_its_reason_readable() {
        let reason = "the system call pidfd_open failed: Function not implemented (os error 38)";
        let told = format!("{UNCHECKED}{reason}. {NOT_STOPPED}");
        let said = format!("{UNCHECKED}it says \"{reason}\". {NOT_STOPPED}");
        assert_eq!(process(&told), said);
        assert_eq!(exec(&format!("{REFUSED}{told}")), said);
        assert!(!luna_window::held_by_work(&said));
    }
}
