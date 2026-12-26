//! `luna_session_send`, and typing into a terminal: one writer per terminal at a time
//! (`TypingInto`), a person's draft put aside and back. Every terminal is a chat
//! of the person's (helpers run in the background); text that cannot go in yet
//! is held (held.rs).

use crate::agents::admission::{command_reach_now, plain_text};
use crate::agents::ask::{live, state_of};
use crate::agents::handover::handovers_of;
use crate::agents::held::{hold, words};
use crate::agents::owed::{owe_sent, seen, Asked};
use crate::agents::read::send_cursor;
use crate::agents::registry::{authorize_send, is_mine, label, reg};
use crate::provider::Provider;
use crate::throttle::now_ms;
use serde::Serialize;
use std::sync::{Condvar, Mutex, OnceLock};

/// Enter, sent after the text so the TUI sees a paste and then a keypress.
/// Both CLIs treat bytes arriving in a quick burst as one paste, and an Enter
/// inside the burst as a newline in it: at 80 ms Codex 0.157 left the text
/// sitting in its composer. Well past the burst window, then.
pub(super) const ENTER_GAP: std::time::Duration = std::time::Duration::from_millis(400);

/// Text Luna types into Codex on Windows goes in as one key event a
/// character, which Codex takes in at its own pace and holds as a paste until
/// the last has come; an Enter that comes in before it is through, or within
/// 120 ms of it, is a newline in the paste. Seen on 0.171.0: 7,800 characters
/// took between 5 and 15 s, and the Enter at 400 ms and the second one at
/// 3.4 s both went into the paste. So the Enter waits for the composer to
/// show the text and stay as it is for ENTER_GAP, for this long at most.
const KEYS_TAKEN_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// Where the composer cannot be read, the Enter waits ENTER_GAP and this
/// much per character instead, about twice what Codex took above.
const KEY_EVENT_TIME: std::time::Duration = std::time::Duration::from_micros(2000);

/// Whether text typed as key events has been taken in: what `read` gives
/// (the composer's text, None where there is no composer to read) is not
/// empty and has not changed for `quiet`. False once `limit` has passed, or
/// `blind` with no composer read at all.
fn taken_in(
    mut read: impl FnMut() -> Option<String>,
    quiet: std::time::Duration,
    blind: std::time::Duration,
    limit: std::time::Duration,
) -> bool {
    let begun = std::time::Instant::now();
    let (mut last, mut since, mut seen) = (None::<String>, begun, false);
    loop {
        let now = read();
        seen |= now.is_some();
        if now != last {
            (last, since) = (now, std::time::Instant::now());
        } else if last.as_deref().is_some_and(|t| !t.is_empty()) && since.elapsed() >= quiet {
            return true;
        }
        if begun.elapsed() >= limit || (!seen && begun.elapsed() >= blind) {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// If no turn has begun this long after Enter, Enter is pressed once more, on a
/// composer that still holds the text (`still_holds`).
const ENTER_RETRY: std::time::Duration = std::time::Duration::from_secs(3);

/// The same for text typed into a running session: a turn should begin
/// within a few samples of Enter.
const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(12);

/// The disk is read for the records every 5 s; the probes here look between reads
/// so the answer comes as soon as the verdict is in.
pub(super) const POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// The rendered screen as an agent gets it: the last lines of the terminal,
/// enough to read a dialog, not a transcript.
const SCREEN_LINES: usize = 40;

/// The same for `send`, whose text is held until then: a person who
/// stopped typing this long ago has likely paused.
pub(super) const SEND_TYPING_MS: u64 = 5_000;

/// How long a tool call waits for other text Luna is typing into the same
/// terminal: more than a notice takes to go in, a draft put aside and back
/// included, and its turn to start (SEND_TIMEOUT).
pub(super) const TYPING_WAIT: std::time::Duration = std::time::Duration::from_secs(25);

/// How long Claude Code gets to show a draft put aside, or back, after the
/// key that does it.
const STASH_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

/// How long Claude Code gets to draw its stash mark once the composer has
/// emptied: the two may come in separate frames.
const MARK_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// A terminal Luna is typing into, for as long as this is held, whatever it is
/// typing: a notice, a send, a held send, an answer. Text goes in as a paste and
/// an Enter 400 ms later, with a draft put aside first and brought back after,
/// and anything else typed in between lands in it or breaks the draft's return.
/// Held until the turn the text starts has begun, which a notice does off the
/// notifier's loop: one slow caller is not to keep the others waiting.
pub(super) struct TypingInto(String);

impl TypingInto {
    pub(super) fn all() -> &'static (Mutex<std::collections::HashSet<String>>, Condvar) {
        static T: OnceLock<(Mutex<std::collections::HashSet<String>>, Condvar)> = OnceLock::new();
        T.get_or_init(Default::default)
    }

    /// The terminal if nothing else is typing into it now.
    pub(super) fn claim(id: &str) -> Option<TypingInto> {
        Self::all().0.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string()).then(|| TypingInto(id.to_string()))
    }

    /// The terminal once what is typing into it is done, for a tool call that
    /// has text to put in now; None if that takes longer than `timeout`.
    pub(super) fn wait_for(id: &str, timeout: std::time::Duration) -> Option<TypingInto> {
        let (m, cv) = Self::all();
        let deadline = std::time::Instant::now() + timeout;
        let mut typing = m.lock().unwrap_or_else(|e| e.into_inner());
        while !typing.insert(id.to_string()) {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return None;
            }
            typing = cv.wait_timeout(typing, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        Some(TypingInto(id.to_string()))
    }

    pub(super) fn under_way(id: &str) -> bool {
        Self::all().0.lock().unwrap_or_else(|e| e.into_inner()).contains(id)
    }
}

impl Drop for TypingInto {
    fn drop(&mut self) {
        let (m, cv) = Self::all();
        m.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
        cv.notify_all();
    }
}

/// The screen says the CLI did not know the slash command `text` opens with.
/// Claude Code answers an unknown one on the spot and starts no turn, so
/// there is no start to wait out.
pub(super) fn unknown_command(pty: &crate::pty::PtyManager, id: &str, text: &str) -> bool {
    let Some(cmd) = text.trim_start().strip_prefix('/').and_then(|rest| rest.split_whitespace().next()) else {
        return false;
    };
    pty.screen(id).is_some_and(|s| s.contains(&format!("Unknown command: /{cmd}")))
}

/// The last lines of a session's terminal, for a caller that has to see
/// what a session is stuck on.
pub(super) fn screen_of(pty: &crate::pty::PtyManager, id: &str) -> Option<String> {
    // A helper with no terminal has what it did instead.
    if crate::background::has(id) {
        return crate::background::screen(id, SCREEN_LINES);
    }
    let full = pty.screen(id)?;
    let lines: Vec<&str> = full.lines().collect();
    let from = lines.len().saturating_sub(SCREEN_LINES);
    Some(lines[from..].join("\n"))
}

/// True once the session has begun a turn — or finished one — since
/// `after_turn` turns had ended.
fn has_started(pty: &crate::pty::PtyManager, id: &str, after_turn: u32) -> bool {
    use crate::activity::Turn;
    crate::activity::turn_state(id).is_some_and(|t| match t.turn {
        Turn::Busy => turn_on(pty, id, Some(t.turn)) == Some(Turn::Busy),
        // A permission prompt is inside a turn: one that comes up before the
        // first sample has seen the session busy is still a start. One the
        // CLI starts with is in none.
        Turn::Waiting => turn_on(pty, id, Some(t.turn)) == Some(Turn::Waiting) && !crate::activity::held_at_start(id),
        Turn::Idle => false,
    } || t.turns_ended > after_turn)
}

/// The turn a chat is in, as text typed into it goes by: `turn` as recorded,
/// but for a CLI not heard from yet. What it does is not known, which the record
/// counts as at work, or it is still that of the CLI before it, or of a prompt
/// answered since; at its composer it has begun none. Taken for a turn, an Enter
/// it missed would never be looked into, and the text would stay in the
/// composer, counted as delivered.
fn turn_on(pty: &crate::pty::PtyManager, id: &str, turn: Option<crate::activity::Turn>) -> Option<crate::activity::Turn> {
    use crate::activity::Turn;
    use crate::pty::AtStart;
    let none_yet = matches!(turn, Some(Turn::Busy | Turn::Waiting))
        && pty.probe(id).is_some_and(|p| crate::activity::nothing_heard(id, p.spawned_at_ms))
        && match pty.at_start(id) {
            Some(AtStart::Prompt) => true,
            Some(AtStart::Neither) => false,
            Some(AtStart::Held) | None => turn == Some(Turn::Busy),
        };
    if none_yet {
        Some(Turn::Idle)
    } else {
        turn
    }
}

/// Whether a chat's CLI stands on a prompt it starts with (folder trust, a
/// review of hooks, a broken settings file), where text would land in it and
/// Enter would answer it for the person, or may be on its way to one. The
/// screen as it is now, not as last read: one just come up holds the text at
/// once, and one just answered lets it go once the composer is there. Until
/// Claude Code is heard from only its composer does: it has several such
/// prompts, one after another with nothing in between, and nothing else would
/// hold the text (`can_type`). A Codex composer that cannot be read holds it
/// anyway.
pub(super) fn at_start_prompt(pty: &crate::pty::PtyManager, id: &str) -> bool {
    use crate::pty::AtStart;
    let Some(p) = pty.probe(id) else { return false };
    let Some(held) = crate::activity::unheard(id, p.spawned_at_ms) else { return false };
    match pty.at_start(id) {
        Some(AtStart::Held) => true,
        Some(AtStart::Prompt) => false,
        Some(AtStart::Neither) | None => held || p.provider == Provider::Claude,
    }
}

/// How long a composer has to stand before text goes into a CLI not heard
/// from: Codex 0.180.0 painted its own for 20 to 70 ms on the way to its
/// review of hooks.
const COMPOSER_STANDS: std::time::Duration = std::time::Duration::from_millis(500);

/// `at_start_prompt`, looked at for as long as `COMPOSER_STANDS`. One look for a
/// CLI heard from.
fn start_prompt_comes(pty: &crate::pty::PtyManager, id: &str) -> bool {
    let until = std::time::Instant::now() + COMPOSER_STANDS;
    loop {
        if at_start_prompt(pty, id) {
            return true;
        }
        let heard = pty.probe(id).is_none_or(|p| crate::activity::unheard(id, p.spawned_at_ms).is_none());
        if heard || std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Whether an Enter would answer a prompt the CLI starts with, for the person:
/// only one that shows counts, as text just put in may keep the composer from
/// being read.
fn enter_would_answer(pty: &crate::pty::PtyManager, id: &str) -> bool {
    pty.at_start(id) == Some(crate::pty::AtStart::Held)
        && pty.probe(id).is_some_and(|p| crate::activity::unheard(id, p.spawned_at_ms).is_some())
}

/// True while the CLI has not drawn anything yet: alive, no turn begun or
/// over, and a blank terminal. Claude Code syncs the org's skills and plugins
/// and makes its worktree before it draws a thing — minutes on a bad day,
/// with the session looking dead all along. Text typed now would be lost. Of
/// this process's turns only: the count goes on across respawns, and one started
/// again after a core's restart is as blank as a new one.
pub(super) fn still_starting(pty: &crate::pty::PtyManager, id: &str) -> bool {
    use crate::activity::Turn;
    if crate::background::has(id) {
        return false;
    }
    let Some(p) = pty.probe(id) else { return false };
    !crate::activity::turn_state(id).is_some_and(|t| matches!(t.turn, Turn::Busy | Turn::Waiting))
        && crate::activity::turns_of_process(id, p.spawned_at_ms) == 0
        && pty.screen(id).is_some_and(|s| s.trim().is_empty())
}

/// Polls until the session starts working on `text` (see `has_started`),
/// turns it down as an unknown command, exits, or `timeout` passes. Returns
/// whether it started.
pub(super) fn await_start(pty: &crate::pty::PtyManager, id: &str, text: &str, after_turn: u32, timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if has_started(pty, id, after_turn) {
            return true;
        }
        if !pty.alive(id) || unknown_command(pty, id, text) || std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

/// Past this many characters a message goes to a terminal as a file it is told
/// to read: a Codex composer takes typed text one key event at a time.
const LONG_TEXT: usize = 8000;

/// Where long messages are put for the sessions they are for, and the answers
/// and notes Luna writes for its callers: a folder to each of them (`notes_of`).
/// Files straight in it are from a Luna that kept them all together (`old_notes_ms`).
pub fn notes_dir() -> std::path::PathBuf {
    #[cfg(test)]
    if let Some(dir) = NOTES_AT.take() {
        NOTES_AT.set(Some(dir.clone()));
        return dir;
    }
    crate::paths::data_dir().join("agents")
}

/// The folder of what Luna writes for `reader`, a session by its id, which alone
/// is let read there without asking (claude/launch.rs `notes_rules`).
pub fn notes_of(reader: &str) -> std::path::PathBuf {
    notes_dir().join(crate::paths::id_file_name(reader))
}

/// `notes_of` a reader in `notes`, made where it is not there yet, `notes` too:
/// each private from the moment it is there.
pub(super) fn make_notes_of(notes: &std::path::Path, reader: Reader) -> std::io::Result<std::path::PathBuf> {
    let dir = notes.join(crate::paths::id_file_name(reader.0));
    crate::secret::own_dir(notes).and_then(|()| crate::secret::own_dir(&dir)).map(|()| dir)
}

/// The session a file is written for, by its id: a type of its own, so that it is
/// not taken for the session the file is about.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'a>(pub(crate) &'a str);

impl Reader<'_> {
    /// Of what no session is to hear of: the log names the file, for the
    /// person. No session's id is empty.
    pub(super) const NOBODY: Reader<'static> = Reader("");
}

/// When the last of the files straight in `notes` was written, from before each
/// reader had a folder: the week's sweep (pty/probe.rs) takes the last of them.
pub fn old_notes_ms(notes: &std::path::Path) -> Option<u64> {
    let files = std::fs::read_dir(notes).into_iter().flatten().flatten();
    let old = files.filter(|e| e.path().extension().is_some_and(|x| x == "md") && e.file_type().is_ok_and(|t| t.is_file()));
    let written = old.filter_map(|e| e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok());
    written.map(|at| at.as_millis() as u64).max()
}

#[cfg(test)]
thread_local! {
    static NOTES_AT: std::cell::Cell<Option<std::path::PathBuf>> = const { std::cell::Cell::new(None) };
}

/// `then` with `dir` for the notes folder, for this thread.
#[cfg(test)]
pub(crate) fn with_notes_at<T>(dir: &std::path::Path, then: impl FnOnce() -> T) -> T {
    NOTES_AT.set(Some(dir.to_path_buf()));
    let done = then();
    NOTES_AT.set(None);
    done
}

/// `then` with a notes folder nothing can be written in, for this thread:
/// below a file, where no folder can be made.
#[cfg(test)]
pub(crate) fn with_no_notes<T>(then: impl FnOnce() -> T) -> T {
    with_notes_at(&std::env::current_exe().unwrap().join("agents"), then)
}

/// What `spill`'s line opens on once it has said how long the message is, and
/// what it ends on: `spilled` finds the file between them.
const SPILLED: &str = "so Luna put it in a file: ";
const READ_IT: &str = ". Read the whole file first and take it as this message.";

/// What the files of `spill` are named for (`note_file`).
const MESSAGE: &str = "message";

/// `text` as it is to be typed or passed to `reader`: itself, or past LONG_TEXT
/// a line that points at a file holding it.
fn spill(reader: Reader, text: &str) -> String {
    let n = text.chars().count();
    if n <= LONG_TEXT {
        return text.to_string();
    }
    let Some(path) = super::said::note_file(reader, MESSAGE, text) else { return text.to_string() };
    format!("This message is {n} characters long, {SPILLED}{}{READ_IT}", path.display())
}

/// The words of a message `id` was sent as a file (`spill`), for whoever reads
/// what `id` was told: the file is in `id`'s own folder, where its reader may not
/// look. Only one `spill` wrote for `id`, whatever path the text names. None for
/// any other text, or once the file is gone.
pub(super) fn spilled(id: &str, text: &str) -> Option<String> {
    const MOST: u64 = 16 * 1024 * 1024;
    let path = std::path::Path::new(text.split_once(SPILLED)?.1.trim_end().strip_suffix(READ_IT)?);
    let name = path.file_name()?.to_str().filter(|name| name.starts_with(&format!("{MESSAGE}-")))?;
    let own = notes_of(id).join(name);
    if own != path {
        return None;
    }
    String::from_utf8(crate::secret::read_private(&own, MOST).ok()??).ok()
}

/// `spill` of text the caller sends `id`, already `as_sent`: past LONG_TEXT the
/// line pointing at the file is what the session reads first, and it says
/// whose the message is as the text would have (`as_sent`).
pub(super) fn spill_sent(caller: &str, id: &str, sent: &str) -> String {
    let typed = spill(Reader(id), sent);
    if typed == sent {
        return typed;
    }
    as_sent(caller, id, &typed)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sent {
    pub ok: bool,
    /// Where the session stood when the text went in (see `state_of`).
    pub state_before: &'static str,
    /// It was working: the text joins the turn in flight or is taken up
    /// after it (a background Codex helper: always after), and `started` says
    /// nothing yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub queued: bool,
    /// Of `queued`, a background Claude Code helper's stdin has it: it takes it in
    /// at its next tool boundary, and this turn's end is the answer.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
    /// The turn it was working on was stopped for this text (`interrupt`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    /// Not typed in yet: a person is typing there, left a draft Luna cannot
    /// put aside, or has a prompt its CLI starts with to answer. Luna types it
    /// in once they send or clear the draft, or have answered; the
    /// answer comes as a notice, or to a `wait`, which waits for that too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// Queued for a helper between turns whose line has every place taken:
    /// its turn starts once one frees, in the order such turns came, and its
    /// end is the answer (background/places.rs).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waits_for_place: bool,
    /// Of `joined`, a Claude Code helper's: the tool call its turn is in,
    /// which the text waits behind (background `waits_behind_tool`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind_tool: Option<BehindTool>,
    /// A turn began on the text within SEND_TIMEOUT. False on a session that
    /// was not working, `taken` says whether its CLI has the text all the same.
    pub started: bool,
    /// No turn was seen to begin, but the text left the composer: the CLI has it,
    /// and sent again it would come twice. Without this, `screen` shows where
    /// the text went.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub taken: bool,
    /// The `afterTurn` for the `wait` that collects the reply: turns over
    /// before the text went in, the one it is queued behind counted for a
    /// background helper whose queue holds the text until that turn ends.
    pub turns_ended: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
}

/// The tool a Claude Code helper's turn is in, which text sent to it waits
/// for: the CLI takes it in at its next tool boundary, however long the tool
/// (a build, a subagent) runs. With what lets the caller cut that short.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BehindTool {
    pub tool: String,
    /// Since the call started: its permission's answer or its task's start
    /// where the CLI's stream says, else the call itself.
    pub since_sec: u64,
    pub hint: &'static str,
}

/// `BehindTool::hint`. An interrupt only asks: the CLI may not stop (the
/// send is then `queued`), and the next turn starts on what was queued
/// before it (control.rs `interrupt`, events.rs `sort_out_untaken`).
const BEHIND_TOOL_HINT: &str =
    "taken in once that tool ends; interrupt: true asks to stop the turn instead, and the next starts on what is queued";

/// What text `qid` sent to helper `id` waits behind, if it is a Claude Code
/// helper in a tool call and the text is still to be taken in.
fn behind_tool(id: &str, qid: &str) -> Option<BehindTool> {
    let (tool, ms) = crate::background::waits_behind_tool(id, qid)?;
    Some(BehindTool { tool, since_sec: ms / 1000, hint: BEHIND_TOOL_HINT })
}

/// What became of text typed into a session, its Enter sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Typed {
    /// A turn was on: the CLI queues it, and nothing here can tell when it is
    /// taken up.
    Queued,
    /// A turn began on it.
    Started,
    /// No turn was seen to begin, but the CLI has it: its composer is empty
    /// again, or the session has gone since, as on `/exit`.
    Taken,
    /// Nothing says that the CLI has it: it stands in the composer still, or
    /// something else is on the screen.
    Unsure,
}

/// Whether `shown`, what a composer holds, is `text` as typed into it:
/// `as_typed`, what it held right before the first Enter; or the text, wherever
/// its lines wrap; or, drawn only since that Enter, the one mark a CLI puts for a
/// long paste.
fn still_holds(shown: &str, as_typed: Option<&str>, text: &str) -> bool {
    let solid = |s: &str| s.split_whitespace().collect::<String>();
    let paste = shown.strip_prefix("[Pasted ").and_then(|rest| rest.strip_suffix(']')).is_some_and(|mark| !mark.contains(']'));
    let late = as_typed.is_none_or(str::is_empty);
    !shown.is_empty() && (as_typed == Some(shown) || solid(shown) == solid(text) || (paste && late))
}

/// Types text into a session and presses Enter after it; returns what became
/// of it. Ok(None): a prompt the CLI starts with came up once the text was
/// in, and no Enter went (`enter_would_answer`). `hold` has kept a person's keys back since before the last look at
/// the session, and does until the Enter: one landing in between would go out with
/// the text. They go on after it, into an empty composer.
pub(super) fn type_in(
    pty: &crate::pty::PtyManager,
    id: &str,
    text: &str,
    turn_before: Option<crate::activity::Turn>,
    baseline: u32,
    hold: crate::pty::KeyHold,
) -> Result<Option<Typed>, String> {
    // Every text Luna types goes through here or `stash_and_type`: none of it
    // as keys, whoever wrote it and whenever it was kept.
    plain_text(text)?;
    // The gate first, so a text is never pasted and its Enter then refused; and
    // once in, the whole of it goes, whatever a power-off decides meanwhile.
    // An update's stop refuses it too (`crate::starts`): a notice stays owed,
    // a send is held, for once the gate opens again.
    crate::starts::open_or_refuse(id)?;
    let typing = crate::power::typing()?;
    let turn_before = turn_on(pty, id, turn_before);
    let keys_at = pty.typed_at_ms(id);
    pty.paste_in(id, text, &typing)?;
    if pty.types_keys(id) {
        let blind = (ENTER_GAP + KEY_EVENT_TIME * text.chars().count() as u32).min(KEYS_TAKEN_WAIT);
        if !taken_in(|| pty.composer(id).map(|c| c.text), ENTER_GAP, blind, KEYS_TAKEN_WAIT) {
            crate::log::warn(
                "agents",
                &format!("{}: the text typed in did not settle in the composer; Enter goes all the same", label(id)),
            );
        }
    } else {
        std::thread::sleep(ENTER_GAP);
    }
    if enter_would_answer(pty, id) {
        crate::log::warn("agents", &format!("{}: a prompt its CLI starts with came up; no Enter after the text", label(id)));
        return Ok(None);
    }
    let as_typed = pty.composer_text(id);
    pty.write_in(id, b"\r", &typing)?;
    drop(typing);
    drop(hold);
    // Only an idle session is expected to start now.
    if turn_before == Some(crate::activity::Turn::Busy) {
        return Ok(Some(Typed::Queued));
    }
    if await_start(pty, id, text, baseline, ENTER_RETRY) {
        return Ok(Some(Typed::Started));
    }
    // An Enter the CLI missed gets another where the text still stands: not a
    // dialog come up since, which it would answer, nor a draft, which it would
    // send. A person's next key waits while this looks. The session gone since,
    // as on `/exit`, took the text; there is just no turn to wait for.
    let Some(again) = pty.hold_keys(id) else { return Ok(Some(Typed::Taken)) };
    if enter_would_answer(pty, id) {
        return Ok(Some(Typed::Unsure));
    }
    let holds = || pty.composer_text(id).is_some_and(|shown| still_holds(&shown, as_typed.as_deref(), text));
    if pty.typed_at_ms(id) == keys_at && holds() {
        // Gated as the first was: a power-off or an update's stop under way
        // sends no second Enter.
        let Some(retry) = Some(()).filter(|()| crate::starts::open(id)).and_then(|()| crate::power::typing().ok()) else {
            return Ok(Some(Typed::Unsure));
        };
        if pty.write_in(id, b"\r", &retry).is_err() {
            return Ok(Some(Typed::Taken));
        }
    }
    drop(again);
    if await_start(pty, id, text, baseline, SEND_TIMEOUT.saturating_sub(ENTER_RETRY)) {
        return Ok(Some(Typed::Started));
    }
    Ok(Some(no_turn_seen(pty, id, text, keys_at)))
}

/// What to say of text no turn was seen to begin on. An empty composer has let
/// it go to the CLI, if no person's key emptied it and the CLI did not turn it
/// down.
fn no_turn_seen(pty: &crate::pty::PtyManager, id: &str, text: &str, keys_at: u64) -> Typed {
    let gone = pty.composer_text(id).is_some_and(|shown| shown.is_empty()) && pty.typed_at_ms(id) == keys_at;
    if !pty.alive(id) || (gone && !unknown_command(pty, id, text)) {
        Typed::Taken
    } else {
        Typed::Unsure
    }
}

/// What text sent to a session that is not the caller's opens with: whose words
/// they are, which that session would otherwise take for its user's.
pub(super) fn from_line(caller: &str) -> String {
    format!("[From session {caller} via Luna]")
}

/// Text as it goes into `id`: as written, into the caller's own helper, which
/// knows its parent's voice; into any other session after `from_line`, on the
/// same line, so the transcript keeps whose it was too.
pub(super) fn as_sent(caller: &str, id: &str, text: &str) -> String {
    if is_mine(caller, id) {
        text.to_string()
    } else {
        format!("{} {text}", from_line(caller))
    }
}

/// Puts text into the session and reports whether a turn began: a helper's
/// queue takes it as a message, a chat's terminal as typed text. With
/// `interrupt` the turn in flight, and any prompt it is stopped on, is cut short
/// first (its process stopped), and the text is the next turn rather than one
/// queued after it: only in the caller's own helpers, as stopping a turn ends
/// work and dismisses a question that is someone else's to answer.
/// `key`: the `requestKey` it came with, which notices name its answer by;
/// `reply`: whether it asks for one, as one that does not wakes the caller only
/// for a status word, ask, or failure.
pub fn send(caller: &str, id: &str, text: &str, interrupt: bool, key: Option<&str>, reply: bool) -> Result<Sent, String> {
    authorize_send(caller, id)?;
    let mine = is_mine(caller, id);
    if interrupt && !mine {
        return Err(format!(
            "interrupt only stops sessions you spawned, directly or through a helper; {id} is not one. Send without \
             interrupt: the text is queued after its turn"
        ));
    }
    let pty = crate::pty::manager();
    let background = crate::background::has(id);
    if !live(pty, id) {
        return Err(format!("session {id} is not running"));
    }
    plain_text(text)?;
    command_reach_now(caller, id, text)?;
    // Checked as written: a `/` or `!` the line would hide is refused all the same.
    let text = &as_sent(caller, id, text);
    // Before anything is read of a chat: what is going in now may be a notice,
    // and the chat busy on it by the time this text's turn comes. Not there in
    // time, the text is held like any other (`hold`), and goes in when it can.
    let terminal = if background { None } else { TypingInto::wait_for(id, TYPING_WAIT) };
    let (state_before, ask) = state_of(id);
    // The person's to answer, and in the way of any text until then: it is
    // held, whether or not the prompt reads as an ask.
    let at_start = !background && at_start_prompt(pty, id);
    if let Some(a) = ask.as_ref().filter(|a| a.blocking && !interrupt && !at_start) {
        let way_out = if mine { ", or send with interrupt: true to dismiss it" } else { "; its own chat or the user may" };
        return Err(format!(
            "session {id} is on a {}: typed text would land in its dialog. Answer it with luna_session_answer{way_out}",
            a.kind
        ));
    }
    let before = crate::activity::turn_state(id);
    let mut baseline = before.map(|t| t.turns_ended).unwrap_or(0);
    if background {
        // Queued, it would wait for the file with nobody told.
        crate::starts::settings_known()?;
        // Taken before the text goes in: a turn it starts may be over, and
        // written, by the time the call returns.
        let cursor = send_cursor(id);
        // And this, for the debt below: the person may take the helper over
        // once the text is in, which takes it back out (handover.rs).
        let handovers = handovers_of(id);
        use crate::background::{Placed, PublishingRequest, Queued};
        let q = Queued::new(Some(caller.into()), text.clone());
        let publishing = PublishingRequest::begin(&q);
        let place = || {
            if !interrupt {
                return crate::background::send_tracked(id, q).map(|(placed, qid)| (placed, false, qid));
            }
            let i = crate::background::interrupt(id, q)?;
            let placed = if i.waits {
                Placed::Waits
            } else if i.queued {
                Placed::Queued
            } else {
                Placed::Started
            };
            Ok((placed, i.stopped, i.id))
        };
        #[cfg(test)]
        super::test_support::reached("send cleared", caller);
        let placed = place();
        // Deleted since this send began: `forget` may have looked for its text
        // before this was there.
        if !super::registry::is_known(caller) {
            crate::background::sender_gone(caller);
        }
        let (placed, interrupted, qid) = placed?;
        #[cfg(test)]
        super::test_support::reached("send placed", caller);
        let (queued, joined) = (placed != Placed::Started, placed == Placed::Joined);
        // Its turn waits for a place on its line: no turn runs before it, so
        // the answer still ends the next one.
        let waits_for_place = placed == Placed::Waits;
        // The turn it was on ends before the one this text starts, and is
        // counted: the answer ends the turn after that. Text that joined that
        // turn is answered by its end.
        if placed == Placed::Queued || interrupted {
            baseline += 1;
        }
        if !owe_sent(caller, id, baseline, cursor, Some(handovers), &Asked { text, key, reply }, (queued, Some(qid.clone()), false)) {
            if !reg().lock().unwrap_or_else(|e| e.into_inner()).known.contains_key(id) {
                return Err(format!("{id} was deleted as this was sent: nothing will answer it"));
            }
            return Err(format!(
                "the person took {id} over as their own chat as this was sent: the text did not go in, and your next notice \
                 says where it is"
            ));
        }
        drop(publishing);
        // Queued, it may have gone onto the stdin of the process running
        // since, ahead of the debt (background/events.rs `feed_queued`), and
        // that process be over already: the debt ends with that process then.
        if placed == Placed::Queued {
            if let Some(n) = crate::agents::moved_onto_stdin(id, std::slice::from_ref(&qid)) {
                baseline = baseline.min(n);
            }
        }
        seen(caller, id, baseline);
        // What it waits behind, unless the caller has already asked to cut
        // that short. Text queued, not joined, waits for the turn's end.
        let behind_tool = if !interrupt && placed == Placed::Joined { behind_tool(id, &qid) } else { None };
        return Ok(Sent {
            ok: true,
            state_before,
            queued,
            joined,
            interrupted,
            held: false,
            waits_for_place,
            behind_tool,
            started: !queued,
            taken: false,
            turns_ended: baseline,
            screen: None,
        });
    }
    // Only a helper is ever the caller's own, and helpers have no terminal.
    if interrupt {
        return Err(format!("{id} is a chat of the person's: interrupt stops only a helper's turn"));
    }
    if still_starting(pty, id) {
        return Err(format!(
            "session {id} has not come up yet (its terminal is still blank), so typed text would be lost; send it again shortly"
        ));
    }
    // Text typed now would land in the middle of what a person is typing, or
    // go out with a draft they left: it waits for them (`deliver_held`),
    // unless the draft can be put aside (`type_text`).
    let typing = pty.typed_ago_ms(id).is_some_and(|ms| ms < SEND_TYPING_MS);
    // Under the notifier's exclusion for the chat: a handover started since
    // the look above waits for this text, or the text is held.
    let going = if typing || at_start || terminal.is_none() { None } else { crate::agents::notifier::going_into(id) };
    // The start gate closed (an update's stop, a power-off), nothing is typed
    // and the text is held, as for a draft, to go in once it opens.
    let typed = if going.is_none() || !crate::starts::open(id) {
        None
    } else {
        match put_in(caller, id, &spill_sent(caller, id, text), before, baseline, key, reply) {
            Err(e) if crate::starts::refused(&e) => None,
            typed => typed?,
        }
    };
    drop(going);
    let Some(sent) = typed else {
        hold(caller, id, text, key, reply)?;
        return Ok(Sent {
            ok: true,
            state_before,
            queued: false,
            joined: false,
            interrupted: false,
            held: true,
            waits_for_place: false,
            behind_tool: None,
            started: false,
            taken: false,
            turns_ended: baseline,
            screen: None,
        });
    };
    Ok(Sent { state_before, ..sent })
}

/// Types a caller's text into a chat and owes the caller the answer; None when
/// a person's draft is in the way and stays there.
pub(super) fn put_in(
    caller: &str,
    id: &str,
    text: &str,
    before: Option<crate::activity::TurnState>,
    baseline: u32,
    key: Option<&str>,
    reply: bool,
) -> Result<Option<Sent>, String> {
    // Held text too comes through here, typed long after it was taken.
    command_reach_now(caller, id, text)?;
    let pty = crate::pty::manager();
    let turn_before = before.map(|t| t.turn);
    let asked = turn_on(pty, id, turn_before) == Some(crate::activity::Turn::Waiting);
    // Before the text goes in: `type_in` waits for the turn to start, and a
    // short one is over, and written, by then.
    let cursor = send_cursor(id);
    let Some(typed) = type_text(pty, id, text, &[], turn_before, baseline)? else { return Ok(None) };
    let (queued, started) = (typed == Typed::Queued, typed == Typed::Started);
    if asked {
        reg().lock().unwrap_or_else(|e| e.into_inner()).answered.insert((caller.to_string(), id.to_string()), now_ms());
    }
    let screen = (!started && !queued).then(|| screen_of(pty, id)).flatten();
    // The count before the text went in: the reply to it ends the next
    // turn, which the caller has not seen even if it is already over. Typed
    // mid-turn, that is the turn running now or the one the CLI starts on
    // the text after it, whichever the CLI makes of it (QUEUED_GRACE_MS).
    seen(caller, id, baseline);
    owe_sent(caller, id, baseline, cursor, None, &Asked { text, key, reply }, (queued, None, started));
    Ok(Some(Sent {
        ok: true,
        state_before: "",
        queued,
        joined: false,
        interrupted: false,
        held: false,
        waits_for_place: false,
        behind_tool: None,
        started,
        taken: typed == Typed::Taken,
        turns_ended: baseline,
        screen,
    }))
}

/// Types text in as a prompt (`type_in`) — around a person's draft where
/// there is one and the CLI can put it aside (`stash_and_type`). Ok(None):
/// a draft or a prompt the CLI starts with (`at_start_prompt`) is in the way,
/// and nothing was sent. A notice's job footers
/// (`jobs`) are read again right before the paste (`with_fresh_jobs`), the
/// draft put aside first.
pub(super) fn type_text(
    pty: &crate::pty::PtyManager,
    id: &str,
    text: &str,
    jobs: &[crate::background::JobFooter],
    turn_before: Option<crate::activity::Turn>,
    baseline: u32,
) -> Result<Option<Typed>, String> {
    let hold = pty.hold_keys(id).ok_or("no such session")?;
    if start_prompt_comes(pty, id) {
        return Ok(None);
    }
    if pty.can_type(id) {
        return type_in(pty, id, &fresh_jobs(text, jobs), turn_before, baseline, hold);
    }
    if !puts_draft_aside(pty.provider(id)) {
        return Ok(None);
    }
    stash_and_type(pty, id, text, jobs, turn_before, baseline, hold)
}

/// `text` with its job footers as the jobs hold now; as it was where there
/// are none, or where what they hold would not go in as plain text.
fn fresh_jobs(text: &str, jobs: &[crate::background::JobFooter]) -> String {
    if jobs.is_empty() {
        return text.to_string();
    }
    let fresh = crate::background::with_fresh_jobs(text, jobs);
    if plain_text(&fresh).is_ok() {
        fresh
    } else {
        text.to_string()
    }
}

/// Whether the CLI puts a draft aside and brings it back: Claude Code does
/// (Ctrl+S). Codex 0.169's keymap has no such action (`keymap.rs`: Tab queues
/// the draft itself for after the running turn; Ctrl+S is the next match of
/// the history search), and a draft that leaves the composer by other keys (a
/// line cut, a whole buffer selected) does not come back with its pastes and
/// images. So a Codex chat's draft is never typed over: the text is held until
/// the composer is empty (held.rs `deliver_held`, notifier/mod.rs
/// `notice_readiness`).
pub(super) fn puts_draft_aside(provider: Option<Provider>) -> bool {
    provider == Some(Provider::Claude)
}

/// Claude Code puts a draft aside on Ctrl+S and brings it back, pastes and
/// images and all, when the next prompt goes (a toast, "Draft restored" up
/// to 2.1.325 and "draft restored" from 2.1.330 on): Luna's text goes in
/// between, the person's keys held back meanwhile. Not when a draft is aside
/// already (its mark over the composer, `pty::read_composer`) — the CLI keeps
/// one, and another Ctrl+S on text replaces it, and it is lost —
/// nor when the composer will not read or does not empty, nor while the
/// person's editor may have the draft: Ok(None), and the draft is where it
/// was.
fn stash_and_type(
    pty: &crate::pty::PtyManager,
    id: &str,
    text: &str,
    jobs: &[crate::background::JobFooter],
    turn_before: Option<crate::activity::Turn>,
    baseline: u32,
    hold: crate::pty::KeyHold,
) -> Result<Option<Typed>, String> {
    plain_text(text)?;
    if pty.may_be_in_editor(id) || !pty.composer(id).is_some_and(|c| !c.text.is_empty() && !c.stashed) {
        return Ok(None);
    }
    // The gate before the draft is put aside, and the whole dance one piece of
    // work for a power-off: a refusal half way would leave the draft stashed
    // and the text pasted unsent.
    crate::starts::open_or_refuse(id)?;
    let typing = crate::power::typing()?;
    let turn_before = turn_on(pty, id, turn_before);
    let keys_at = pty.typed_at_ms(id);
    let count = pty.draft_count(id);
    let until = |timeout: std::time::Duration, ok: &dyn Fn(crate::pty::Composer) -> bool| {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if pty.composer(id).is_some_and(ok) {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    };
    pty.write_in(id, b"\x13", &typing)?;
    let marked = |c: crate::pty::Composer| c.text.is_empty() && c.stashed;
    // A CLI slow to redraw gets as long again to empty the composer, and then
    // a moment for its mark: a draft put aside late is aside all the same,
    // and Luna's text goes on as if it were on time.
    let aside = until(STASH_WAIT, &marked) || (until(STASH_WAIT, &|c| c.text.is_empty()) && until(MARK_WAIT, &marked));
    if !aside {
        // Gone from the composer with no mark of the stash: Ctrl+S again on
        // the empty composer brings a stashed draft back, and does nothing to
        // an empty one. Never on text: it would stash that over the draft,
        // which would be lost. A draft still in the composer is left be.
        if pty.composer(id).is_some_and(|c| c.text.is_empty()) {
            pty.write_in(id, b"\x13", &typing)?;
            if !until(STASH_WAIT, &|c| !c.text.is_empty()) {
                // It comes back with the next prompt sent, the CLI's way.
                crate::log::warn("agents", &format!("{}: the draft Luna put aside did not come back", label(id)));
            }
        }
        crate::log::warn("agents", &format!("{}: Ctrl+S did not put the draft aside; the text waits", label(id)));
        return Ok(None);
    }
    let text = &fresh_jobs(text, jobs);
    pty.paste_in(id, text, &typing)?;
    std::thread::sleep(ENTER_GAP);
    pty.write_in(id, b"\r", &typing)?;
    // The draft coming back is the CLI taking the text.
    let back = |c: crate::pty::Composer| !c.stashed;
    let mut restored = until(ENTER_RETRY, &back);
    // Luna's own text still sitting there, word for word, takes another
    // Enter; anything else may be the draft back, its mark not gone yet.
    if !restored && pty.composer(id).is_some_and(|c| c.stashed && words(&c.text) == words(text)) {
        pty.write_in(id, b"\r", &typing)?;
        restored = until(ENTER_RETRY, &back);
    }
    if !restored && pty.composer(id).is_some_and(|c| c.stashed && c.text.is_empty()) {
        pty.write_in(id, b"\x13", &typing)?;
        restored = until(STASH_WAIT, &back);
    }
    if restored {
        pty.set_draft(id, count);
    } else {
        crate::log::warn("agents", &format!("{}: the draft Luna put aside did not come back", label(id)));
    }
    drop(typing);
    drop(hold);
    // A turn as `type_in` judges one, without its second Enter: that one
    // would send the draft.
    if turn_before == Some(crate::activity::Turn::Busy) {
        return Ok(Some(Typed::Queued));
    }
    if await_start(pty, id, text, baseline, SEND_TIMEOUT.saturating_sub(ENTER_RETRY)) {
        return Ok(Some(Typed::Started));
    }
    // The draft back in the composer is the CLI having taken the text.
    Ok(Some(if restored { Typed::Taken } else { no_turn_seen(pty, id, text, keys_at) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::admission::command_reach_now;
    use crate::agents::registry::{register, DEV_CALLER};
    use crate::agents::teardown::forget;

    /// The composer as Codex draws it while it takes key events in: empty
    /// until the paste is through, then the paste, which then stays.
    fn composer_over<'a>(states: &'a [(u64, Option<&'a str>)]) -> impl FnMut() -> Option<String> + 'a {
        let begun = std::time::Instant::now();
        move || {
            let at = begun.elapsed().as_millis() as u64;
            states.iter().rev().find(|(from, _)| at >= *from).and_then(|(_, s)| s.map(str::to_owned))
        }
    }

    #[test]
    fn enter_waits_until_the_composer_has_taken_the_text_in() {
        let ms = std::time::Duration::from_millis;
        // Empty for 600 ms, the paste then: taken in once it stood for the
        // quiet time, well past where a fixed gap would have pressed Enter.
        let begun = std::time::Instant::now();
        let states = [(0, Some("")), (600, Some("[Pasted Content 7830 chars]"))];
        assert!(taken_in(composer_over(&states), ms(200), ms(5_000), ms(5_000)));
        assert!(begun.elapsed() >= ms(800), "{:?}", begun.elapsed());
        // Text still coming in moves the wait along with it.
        let begun = std::time::Instant::now();
        let states = [(0, Some("a")), (150, Some("ab")), (300, Some("abc"))];
        assert!(taken_in(composer_over(&states), ms(200), ms(5_000), ms(5_000)));
        assert!(begun.elapsed() >= ms(500), "{:?}", begun.elapsed());
        // Never taken in: false at the limit.
        let begun = std::time::Instant::now();
        assert!(!taken_in(composer_over(&[(0, Some(""))]), ms(100), ms(5_000), ms(500)));
        assert!(begun.elapsed() >= ms(500) && begun.elapsed() < ms(2_000), "{:?}", begun.elapsed());
        // No composer to read: false after the blind wait, not the limit.
        let begun = std::time::Instant::now();
        assert!(!taken_in(composer_over(&[(0, None)]), ms(100), ms(300), ms(5_000)));
        assert!(begun.elapsed() >= ms(300) && begun.elapsed() < ms(2_000), "{:?}", begun.elapsed());
    }

    #[test]
    fn a_notice_goes_around_a_claude_draft_and_waits_for_a_codex_one() {
        assert!(puts_draft_aside(Some(Provider::Claude)));
        assert!(!puts_draft_aside(Some(Provider::Codex)), "no stash in Codex: its draft is never typed over");
        assert!(!puts_draft_aside(None), "a session that is gone is not typed into");
    }

    /// A draft on its way into the person's editor still shows in a slow
    /// Claude Code: no Ctrl+S goes after the key that sent it there.
    #[test]
    fn no_draft_is_put_aside_while_the_editor_may_have_it() {
        let id = "ty-claude-editor";
        let terminal = crate::pty::notice_terminal(id, Provider::Claude, false);
        let pty = crate::pty::manager();
        let rule = "─".repeat(100);
        terminal.show_output(&format!("\x1b[?2004h\x1b[2J\x1b[3;1H{rule}\x1b[4;1H❯ a draft\x1b[5;1H{rule}\x1b[?25h\x1b[4;10H"));
        let keys = || terminal.input.recv_timeout(std::time::Duration::from_millis(300)).ok();
        crate::pty::write_for(id.into(), "\x07".into(), None, None, None).unwrap();
        assert_eq!(keys().as_deref(), Some("\x07"));
        // Past the pause a message leaves after a person's keys.
        terminal.typed_at(now_ms() - 6_000);
        assert_eq!(pty.composer(id).map(|c| c.text).as_deref(), Some("a draft"));
        assert!(pty.may_be_in_editor(id));
        assert_eq!(type_text(pty, id, "held", &[], None, 1).unwrap(), None);
        assert_eq!(keys(), None, "nothing is typed, Ctrl+S least of all");
        // The key opened nothing: the draft can be put aside again.
        terminal.typed_at(now_ms() - 11_000);
        assert!(!pty.may_be_in_editor(id));
        crate::activity::forget(id);
    }

    /// A prompt a CLI starts with is the person's to answer: a send into the
    /// chat is held and says so, and goes in once the composer is up.
    #[test]
    fn text_waits_for_a_start_up_prompt_to_be_answered() {
        let rule = "─".repeat(60);
        for (id, provider, prompt, composer) in [
            (
                "st-claude",
                Provider::Claude,
                "  Settings Error\r\n\r\n  ❯ 1. Fix with Claude\r\n    2. Exit and fix manually\r\n\r\n  enter to confirm · esc to cancel\x1b[?25l",
                format!("\x1b[3;1H{rule}\x1b[4;1H❯ \x1b[5;1H{rule}\x1b[?25h\x1b[4;3H"),
            ),
            (
                "st-codex",
                Provider::Codex,
                "  Hooks need review\r\n\r\n› 1. Review hooks\r\n  2. Trust all and continue\r\n\r\n  enter confirm · esc skip\x1b[?25l",
                "› \x1b[?25h\x1b[1;3H".to_string(),
            ),
        ] {
            let caller = format!("{id}-caller");
            for (who, tools) in [(caller.as_str(), true), (id, false)] {
                register(who, provider, "C:\\p", "C:\\acc\\one", None, tools, serde_json::json!({}));
            }
            let _sweep = crate::agents::test_support::sweep_only(&[id]);
            let terminal = crate::pty::notice_terminal(id, provider, false);
            let pty = crate::pty::manager();
            let spawned = pty.probe(id).unwrap().spawned_at_ms;
            let quiet = || assert!(terminal.input.recv_timeout(std::time::Duration::from_millis(600)).is_err(), "{id}: nothing is typed");
            terminal.show_output(&format!("\x1b[2J\x1b[H{prompt}"));
            // As last read, and before any read of a CLI started again: its
            // track still has the word of the one before it.
            for read_of in [spawned, spawned - 1] {
                crate::activity::started_for_test(id, read_of, crate::pty::AtStart::Held);
                assert!(at_start_prompt(pty, id), "{id}");
                assert_eq!(type_text(pty, id, "a notice", &[], None, 0), Ok(None), "{id}");
            }
            crate::activity::started_for_test(id, spawned, crate::pty::AtStart::Held);
            assert!(!has_started(pty, id, 0), "{id}: a prompt it starts with is no turn begun");
            let sent = send(&caller, id, "hello", false, None, true).unwrap();
            assert!(sent.held && !sent.started && !sent.queued, "{id}");
            quiet();
            crate::agents::held::deliver_held(pty);
            assert!(crate::agents::held::is_held(&caller, id), "{id}: held for as long as the prompt stands");
            quiet();
            // Answered, the CLI on its way to its composer: not yet.
            terminal.show_output("\x1b[2J\x1b[H  Loading");
            crate::agents::held::deliver_held(pty);
            quiet();
            // Nor once a read has found it there, off the prompt.
            crate::activity::started_for_test(id, spawned, crate::pty::AtStart::Neither);
            crate::agents::held::deliver_held(pty);
            quiet();
            assert!(crate::agents::held::is_held(&caller, id), "{id}: held until the composer shows");
            terminal.show_output(&format!("\x1b[2J\x1b[H{composer}"));
            assert!(!at_start_prompt(pty, id), "{id}");
            crate::agents::held::deliver_held(pty);
            assert!(!crate::agents::held::is_held(&caller, id), "{id}: in, once answered");
            let typed: String = terminal.input.try_iter().collect();
            assert!(typed.contains("hello") && typed.ends_with('\r'), "{id}: {typed:?}");
            drop(terminal);
            crate::activity::forget(id);
            for who in [id, caller.as_str()] {
                forget(who);
            }
        }
    }

    /// A CLI at its composer that has said nothing yet is in no turn: an Enter it
    /// missed goes again, and the text counts as taken once it is.
    #[test]
    fn an_enter_missed_by_a_cli_not_heard_from_goes_again() {
        use crate::activity::Turn;
        let rule = "─".repeat(60);
        for (id, provider, composer) in [
            ("me-claude", Provider::Claude, format!("\x1b[2J\x1b[3;1H{rule}\x1b[4;1H❯ hello\x1b[5;1H{rule}\x1b[?25h\x1b[4;8H")),
            ("me-codex", Provider::Codex, "\x1b[2J\x1b[H› hello\x1b[?25h\x1b[1;8H".to_string()),
        ] {
            let terminal = crate::pty::notice_terminal(id, provider, false);
            let pty = crate::pty::manager();
            let key = || terminal.input.recv_timeout(std::time::Duration::from_secs(10)).ok();
            terminal.show_output(&composer.replace("hello", "").replace(";8H", ";3H"));
            // As last read: on its way to the composer it now shows.
            crate::activity::started_for_test(id, pty.probe(id).unwrap().spawned_at_ms, crate::pty::AtStart::Neither);
            let turn = crate::activity::turn_state(id).map(|t| t.turn);
            assert_eq!(turn, Some(Turn::Busy), "{id}: not known");
            // No turn ends past this count: only the screen can tell of one.
            let typing = std::thread::spawn(move || type_text(pty, id, "hello", &[], turn, 9));
            assert_eq!(key().as_deref(), Some("hello"), "{id}");
            assert_eq!(key().as_deref(), Some("\r"), "{id}");
            terminal.show_output(&composer);
            assert_eq!(key().as_deref(), Some("\r"), "{id}: the text still sits there");
            terminal.show_output("\x1b[2J\x1b[H  Working (1s • esc to interrupt)");
            assert_eq!(typing.join().unwrap(), Ok(Some(Typed::Started)), "{id}");
            drop(terminal);
            crate::activity::forget(id);
        }
    }

    /// The second Enter goes to Luna's text and to nothing that has come in its
    /// place, and the caller hears what became of the text.
    #[test]
    fn a_second_enter_goes_only_where_the_text_still_stands() {
        fn composer(provider: Provider, holds: &str) -> String {
            let (rule, at) = ("─".repeat(60), 3 + holds.chars().count());
            match provider {
                Provider::Claude => format!("\x1b[2J\x1b[3;1H{rule}\x1b[4;1H❯ {holds}\x1b[5;1H{rule}\x1b[?25h\x1b[4;{at}H"),
                Provider::Codex => format!("\x1b[2J\x1b[H› {holds}\x1b[?25h\x1b[1;{at}H"),
            }
        }
        const DIALOG: &str =
            "\x1b[2J\x1b[H  Switch the model?\r\n\r\n❯ 1. Yes\r\n  2. No\r\n\r\n  enter to confirm · esc to cancel\x1b[?25l";
        let one = |provider: Provider, case: &str| {
            let id = format!("se-{}-{case}", if provider == Provider::Claude { "claude" } else { "codex" });
            let terminal = crate::pty::notice_terminal(&id, provider, false);
            let pty = crate::pty::manager();
            terminal.show_output(&composer(provider, ""));
            let typing = std::thread::spawn({
                let id = id.clone();
                // No turn ends past this count.
                move || type_text(pty, &id, "hello", &[], Some(crate::activity::Turn::Idle), 9)
            });
            let key = |wait: u64| terminal.input.recv_timeout(std::time::Duration::from_secs(wait)).ok();
            assert_eq!(key(10).as_deref(), Some("hello"), "{id}");
            assert_eq!(key(10).as_deref(), Some("\r"), "{id}");
            let (shows, again, outcome) = match case {
                "text" => (composer(provider, "hello"), Some("\r"), Typed::Unsure),
                "unseen" => (composer(provider, "hello").replace("\x1b[?25h", "\x1b[?25l"), Some("\r"), Typed::Unsure),
                "taken" => (composer(provider, ""), None, Typed::Taken),
                "draft" => (composer(provider, "a draft"), None, Typed::Unsure),
                _ => (DIALOG.to_string(), None, Typed::Unsure),
            };
            terminal.show_output(&shows);
            let second = key(5);
            // The test terminal clears a Codex composer on Enter.
            terminal.show_output(&shows);
            assert_eq!(second.as_deref(), again, "{id}");
            assert_eq!(typing.join().unwrap(), Ok(Some(outcome)), "{id}");
            assert_eq!(key(0), None, "{id}: and no third");
            crate::activity::forget(&id);
        };
        std::thread::scope(|s| {
            for case in ["text", "taken", "draft", "dialog"] {
                for provider in Provider::ALL {
                    s.spawn(move || one(provider, case));
                }
            }
            // As Claude Code draws it in a pane without the focus.
            s.spawn(move || one(Provider::Claude, "unseen"));
        });
    }

    #[test]
    fn a_composer_is_told_to_hold_the_text_typed_into_it() {
        let long = "[From session a via Luna] one two\nthree";
        assert!(still_holds("[From session a via\nLuna] one tw\no\nthree", None, long), "wrapped");
        assert!(still_holds("two\nthree", Some("two\nthree"), long), "its end, in a short pane");
        assert!(still_holds("[Pasted text #1 +29 lines]", None, long));
        assert!(still_holds("[Pasted Content 3500 chars]", None, long));
        assert!(!still_holds("[Pasted text #1 +29 lines]", Some("two"), long), "another's");
        for other in ["", "a draft", "see [Pasted text #1 +29 lines]", "[Pasted text #1 +2 lines] and [Pasted text #2 +3 lines]"] {
            assert!(!still_holds(other, Some("two"), long), "{other:?}");
        }
    }

    /// The word of a CLI killed on a permission, and of a prompt answered since,
    /// is none of the one at its composer now.
    #[test]
    fn a_word_from_before_the_composer_is_no_turn() {
        use crate::activity::Turn;
        let id = "wb-claude";
        let terminal = crate::pty::notice_terminal(id, Provider::Claude, false);
        let pty = crate::pty::manager();
        let rule = "─".repeat(60);
        let spawned = pty.probe(id).unwrap().spawned_at_ms;
        crate::activity::started_for_test(id, spawned, crate::pty::AtStart::Held);
        terminal.show_output("\x1b[2J\x1b[H  Loading");
        assert_eq!(turn_on(pty, id, Some(Turn::Waiting)), Some(Turn::Waiting), "at work, for all that shows");
        terminal.show_output(&format!("\x1b[2J\x1b[3;1H{rule}\x1b[4;1H❯ \x1b[5;1H{rule}\x1b[?25h\x1b[4;3H"));
        for read_of in [spawned - 1, spawned] {
            crate::activity::started_for_test(id, read_of, crate::pty::AtStart::Held);
            assert_eq!(turn_on(pty, id, Some(Turn::Waiting)), Some(Turn::Idle));
        }
        crate::activity::between_turns_for_test(id);
        assert_eq!(turn_on(pty, id, Some(Turn::Waiting)), Some(Turn::Waiting), "heard from since");
        drop(terminal);
        crate::activity::forget(id);
    }

    /// Codex paints its composer on the way to its review of hooks, and that may
    /// come up at any moment until the CLI is heard from: no text goes into a
    /// composer that does not stand, and no Enter into the review.
    #[test]
    fn a_start_up_prompt_that_comes_up_late_gets_no_enter() {
        const REVIEW: &str =
            "\x1b[2J\x1b[H  Hooks need review\r\n\r\n› 1. Review hooks\r\n  2. Trust all and continue\r\n\r\n  enter confirm · esc skip\x1b[?25l";
        let second = std::time::Duration::from_secs(1);
        for (id, after, outcome) in
            [("sl-flash", None, Ok(None)), ("sl-enter", Some("hello"), Ok(None)), ("sl-retry", Some("\r"), Ok(Some(Typed::Unsure)))]
        {
            let terminal = crate::pty::notice_terminal(id, Provider::Codex, false);
            let pty = crate::pty::manager();
            crate::activity::started_for_test(id, pty.probe(id).unwrap().spawned_at_ms, crate::pty::AtStart::Prompt);
            assert!(!at_start_prompt(pty, id), "{id}: the composer shows");
            let typing = std::thread::spawn(move || type_text(pty, id, "hello", &[], None, 9));
            let mut typed = String::new();
            match after {
                None => std::thread::sleep(std::time::Duration::from_millis(60)),
                Some(key) => {
                    while !typed.ends_with(key) {
                        typed.push_str(&terminal.input.recv_timeout(5 * second).expect(id));
                    }
                }
            }
            terminal.show_output(REVIEW);
            assert_eq!(typing.join().unwrap(), outcome, "{id}");
            let before = typed.len();
            typed.extend(terminal.input.try_iter());
            assert!(!typed[before..].contains('\r'), "{id}: {typed:?}");
            assert_eq!(typed.is_empty(), after.is_none(), "{id}: {typed:?}");
            drop(terminal);
            crate::activity::forget(id);
        }
    }

    #[test]
    fn one_at_a_time_is_typed_into_a_session() {
        let first = TypingInto::claim("ty-chat").expect("nobody is typing into it");
        assert!(TypingInto::under_way("ty-chat"));
        assert!(TypingInto::claim("ty-chat").is_none(), "a notice and a held send would land in each other");
        assert!(TypingInto::claim("ty-other").is_some(), "another session is another matter");
        drop(first);
        assert!(!TypingInto::under_way("ty-chat"));
        assert!(TypingInto::claim("ty-chat").is_some());
    }

    #[test]
    fn a_tool_call_waits_its_turn_at_a_terminal() {
        use std::time::{Duration, Instant};
        let notice = TypingInto::claim("tw-chat").expect("nobody is typing into it");
        // As a send finds it with a notice going in.
        assert!(TypingInto::wait_for("tw-chat", Duration::from_millis(60)).is_none(), "not in time: it is held, not typed over the notice");
        let send = std::thread::spawn(|| {
            let started = Instant::now();
            let got = TypingInto::wait_for("tw-chat", Duration::from_secs(10)).expect("its turn comes");
            (started.elapsed(), got)
        });
        std::thread::sleep(Duration::from_millis(200));
        assert!(!send.is_finished(), "still behind the notice");
        assert!(TypingInto::claim("tw-chat").is_none(), "and nothing gets in between");
        drop(notice);
        let (waited, got) = send.join().unwrap();
        assert!(waited >= Duration::from_millis(150), "it went in after the notice, not during it");
        assert!(TypingInto::under_way("tw-chat"), "now it is the one typing");
        assert!(TypingInto::wait_for("tw-other", Duration::from_millis(1)).is_some(), "another terminal is another matter");
        drop(got);
        assert!(!TypingInto::under_way("tw-chat"));
    }

    #[test]
    fn an_interrupt_stops_only_the_callers_own() {
        let (claude, codex, none) = ("C:\\acc\\anthropic\\one", "C:\\acc\\openai\\two", serde_json::json!({}));
        let background = serde_json::json!({ "background": true });
        register("ir-me", Provider::Claude, "C:\\p", claude, None, true, none.clone());
        // A person's chats, one of each provider, and their helpers: one
        // working in the background and stopped on a question of its own.
        register("ir-chat", Provider::Claude, "C:\\p", claude, None, true, none.clone());
        register("ir-codex-chat", Provider::Codex, "C:\\p", codex, None, false, none.clone());
        register("ir-theirs", Provider::Claude, "C:\\p", claude, Some("ir-chat"), false, background.clone());
        crate::background::take_up_for_test("ir-theirs", "C:\\p", 1, &[], None);
        crate::background::set_running_for_test("ir-theirs");
        crate::background::hold_for_test("ir-theirs");
        register("ir-codex-theirs", Provider::Codex, "C:\\p", codex, Some("ir-codex-chat"), false, background.clone());
        for id in ["ir-chat", "ir-codex-chat"] {
            let e = send("ir-me", id, "drop that and do this", true, None, true).err().unwrap_or_else(|| panic!("{id} was interrupted"));
            assert!(e.contains("interrupt only stops sessions you spawned"), "{id}: {e}");
        }
        // Another chat's helper takes no text from it at all (ADR-0028).
        for id in ["ir-theirs", "ir-codex-theirs"] {
            let e = send("ir-me", id, "drop that and do this", true, None, true).err().unwrap_or_else(|| panic!("{id} was interrupted"));
            assert!(e.contains("only the sessions above it"), "{id}: {e}");
        }
        // Its turn goes on, and its question still waits for whoever owns it.
        assert!(crate::background::ask("ir-theirs").is_some(), "its question was dismissed");
        // Its own helper, either provider, is not refused for being someone else's
        // (here they are simply not running).
        register("ir-mine", Provider::Claude, "C:\\p", claude, Some("ir-me"), false, background.clone());
        register("ir-mine-codex", Provider::Codex, "C:\\p", codex, Some("ir-mine"), false, background);
        for id in ["ir-mine", "ir-mine-codex"] {
            let e = send("ir-me", id, "drop that and do this", true, None, true).err().unwrap();
            assert!(e.contains("is not running"), "{id}: {e}");
        }
        crate::background::remove("ir-theirs");
        for id in ["ir-mine-codex", "ir-mine", "ir-theirs", "ir-codex-theirs", "ir-chat", "ir-codex-chat", "ir-me"] {
            forget(id);
        }
    }

    #[test]
    fn text_to_a_session_not_the_callers_says_whose_it_is() {
        let (claude, none) = ("C:\\acc\\anthropic\\one", serde_json::json!({}));
        let background = serde_json::json!({ "background": true });
        register("ff-me", Provider::Claude, "C:\\p", claude, None, true, none.clone());
        register("ff-chat", Provider::Claude, "C:\\p", claude, None, true, none);
        register("ff-theirs", Provider::Claude, "C:\\p", claude, Some("ff-chat"), false, background.clone());
        register("ff-mine", Provider::Claude, "C:\\p", claude, Some("ff-me"), false, background);
        for id in ["ff-theirs", "ff-mine"] {
            crate::background::take_up_for_test(id, "C:\\p", 1, &[], None);
            crate::background::set_running_for_test(id);
        }
        // Another chat's helper takes text only from above it (ADR-0028); the dev
        // caller, standing in for the person, is the one left to write into it.
        assert!(send("ff-me", "ff-theirs", "the build is green", false, None, true).is_err());
        assert!(send(DEV_CALLER, "ff-theirs", "the build is green", false, None, true).unwrap().queued);
        assert!(send("ff-me", "ff-mine", "the build is green", false, None, true).unwrap().queued);
        assert_eq!(crate::background::queued_for_test("ff-theirs"), ["[From session dev via Luna] the build is green"]);
        assert_eq!(crate::background::queued_for_test("ff-mine"), ["the build is green"], "its own helper knows its parent");
        // A command goes into one's own helper as written, and into another's not.
        assert!(send("ff-me", "ff-mine", "/permissions", false, None, true).unwrap().queued);
        assert!(send("ff-me", "ff-theirs", "/permissions", false, None, true).is_err());
        for id in ["ff-theirs", "ff-mine"] {
            crate::background::remove(id);
        }
        for id in ["ff-theirs", "ff-mine", "ff-chat", "ff-me"] {
            forget(id);
        }
    }

    /// A parent that writes again while its helper's turn waits on its
    /// background work is owed that turn's answer still, though its debt now
    /// counts from the turn its text starts: when the CLI cuts that work off,
    /// the parent hears of it. A caller who wrote only after the cut does not.
    #[test]
    fn a_message_queued_behind_a_cut_off_turn_still_hears_of_the_cut() {
        use crate::agents::owed::{background_stopped_note, hand_over_said, owe_from};
        let (account, none) = ("C:\\acc\\anthropic\\one", serde_json::json!({}));
        // Its parent, a lead, and the chat above that lead, which writes later.
        let (me, later, id) = ("qc-me", "qc-later", "qc-kid");
        register(later, Provider::Claude, "C:\\p", account, None, true, none);
        register(me, Provider::Claude, "C:\\p", account, Some(later), true, serde_json::json!({ "background": true }));
        register(id, Provider::Claude, "C:\\p", account, Some(me), false, serde_json::json!({ "background": true }));
        crate::background::test_helper(id, account, Some("sid"), true);
        // Its spawn's answer is the end of its first turn, which waits on a subagent.
        owe_from(me, id, 0, 0);
        assert!(send(me, id, "and the docs too", false, None, true).unwrap().queued);
        let baseline = || reg().lock().unwrap().owed.get(&(me.to_string(), id.to_string())).map(|o| o.baseline);
        assert_eq!(baseline(), Some(1), "owed from the turn its text starts");
        crate::background::stderr_for_test(
            id,
            "Background tasks still running 3h after the last turn (1 agent: \"docs\"); stopping them. Set CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0 to wait indefinitely.",
        );
        // That turn ends, the queued text starts the next, and another caller writes.
        crate::background::test_turn_ended(id);
        crate::background::set_running_for_test(id);
        assert!(send(later, id, "how is it going?", false, None, true).unwrap().queued);
        assert!(background_stopped_note(me, id).0.is_some(), "the parent is told");
        assert_eq!(background_stopped_note(later, id).0, None, "it wrote after the cut");
        // The answer to the parent's text, at the next turn's end, carries it.
        crate::background::test_turn_ended(id);
        drop(hand_over_said(me, id, 2, None, background_stopped_note(me, id).1));
        assert_eq!(background_stopped_note(me, id).0, None);
        assert!(!crate::background::background_stopped(id), "everyone it concerned has had it");
        crate::background::remove(id);
        for id in [id, me, later] {
            forget(id);
        }
    }

    /// Text for a Claude Code helper in a tool call waits for that call to
    /// end: the result names the tool, since when it has run, and that an
    /// interrupt asks to stop the turn instead. Not for a call of a
    /// subagent's, nor once the call is answered, nor once the CLI has taken
    /// the text in (here between its placing and the result), nor while the
    /// turn's process is gone or being stopped.
    #[test]
    fn a_send_behind_a_running_tool_says_which_and_since_when() {
        use crate::agents::test_support::stop_at;
        use crate::background::claude_event_for_test as event;
        use serde_json::json;
        let (account, none) = ("C:\\acc\\anthropic\\one", json!({}));
        let (me, id) = ("bt-me", "bt-kid");
        register(me, Provider::Claude, "C:\\p", account, None, true, none);
        register(id, Provider::Claude, "C:\\p", account, Some(me), false, json!({ "background": true }));
        crate::background::test_helper(id, account, Some("sid"), true);
        let lines = crate::background::feeding_for_test(id);
        let sent = |text: &str| send(me, id, text, false, None, true).unwrap();
        let calls = |parent: serde_json::Value, ids: &[(&str, &str)]| {
            let content: Vec<_> = ids.iter().map(|(call, name)| json!({ "type": "tool_use", "id": call, "name": name })).collect();
            json!({ "type": "assistant", "parent_tool_use_id": parent, "message": { "model": "claude-haiku", "content": content } })
        };
        let results = |ids: &[&str]| {
            let content: Vec<_> = ids.iter().map(|call| json!({ "type": "tool_result", "tool_use_id": call, "content": "ok" })).collect();
            json!({ "type": "user", "parent_tool_use_id": null, "message": { "role": "user", "content": content } })
        };

        // No tool under way: joined, and nothing to say of a wait.
        let first = sent("first");
        assert!(first.joined && first.behind_tool.is_none());
        assert!(!serde_json::to_string(&first).unwrap().contains("behindTool"));

        // A long Bash call and, later, a subagent beside it: the one running longest.
        event(id, &calls(json!(null), &[("toolu_bash", "Bash")]));
        crate::background::tools_older_for_test(id, 340_000);
        event(id, &calls(json!(null), &[("toolu_agent", "Agent")]));
        event(id, &calls(json!("toolu_agent"), &[("toolu_inner", "Read")]));
        let behind = sent("second").behind_tool.expect("it waits behind the Bash call");
        assert_eq!((behind.tool.as_str(), behind.since_sec), ("Bash", 340));
        let shown = serde_json::to_value(sent("third")).unwrap();
        assert_eq!((shown["behindTool"]["tool"].as_str(), shown["behindTool"]["sinceSec"].as_u64()), (Some("Bash"), Some(340)));
        let hint = shown["behindTool"]["hint"].as_str().unwrap();
        assert!(hint.contains("interrupt: true asks to stop") && !hint.contains("now"), "{hint}");

        // Bash answered: the subagent is what it waits for now.
        event(id, &results(&["toolu_bash"]));
        assert_eq!(sent("fourth").behind_tool.map(|b| b.tool).as_deref(), Some("Agent"));
        // A subagent's own result ends nothing of its parent's.
        let inner = json!([{ "type": "tool_result", "tool_use_id": "toolu_agent" }]);
        event(id, &json!({ "type": "user", "parent_tool_use_id": "toolu_agent", "message": { "content": inner } }));
        assert!(sent("fifth").behind_tool.is_some());
        event(id, &results(&["toolu_agent"]));
        assert!(sent("sixth").behind_tool.is_none(), "between tool calls it takes text at once");

        // Placed behind Bash; before the result is made, Bash ends, the CLI
        // takes the text in and starts a Read: the Read is not its blocker.
        event(id, &calls(json!(null), &[("toolu_bash2", "Bash")]));
        let stop = stop_at("send placed", me);
        let sending = std::thread::spawn(move || send(me, id, "seventh", false, None, true));
        stop.wait();
        let line: serde_json::Value = serde_json::from_str(&lines.try_iter().last().expect("its line, on stdin")).unwrap();
        event(id, &results(&["toolu_bash2"]));
        event(id, &json!({ "type": "user", "isReplay": true, "uuid": line["uuid"] }));
        event(id, &calls(json!(null), &[("toolu_read", "Read")]));
        stop.go();
        let seventh = sending.join().unwrap().unwrap();
        assert!(seventh.joined && seventh.behind_tool.is_none(), "taken in already");
        assert_eq!(sent("eighth").behind_tool.map(|b| b.tool).as_deref(), Some("Read"), "text that came after it waits on it");

        // Its process gone with the call open, its pipes still draining; then
        // a turn Luna is stopping.
        crate::background::run_exited_for_test(id);
        assert!(sent("ninth").behind_tool.is_none(), "it runs nothing any more");
        let _restarted = crate::background::feeding_for_test(id);
        event(id, &calls(json!(null), &[("toolu_bash3", "Bash")]));
        assert!(sent("tenth").behind_tool.is_some());
        crate::background::luna_stopped_for_test(id);
        assert!(sent("eleventh").behind_tool.is_none(), "it is being stopped");

        // A turn's result leaves no call under way.
        let _last = crate::background::feeding_for_test(id);
        event(id, &calls(json!(null), &[("toolu_late", "Bash")]));
        event(id, &json!({ "type": "result", "subtype": "success", "duration_ms": 10 }));
        assert!(sent("twelfth").behind_tool.is_none());
        crate::background::remove(id);
        for id in [id, me] {
            forget(id);
        }
    }

    #[test]
    fn a_long_message_points_at_its_file_in_the_senders_name() {
        let (account, none) = ("C:\\acc\\anthropic\\one", serde_json::json!({}));
        register("sp-me", Provider::Claude, "C:\\p", account, None, true, none.clone());
        register("sp-kid", Provider::Claude, "C:\\p", account, Some("sp-me"), false, none.clone());
        register("sp-chat", Provider::Claude, "C:\\p", account, None, false, none);
        let long = "word ".repeat(LONG_TEXT / 4);
        let file_of = |line: &str| {
            let after = line.split("put it in a file: ").nth(1).unwrap();
            after.split(". Read the whole file").next().unwrap().to_string()
        };
        // To a session not the caller's: the pointer opens as the message would.
        let theirs = spill_sent("sp-me", "sp-chat", &as_sent("sp-me", "sp-chat", &long));
        assert!(theirs.starts_with("[From session sp-me via Luna] This message is"), "{theirs}");
        let file = file_of(&theirs);
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("[From session sp-me via Luna] word"));
        assert_eq!(std::path::Path::new(&file).parent(), Some(notes_of("sp-chat").as_path()), "for who it is sent to alone");
        // Who reads what the chat was told gets the words, and no other file's.
        assert_eq!(spilled("sp-chat", &theirs), std::fs::read_to_string(&file).ok());
        assert_eq!(spilled("sp-kid", &theirs), None, "a file that is another session's");
        let answer = super::super::said::note_file(Reader("sp-chat"), "sp-kid", "an answer to it").unwrap();
        for path in [&answer, &notes_of("sp-chat").join("..").join("sp-chat").join(answer.file_name().unwrap())] {
            assert_eq!(spilled("sp-chat", &theirs.replace(&file, &path.to_string_lossy())), None, "no message: {}", path.display());
        }
        std::fs::remove_file(answer).unwrap();
        let _ = std::fs::remove_file(&file);
        assert_eq!(spilled("sp-chat", &theirs), None);
        // To its own helper, as before; a short one as it is.
        let mine = spill_sent("sp-me", "sp-kid", &as_sent("sp-me", "sp-kid", &long));
        assert!(mine.starts_with("This message is"), "{mine}");
        assert_eq!(std::path::Path::new(&file_of(&mine)).parent(), Some(notes_of("sp-kid").as_path()));
        let _ = std::fs::remove_file(file_of(&mine));
        assert_eq!(spill_sent("sp-me", "sp-chat", "[From session sp-me via Luna] hi"), "[From session sp-me via Luna] hi");
        for id in ["sp-kid", "sp-chat", "sp-me"] {
            forget(id);
        }
    }

    #[test]
    fn a_command_is_checked_again_when_held_text_is_typed() {
        let none = serde_json::json!({ "permissionMode": "default" });
        let bypass = serde_json::json!({ "permissionMode": "bypassPermissions" });
        register("cr-asks", Provider::Claude, "C:\\p", "C:\\acc\\one", None, true, none.clone());
        register("cr-full", Provider::Claude, "C:\\p", "C:\\acc\\one", None, true, bypass);
        register("cr-chat", Provider::Codex, "C:\\p", "C:\\acc\\one", None, false, none.clone());
        register("cr-kid", Provider::Codex, "C:\\p", "C:\\acc\\one", Some("cr-full"), false, none);
        // `put_in` types what `send` took and what was held: refused there
        // before anything reaches the terminal.
        let e = put_in("cr-asks", "cr-chat", "/permissions :workspace", None, 0, None, true).err().unwrap();
        assert!(e.contains("not a prompt"), "{e}");
        assert!(put_in("cr-full", "cr-chat", " !whoami", None, 0, None, true).err().unwrap().contains("not a prompt"), "not its helper");
        assert_eq!(command_reach_now("cr-full", "cr-kid", "/permissions :workspace"), Ok(()));
        assert_eq!(command_reach_now("cr-asks", "cr-chat", "permissions, please"), Ok(()));
        for id in ["cr-kid", "cr-chat", "cr-asks", "cr-full"] {
            forget(id);
        }
    }

    #[test]
    fn a_readers_folder_is_private_from_the_moment_it_is_made() {
        let data = crate::secret::open_dir_for_test("agents");
        let notes = data.join("agents");
        let dir = make_notes_of(&notes, Reader("s-1")).unwrap();
        assert_eq!(dir, notes.join("s-1"));
        assert!(crate::secret::is_private_for_test(&notes) && crate::secret::is_private_for_test(&dir));
        // In one an earlier Luna left open, its own is private all the same.
        let old = data.join("old");
        std::fs::create_dir(&old).unwrap();
        assert!(!crate::secret::is_private_for_test(&old));
        assert!(crate::secret::is_private_for_test(&make_notes_of(&old, Reader("s-1")).unwrap()));
        std::fs::remove_dir_all(data).unwrap();
    }
}
