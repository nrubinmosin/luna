//! A session's transcript: where it is, what it holds as messages, and
//! `luna_message_list`, which hands them over from a cursor on.

use crate::agents::ask::{state_of, Ask};
use crate::agents::delivery::{screen_of, spilled, Reader};
use crate::agents::lost::{lost_count, lost_whole, undelivered_note};
use crate::agents::owed::{background_stopped_note, hand_over_scope, looked, queue_settled, seen, AnswerScope};
use crate::agents::registry::{authorize_view, label, reg};
use crate::agents::said::{answer_file_of, copy_file, note_file, passed_over_line, recent};
use crate::agents::stretch::{weight, Most, Stretch};
use crate::mcp::size;
use crate::provider::Provider;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Message {
    pub role: String,
    pub text: String,
    /// The first message after a prompt the CLI put in itself (a background
    /// task's end it takes up), which its reader leaves out: a turn's start
    /// all the same, for which report leads (`own_words`).
    #[serde(skip)]
    pub after_cli: bool,
    /// An input taken into a turn already under way.
    #[serde(skip)]
    pub joined: bool,
    /// Its CLI marked it the turn's final answer (Claude Code's `end_turn`, Codex's
    /// `final_answer` phase): the report, said so rather than guessed (`report_of`).
    #[serde(skip)]
    pub final_answer: bool,
}

/// How far the session's transcript goes now, 0 before it has one.
pub(super) fn transcript_end(id: &str) -> u64 {
    transcript_path(crate::pty::manager(), id).and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len())
}

pub(super) struct SendCursor {
    pub(super) generation: u64,
    pub(super) offset: u64,
}

pub(super) fn send_cursor(id: &str) -> SendCursor {
    transcript_path(crate::pty::manager(), id);
    let known = transcripts().lock().unwrap_or_else(|e| e.into_inner());
    let offset = known.get(id).and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
    let generation = reg().lock().unwrap_or_else(|e| e.into_inner()).transcript_generations.get(id).map_or(0, |(rev, _)| *rev);
    SendCursor { generation, offset }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub messages: Vec<Message>,
    /// Pass back as `since` to read only what came after.
    pub cursor: u64,
    /// Messages this result had no room for (mcp/size.rs): read from `since`
    /// on, the ones after `cursor`, still to read; with `last`, older ones,
    /// which a read from `rest_since` on gives.
    #[serde(skip_serializing_if = "is_zero")]
    pub rest: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest_since: Option<u64>,
    /// See `state_of`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<Ask>,
    pub turns_ended: u32,
    /// The terminal's last lines, when asked for (`screen: true`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    /// See `undelivered_note`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undelivered: Option<String>,
    /// See `background_stopped_note`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_stopped: Option<String>,
    /// See `Waited::transcript_missing`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub transcript_missing: bool,
    /// Records among those read were too long to (`passed_over_line`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passed_over: Option<String>,
    /// A report read's report was picked by length, its CLI having marked no
    /// final answer (`said::report_guessed`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub report_guessed: bool,
    /// Of a report read with `rest`, or with a report too long for one result:
    /// a file holding all it said, report first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The answer owed for this report was collected (`ack`): no notice follows.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub acked: bool,
    /// A message was cut, and no file has it whole.
    #[serde(skip)]
    pub cut: bool,
}

/// The last transcript found for each session: Claude Code drops the
/// registry entry it is found through when it exits, and an exited helper's
/// last reply is still asked for.
pub(super) fn transcripts() -> &'static Mutex<HashMap<String, std::path::PathBuf>> {
    static T: OnceLock<Mutex<HashMap<String, std::path::PathBuf>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

/// Read the destination offset as soon as the CLI announces its switch.
pub(crate) fn observe_transcript(id: &str) {
    transcript_seen(crate::pty::manager(), id);
}

/// Claude can announce its resume before the live registry names the new
/// transcript. Remember the offset, and use it only if the registry later
/// confirms that same file. The hook supplies an ID, never a path to read.
pub(crate) fn observe_claude_switch(id: &str, session: &str) {
    if session.len() != 36 || !session.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
        return;
    }
    let pty = crate::pty::manager();
    let Some(chat) = pty.claude_switch(id, session) else { return };
    if let Some(path) = crate::claude::session::find_transcript(&chat.account_path, session) {
        remember_destination(id, path);
    }
    observe_transcript(id);
}

type Destinations = HashMap<String, (std::path::PathBuf, u64)>;

fn destinations() -> &'static Mutex<Destinations> {
    static OFFSETS: OnceLock<Mutex<Destinations>> = OnceLock::new();
    OFFSETS.get_or_init(Default::default)
}

fn remember_destination(id: &str, path: std::path::PathBuf) {
    let known = transcripts().lock().unwrap_or_else(|e| e.into_inner());
    if known.get(id).is_some_and(|was| *was != path) {
        let mut pending = destinations().lock().unwrap_or_else(|e| e.into_inner());
        if pending.get(id).is_none_or(|(p, _)| *p != path) {
            let offset = std::fs::metadata(&path).map_or(0, |m| m.len());
            pending.insert(id.to_string(), (path, offset));
        }
    }
}

/// Drops what is kept of `id`'s transcript, `known` being `transcripts`' map.
pub(super) fn forget_transcript(known: &mut HashMap<String, std::path::PathBuf>, id: &str) {
    known.remove(id);
    destinations().lock().unwrap_or_else(|e| e.into_inner()).remove(id);
}

pub(super) fn transcript_path(pty: &crate::pty::PtyManager, id: &str) -> Option<std::path::PathBuf> {
    transcript_seen(pty, id).0
}

/// `transcript_path`, and where what is owed now reads from in it if this very
/// look found the session gone on in another (`moved_to`): a cursor its caller
/// took before is into the last one.
pub(super) fn transcript_seen(pty: &crate::pty::PtyManager, id: &str) -> (Option<std::path::PathBuf>, Option<u64>) {
    let mut known = transcripts().lock().unwrap_or_else(|e| e.into_inner());
    let found = find_transcript(pty, id);
    match found {
        Some(path) => {
            // Publish the path only once every debt was rebased. Another
            // reader must not see the new path with the old offsets.
            let moved = known.get(id).filter(|was| **was != path).map(|was| moved_to(id, was, &path));
            known.insert(id.to_string(), path.clone());
            (Some(path), moved)
        }
        None => (known.get(id).cloned(), None),
    }
}

/// Capture the path and the offsets in it under the same lock used to switch them.
fn answer_context(
    pty: &crate::pty::PtyManager,
    id: &str,
    key: &(String, String),
) -> (Option<std::path::PathBuf>, Option<super::owed::Owed>) {
    transcript_path(pty, id);
    let known = transcripts().lock().unwrap_or_else(|e| e.into_inner());
    let owed = reg().lock().unwrap_or_else(|e| e.into_inner()).owed.get(key).copied();
    (known.get(id).cloned(), owed)
}

/// A session went on in another transcript: Claude Code's `/clear` or
/// `/resume`, Codex's `/new`, `/resume` or `/fork` in its TUI. What it is owed
/// for is read on from where its words in that one start: all of one made after
/// the last it was on, as a fresh conversation is; past what is there now of an
/// older one it went back to. Offsets into the last say nothing of it. (Claude
/// Code writes to the transcript it leaves after making the next.)
fn moved_to(id: &str, was: &std::path::Path, now: &std::path::Path) -> u64 {
    let born = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.created()).ok();
    let fresh = matches!((born(now), born(was)), (Some(now), Some(was)) if now > was);
    let saved = destinations().lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    let from = if fresh {
        0
    } else {
        saved.filter(|(p, _)| p == now).map_or_else(|| std::fs::metadata(now).map_or(0, |m| m.len()), |(_, from)| from)
    };
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let generation = super::owed::next_rev();
    r.transcript_generations.insert(id.to_string(), (generation, from));
    for ((_, of), requests) in &mut r.requests {
        if of == id {
            for request in &mut requests.open {
                request.cursor = from;
            }
        }
    }
    let mut moved = 0;
    for ((_, of), o) in r.owed.iter_mut() {
        if of == id {
            // Every offset of the debt's, its hold's and what it took in
            // after a notice's alike (owed.rs `Owed::held_to`, `Owed::since`).
            o.cursor = from;
            o.held_to = o.held_to.map(|_| from);
            o.rebase_since(from, generation);
            moved += 1;
        }
    }
    drop(r);
    crate::log::info(
        "agents",
        &format!("{} goes on in {} (was {}): {moved} owed answer(s) read from {from}", label(id), now.display(), was.display()),
    );
    from
}

#[cfg(test)]
pub(super) fn move_transcript_for_test(id: &str, next: std::path::PathBuf) {
    let mut known = transcripts().lock().unwrap();
    moved_to(id, &known[id], &next);
    known.insert(id.into(), next);
}

fn find_transcript(pty: &crate::pty::PtyManager, id: &str) -> Option<std::path::PathBuf> {
    if crate::background::has(id) {
        return crate::background::transcript(id);
    }
    let p = pty.probe(id)?;
    match p.provider {
        Provider::Claude => crate::claude::session::transcript_of(p.pid, p.resume.as_deref(), &p.cwd, p.spawned_at_ms, &p.account_path),
        Provider::Codex => crate::codex::session::rollout_for(&crate::codex::session::Live {
            chat_id: &p.id,
            cwd: &p.cwd,
            spawned_at_ms: p.spawned_at_ms,
            resume: p.resume.as_deref(),
            account_path: &p.account_path,
        }),
    }
}

/// Whether the session's transcript is on disk where Luna looks for it. Without
/// one, "it said nothing" cannot be told from "nothing could be read".
pub(super) fn transcript_found(pty: &crate::pty::PtyManager, id: &str) -> bool {
    transcript_path(pty, id).is_some_and(|p| p.is_file())
}

/// Why a session's last turn stopped short, if it did: an API error, a usage
/// limit, a CLI that quit on an error or was killed. On one line, as it goes
/// into a notice. A background helper knows from its process and its events;
/// a Claude Code chat from its transcript's last word and its `StopFailure`
/// hook; a Codex chat from its rollout; and either from its exit code.
pub(super) fn failure_of(pty: &crate::pty::PtyManager, id: &str, provider: Provider) -> Option<String> {
    failure(pty, id, provider).map(|(told, _)| told)
}

/// `failure_of`, and what kind of failure it was: that is for the log, where the
/// CLI's words, which can be the conversation's, do not go. Luna's own words
/// are both.
pub(super) fn failure(pty: &crate::pty::PtyManager, id: &str, provider: Provider) -> Option<(String, String)> {
    let exit = || {
        let code = reg().lock().unwrap_or_else(|e| e.into_inner()).exits.get(id).copied()?;
        match code {
            Some(0) => None,
            Some(code) => Some(format!("its CLI exited with code {code}")),
            None => Some("its CLI was killed".to_string()),
        }
    };
    let own = |why: String| (why.clone(), why);
    let why = match provider {
        _ if crate::background::has(id) => crate::background::last_error(id)
            .map(|told| (told, crate::background::error_for_log(id).unwrap_or_else(|| "its turn failed".into()))),
        // The CLI's kind of error comes first in it (`api_error_text`).
        Provider::Claude => transcript_path(pty, id)
            .and_then(|p| crate::claude::session::api_error_of(&p))
            .map(|told| {
                let kind = told.split(':').next().unwrap_or_default().to_string();
                (told, kind)
            })
            .or_else(|| crate::activity::failed_of(id).map(str::to_owned).map(own))
            .or_else(|| exit().map(own)),
        Provider::Codex => crate::codex::session::last_failure(id)
            .map(|told| {
                let kind = if told.starts_with("its turn was aborted") { "its turn was aborted" } else { "its turn ended on an error" };
                (told, kind.to_string())
            })
            .or_else(|| exit().map(own)),
    };
    why.map(|(told, kind)| (crate::background::one_line(&told), kind))
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// What one look of a read takes of a transcript at a time: many times what one
/// result carries.
const PAGE: usize = 1024 * 1024;

/// How many messages there are from byte `at` on, where they end, and how many
/// records of it could not be read: gone through a page at a time, none kept.
fn counted(stretch: &dyn Fn(u64, Most) -> Stretch, mut at: u64) -> (usize, u64, usize) {
    let (mut found, mut passed_over) = (0, 0);
    loop {
        let read = stretch(at, Most::bytes(PAGE));
        found += read.messages.len();
        passed_over += read.passed_over;
        at = read.cursor;
        if !read.more {
            return (found, at, passed_over);
        }
    }
}

/// Where the `n` messages from byte `at` on end: gone through a page at a time,
/// none kept.
fn past(stretch: &dyn Fn(u64, Most) -> Stretch, mut at: u64, mut n: usize) -> u64 {
    loop {
        let read = stretch(at, Most { messages: n, ..Most::bytes(PAGE) });
        n = n.saturating_sub(read.messages.len());
        at = read.cursor;
        if n == 0 || !read.more {
            return at;
        }
    }
}

/// The newest `n` messages from byte `at` on, short of those one result would
/// have no room for: them, how many there are in all, and as `counted` the rest.
fn newest(stretch: &dyn Fn(u64, Most) -> Stretch, mut at: u64, n: usize) -> (Vec<Message>, usize, u64, usize) {
    let mut kept: std::collections::VecDeque<Message> = Default::default();
    let (mut found, mut bytes, mut passed_over) = (0, 0, 0);
    loop {
        let read = stretch(at, Most::bytes(PAGE));
        found += read.messages.len();
        passed_over += read.passed_over;
        bytes += read.messages.iter().map(weight).sum::<usize>();
        kept.extend(read.messages);
        while kept.len() > 1 && (kept.len() > n || bytes - weight(&kept[0]) > size::ANSWER * 2) {
            bytes -= kept.pop_front().map_or(0, |m| weight(&m));
        }
        at = read.cursor;
        if !read.more {
            return (kept.into(), found, at, passed_over);
        }
    }
}

/// The conversation of a session from `since` (a cursor from an earlier read;
/// None = from the start), trimmed to the last `last` messages when asked,
/// and to what one result carries (mcp/size.rs): read on from `since`, to the
/// oldest that fit, the cursor put back to where they end; with `last`, to the
/// newest. One that has no room by itself is cut, and says which file has it.
/// A read that hands over all the session said since the caller asked it
/// something collects that answer, as a `wait` would.
#[allow(clippy::too_many_arguments)]
pub fn read(
    caller: &str,
    id: &str,
    since: Option<u64>,
    last: Option<usize>,
    with_tools: bool,
    with_screen: bool,
    call: &crate::mcp::Call,
) -> Result<Reading, String> {
    let known = authorize_view(caller, id)?;
    let pty = crate::pty::manager();
    let key = (caller.to_string(), id.to_string());
    let (path, owed) = answer_context(pty, id, &key);
    // Taken before the transcript is read: a turn over by now has its words
    // in what is read.
    let ts = crate::activity::turn_state(id);
    // A cursor past the end points into a file since cut short or written
    // anew, which the transcript is then read from the top of: the start of
    // this read, for the cursor it hands back too.
    let past_end = |at: u64| path.as_ref().is_some_and(|p| std::fs::metadata(p).is_ok_and(|m| at > m.len()));
    let from = since.filter(|&at| !past_end(at)).unwrap_or(0);
    let stretch = |at: u64, most: Most| -> Stretch {
        match &path {
            Some(p) => match known.provider {
                Provider::Claude => crate::claude::session::messages_some(p, at, with_tools, most),
                Provider::Codex => crate::codex::session::messages_some(p, at, most),
            },
            None => Stretch { cursor: at, ..Stretch::default() },
        }
    };
    // Left out at the front (`last`, or the room keeping the newest) and at
    // the back (the room keeping the oldest): of the messages held, and past
    // them, which a read holds no more of than it may hand over.
    let (mut front, mut back) = (0, 0);
    let (mut unheld, mut beyond) = (0, 0);
    let (mut messages, mut cursor, passed_over);
    if let Some(n) = last {
        let n = n.max(1);
        let found;
        (messages, found, cursor, passed_over) = newest(&stretch, from, n);
        front = found.saturating_sub(n);
        unheld = found - front - messages.len();
    } else {
        let page = stretch(from, Most::bytes(PAGE));
        let mut unread = page.passed_over;
        (messages, cursor) = (page.messages, page.cursor);
        if page.more {
            let (left, end, passed) = counted(&stretch, cursor);
            beyond = left;
            if left == 0 {
                cursor = end;
                unread += passed;
            }
        }
        passed_over = unread;
    }
    // One it was sent as a file: the words, as the file is its own to read.
    for m in messages.iter_mut().filter(|m| m.role == "user") {
        if let Some(words) = spilled(id, &m.text) {
            m.text = words;
        }
    }
    let turns_ended = ts.map(|t| t.turns_ended).unwrap_or(0);
    let (state, ask) = state_of(id);
    // Ahead of the hand-over, which takes it off. With an answer still to come
    // it stays for the notice; with none owed this read is all that tells it.
    let (undelivered, lost_ids) = undelivered_note(caller, id);
    let (background_stopped, said) = background_stopped_note(caller, id);
    let mut reading = Reading {
        transcript_missing: messages.is_empty() && !transcript_found(pty, id),
        messages: Vec::new(),
        cursor,
        rest: 0,
        rest_since: None,
        state,
        ask,
        turns_ended,
        screen: with_screen.then(|| screen_of(pty, id)).flatten(),
        undelivered,
        background_stopped,
        passed_over: passed_over_line(passed_over),
        report_guessed: false,
        file: None,
        acked: false,
        cut: false,
    };
    let room = reading.room();
    if unheld + beyond > 0 || messages.iter().map(size::of_value).sum::<usize>() > room {
        let held = messages.len();
        // As many as fit, and the first one taken whatever its size.
        let fit = |sizes: &mut dyn Iterator<Item = usize>| {
            let (mut room, mut keep) = (room, 0);
            for n in sizes {
                if n > room && keep > 0 {
                    break;
                }
                room = room.saturating_sub(n);
                keep += 1;
            }
            keep
        };
        if last.is_some() {
            let keep = fit(&mut messages.iter().rev().map(size::of_value));
            messages.drain(..messages.len() - keep);
            reading.rest = unheld + held - keep;
            if reading.rest > 0 {
                reading.rest_since = Some(if front == 0 { from } else { past(&stretch, from, front) });
            }
            front += reading.rest;
        } else {
            let keep = fit(&mut messages.iter().map(size::of_value));
            if keep < held {
                messages.truncate(keep);
                // Where the last of these ends: the next read begins there.
                cursor = stretch(from, Most::messages(keep)).cursor;
            }
            back = beyond + held - keep;
            reading.rest = back;
        }
        // Only one taken whatever its size is over it, and is alone then.
        for m in messages.iter_mut().filter(|m| size::of_value(m) > room) {
            // What it was sent may stand here in the words of its message file
            // (`spilled`), which the transcript only names: no copy.
            let keep = if m.role == "user" { note_file } else { copy_file };
            let file = keep(Reader(caller), id, &m.text).map(|path| path.to_string_lossy().into_owned());
            reading.cut |= file.is_none();
            cut_to(m, room, file.as_deref());
        }
    }
    // All of the answer: every message past where the question found the
    // transcript is in this result, or in the file it names, the session's own
    // word last. A read begun past that point, a `last` that left some of them
    // out, a read cut short, is not the answer, and the notice still comes.
    let whole = owed.is_some_and(|o| {
        !reading.cut
            && back == 0
            && from <= o.cursor
            && messages.last().is_some_and(|m| m.role == "assistant")
            && (front == 0 || messages.len() >= counted(&stretch, o.cursor).0)
    });
    // And the session was done with it before the read: a read while it
    // works on has seen a turn on the way, and the answer is still to come.
    let done = ts.is_none_or(|t| t.turn == crate::activity::Turn::Idle && !t.children_busy);
    let settles = whole
        && done
        && owed.is_some_and(|o| {
            (turns_ended > o.baseline || o.wake.silent == Some(turns_ended)) && (!o.queued || queue_settled(&key, o, turns_ended))
        });
    let lost = reading.undelivered.is_some() && lost_whole(caller, id);
    if lost || settles || (reading.undelivered.is_some() && owed.is_none()) {
        let count = if lost { lost_count(caller, id) } else { turns_ended };
        let scope = owed.map(|o| AnswerScope::read(caller, id, o, known.provider, count, Some(cursor)));
        transcript_path(pty, id);
        if let Some(undo) = hand_over_scope(caller, id, count, None, scope, lost_ids, said) {
            call.commit(undo);
        }
    } else {
        seen(caller, id, turns_ended);
    }
    Ok(Reading { messages, cursor, ..reading })
}

/// The report of what the session said since `since`, else since the caller
/// last asked it something, else of its last turn that said anything: the one
/// message a notice's answer file opens with (`said::report_of`), for a caller
/// that wants no more of it. The rest it said is counted in `rest`. Not the
/// answer collected: a notice owed still comes, its file holding the whole.
///
/// Read as any read is: the cursor handed back is where the reader stopped,
/// before a line still being written; a report that has no room is cut as any
/// message is (`cut_to`); a cursor past the transcript's end reads it from
/// the top. An explicit `since` that finds nothing is nothing: only a read
/// with no cursor of its own takes, as a notice does (`said::replies_since`),
/// the last word of a conversation that went on in a transcript of its own.
fn report_read(caller: &str, id: &str, provider: Provider, since: Option<u64>) -> Reading {
    let pty = crate::pty::manager();
    let (path, owed) = answer_context(pty, id, &(caller.to_string(), id.to_string()));
    let past_end = |at: u64| path.as_ref().is_some_and(|p| std::fs::metadata(p).is_ok_and(|m| at > m.len()));
    let from = match since {
        Some(at) if past_end(at) => 0,
        Some(at) => at,
        None => owed.map_or(0, |o| o.cursor),
    };
    let read_at = |at: u64| path.as_ref().map_or_else(Default::default, |p| recent(p, provider, at));
    let mut found = read_at(from);
    let cursor = if path.is_some() { found.end } else { from };
    if found.is_empty() && since.is_none() && from > 0 {
        found = read_at(0).last_alone();
    }
    let previous = since.is_none().then(|| owed.and_then(|o| o.request_match)).flatten();
    let replies = found.said(false).asked_after(crate::agents::owed::requests_of(caller, id), previous);
    let report_guessed = crate::agents::said::report_guessed(&replies);
    // The rest it said is a file away, report first, for a caller that wants it.
    let whole = || answer_file_of(Reader(caller), id, &replies, "").map(|path| path.to_string_lossy().into_owned());
    let text = crate::agents::said::report_text(&replies);
    let (state, ask) = state_of(id);
    let mut reading = Reading {
        transcript_missing: text.is_none() && !transcript_found(pty, id),
        rest: replies.total().saturating_sub(text.iter().len()),
        rest_since: None,
        messages: Vec::new(),
        cursor,
        state,
        ask,
        turns_ended: crate::activity::turn_state(id).map(|t| t.turns_ended).unwrap_or(0),
        screen: None,
        undelivered: None,
        background_stopped: background_stopped_note(caller, id).0,
        passed_over: replies.passed_over_line(),
        report_guessed,
        file: (replies.total() > 1).then(whole).flatten(),
        acked: false,
        cut: false,
    };
    let message = |text| Message { role: "assistant".into(), text, after_cli: false, joined: false, final_answer: false };
    if let Some(mut message) = text.map(message) {
        if size::of_value(&message) > reading.room() {
            reading.file = reading.file.or_else(whole);
            reading.cut = reading.file.is_none();
            // Named twice: beside the message too, which takes room.
            let room = reading.room();
            cut_to(&mut message, room, reading.file.as_deref());
        }
        reading.messages.push(message);
    }
    reading
}

/// What a test runs between an ack's look at the debt and its taking it.
#[cfg(test)]
pub(super) static BEFORE_ACK: Mutex<Option<fn()>> = Mutex::new(None);

/// `luna_report_get`: the report of what the session said (`report_read`), as a
/// look at it that starts its autoDelete count over (`looked`). With `ack` it
/// collects the answer owed, so no notice follows, only when this report is
/// all of it and nothing moved while it was read: the same debt (by revision)
/// and turn count before and after, the turn over, the read begun where the
/// question found the transcript and ended at its end (no line still being
/// written), and the report whole, here or in the file named. Anything else
/// leaves it owed, and `acked` says which. A cancel after the response puts the
/// debt back.
pub fn report_get(caller: &str, id: &str, since: Option<u64>, ack: bool, call: &crate::mcp::Call) -> Result<Reading, String> {
    let known = authorize_view(caller, id)?;
    let key = (caller.to_string(), id.to_string());
    let debt = || reg().lock().unwrap_or_else(|e| e.into_inner()).owed.get(&key).copied();
    // Taken together, before the read: what an ack would collect.
    let (path, owed) = answer_context(crate::pty::manager(), id, &key);
    let end = path.and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
    let before = (owed, crate::activity::turn_state(id), end);
    let mut reading = report_read(caller, id, known.provider, since);
    let (background_stopped, said) = background_stopped_note(caller, id);
    reading.background_stopped = background_stopped;
    looked(id);
    let (Some(owed), ts, end) = before else { return Ok(reading) };
    let turns_ended = ts.map(|t| t.turns_ended).unwrap_or(0);
    let after_end = transcript_end(id);
    let unmoved = debt().is_some_and(|now| now.rev == owed.rev && now.transcript_rev == owed.transcript_rev)
        && crate::activity::turn_state(id).map(|t| t.turns_ended).unwrap_or(0) == turns_ended
        && after_end == end;
    let done = ts.is_none_or(|t| t.turn == crate::activity::Turn::Idle && !t.children_busy);
    let all_of_it = since.is_none_or(|at| at <= owed.cursor)
        && (turns_ended > owed.baseline || owed.wake.silent == Some(turns_ended))
        && (!owed.queued || queue_settled(&key, owed, turns_ended))
        && !reading.messages.is_empty()
        && !reading.cut
        && reading.cursor == end;
    if !ack {
        if unmoved && done && all_of_it && (reading.rest == 0 || reading.file.is_some()) {
            if let Some(undo) = super::owed::read_silent(caller, id, owed.rev, owed.transcript_rev) {
                call.commit(undo);
            }
        }
        return Ok(reading);
    }
    let scope = (unmoved && done && all_of_it).then(|| AnswerScope::read(caller, id, owed, known.provider, turns_ended, Some(end)));
    #[cfg(test)]
    if let Some(between) = *BEFORE_ACK.lock().unwrap_or_else(|e| e.into_inner()) {
        between();
    }
    // That debt alone, checked and taken in one hold of the lock: one put in
    // its place since the look above stays owed.
    if let Some(scope) = scope {
        transcript_path(crate::pty::manager(), id);
        if let Some(undo) = hand_over_scope(caller, id, turns_ended, None, Some(scope), Vec::new(), said) {
            reading.acked = call.commit(undo);
        }
    }
    Ok(reading)
}

impl Reading {
    /// The bytes one result has for messages beside all this, the places for
    /// the counts still to come among it: a quarter of it at least. What else
    /// is too long goes to a file as it is answered.
    fn room(&self) -> usize {
        size::ANSWER.saturating_sub(size::of_answer(&serde_json::json!(self)) + 150).max(size::ANSWER / 4)
    }
}

/// A message cut to `room`, saying how much more of it there is and where it is
/// whole: `file`, else its transcript.
fn cut_to(message: &mut Message, room: usize, file: Option<&str>) {
    let text = std::mem::take(&mut message.text);
    let room = room.saturating_sub(size::of_value(message));
    let at = file.map_or(r#"transcript via luna_session_get include:["paths"]"#.into(), |file| format!("whole: {file}"));
    message.text = size::cut(&text, room, &at);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::owed::owe_from;
    use crate::agents::registry::{reg, register, session_exited};
    use crate::agents::teardown::forget;

    /// A session gone on in another transcript: every offset its debts keep
    /// is into the last one, the hold of a lead's words and what an ask took
    /// in after a notice's debt as much as the cursor. Left as they were, a
    /// lead that answered in the fresh one reads as quiet since its hold.
    #[test]
    fn a_notice_cannot_settle_offsets_from_a_transcript_the_session_left() {
        use crate::agents::notifier::{settle_told, Settled};
        use crate::agents::owed::Owed;
        let key = ("moved-notice-caller".to_string(), "moved-notice-chat".to_string());
        let told = Owed::from(1, 50);
        reg().lock().unwrap().owed.insert(key.clone(), told);
        moved_to(&key.1, std::path::Path::new("old.jsonl"), std::path::Path::new("new.jsonl"));
        let mut r = reg().lock().unwrap();
        settle_told(&mut r, key.clone(), Settled::Pending(2, 90, None, None, true), &told);
        assert_eq!((r.owed[&key].cursor, r.owed[&key].baseline), (0, 1), "the old transcript's offset is stale");
        r.owed.remove(&key);
    }

    #[test]
    fn a_move_to_another_transcript_rebases_every_offset_a_debt_keeps() {
        use crate::agents::owed::{owe_asked, told_before, Asked};
        let (caller, id) = ("mv-caller", "mv-helper");
        let dir = std::env::temp_dir().join(format!("luna-moved-to-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (was, now) = (dir.join("was.jsonl"), dir.join("now.jsonl"));
        std::fs::write(&was, "x".repeat(50_000)).unwrap();
        std::fs::write(&now, "y".repeat(100)).unwrap();
        let key = (caller.to_string(), id.to_string());
        owe_asked(caller, id, 0, 10_000, &Asked { text: "Run it", key: None, reply: true });
        let first = reg().lock().unwrap().owed[&key].rev;
        owe_asked(caller, id, 1, 40_000, &Asked { text: "And this", key: None, reply: true });
        reg().lock().unwrap().owed.get_mut(&key).unwrap().held_to = Some(45_000);
        // The hook arrived while the live registry still pointed at the
        // current transcript. Its destination was already an older file.
        let (was, now) = (now, was);
        transcripts().lock().unwrap().insert(id.into(), was.clone());
        let outgoing = send_cursor(id);
        remember_destination(id, now.clone());
        let before_reply = std::fs::metadata(&now).unwrap().len();
        use std::io::Write as _;
        std::fs::OpenOptions::new().append(true).open(&now).unwrap().write_all(b"new reply").unwrap();
        let from = moved_to(id, &was, &now);
        assert_eq!(from, before_reply);
        let o = reg().lock().unwrap().owed[&key];
        assert!(o.cursor == from && o.held_to == Some(from), "{} {:?} {from}", o.cursor, o.held_to);
        told_before(&mut reg().lock().unwrap(), &key, first);
        assert_eq!(reg().lock().unwrap().owed[&key].cursor, from, "what came after the first, read in the new one");
        crate::agents::owed::owe_sent(
            caller,
            id,
            2,
            outgoing,
            None,
            &Asked { text: "A send already going in", key: None, reply: true },
            (true, None, false),
        );
        assert_eq!(
            reg().lock().unwrap().requests[&key].open.last().unwrap().cursor,
            from,
            "a send placed across the switch belongs to the destination offset"
        );
        reg().lock().unwrap().owed.remove(&key);
        forget(id);
        forget(caller);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `luna_report_get` reads as a read does: the reader's cursor, never past a
    /// line still being written; a long report cut to what a result carries; an explicit
    /// cursor that finds nothing finds nothing.
    #[test]
    fn an_ack_collects_only_a_whole_report_of_an_unmoved_debt() {
        use crate::activity::{on_hook, HookEvent};
        let (caller, id) = ("ak-caller", "ak-helper");
        register(caller, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, serde_json::json!({}));
        register(id, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some(caller), false, serde_json::json!({}));
        let path = std::env::temp_dir().join(format!("luna-ack-{}.jsonl", std::process::id()));
        transcripts().lock().unwrap().insert(id.to_string(), path.clone());
        let line = |role: &str, text: &str| {
            let content = if role == "user" { serde_json::json!(text) } else { serde_json::json!([{ "type": "text", "text": text }]) };
            format!("{}\n", serde_json::json!({ "type": role, "message": { "role": role, "content": content } }))
        };
        let owed = || reg().lock().unwrap().owed.contains_key(&(caller.to_string(), id.to_string()));
        // Asked, and its turn over with an answer on disk.
        let asked = |transcript: String| {
            std::fs::write(&path, transcript).unwrap();
            owe_from(caller, id, crate::activity::turn_state(id).map(|t| t.turns_ended).unwrap_or(0), 0);
            on_hook(id, HookEvent::Busy);
            on_hook(id, HookEvent::Idle);
        };
        let ack = || report_get(caller, id, None, true, &crate::mcp::Call::new()).unwrap();
        let done = format!("{}{}", line("user", "Do it."), line("assistant", "Done: all of it."));

        // A line still being written: not all of it.
        asked(format!("{done}{}", r#"{"type":"assistant","message":{"content":[{"type":"text","text":"and"#));
        assert!(!ack().acked && owed(), "a partial line is still to come");
        // A report no result has room for: its file is the answer.
        let long = "x".repeat(size::ANSWER + 10);
        asked(format!("{}{}", line("user", "Do it."), line("assistant", &long)));
        let got = crate::agents::with_no_notes(ack);
        assert!(!got.acked && owed() && got.messages[0].text.contains("luna_session_get"), "no file: not all of it");
        let got = ack();
        assert!(got.acked && !owed(), "the whole is in the file it names");
        assert_eq!(std::fs::read_to_string(got.file.unwrap()).unwrap(), long);
        // Asked again since, a turn on the way: the new debt is not this one's.
        asked(done.clone());
        owe_from(caller, id, crate::activity::turn_state(id).map(|t| t.turns_ended).unwrap_or(0), done.len() as u64);
        on_hook(id, HookEvent::Busy);
        assert!(!ack().acked && owed(), "a new question's answer is still to come");
        on_hook(id, HookEvent::Idle);
        // All of it, nothing moving: collected, and nothing left owed.
        asked(done);
        let got = ack();
        assert!(got.acked && !owed(), "{:?}", got.messages);
        assert!(!report_get(caller, id, None, true, &crate::mcp::Call::new()).unwrap().acked, "nothing owed: nothing to collect");
        // A debt put in the place of the one looked at, between the look and the
        // taking: not taken, and nothing said to be collected.
        asked(format!("{}{}", line("user", "Do it."), line("assistant", "Done again.")));
        fn new_debt() {
            owe_from("ak-caller", "ak-helper", 0, 0);
        }
        *BEFORE_ACK.lock().unwrap() = Some(new_debt);
        let raced = ack();
        *BEFORE_ACK.lock().unwrap() = None;
        assert!(!raced.acked && owed(), "the debt put in since stays owed");

        fn switch_transcript() {
            moved_to("ak-helper", std::path::Path::new("first.jsonl"), std::path::Path::new("second.jsonl"));
        }
        asked(format!("{}{}", line("user", "Do it."), line("assistant", "Old transcript.")));
        *BEFORE_ACK.lock().unwrap() = Some(switch_transcript);
        let raced = ack();
        *BEFORE_ACK.lock().unwrap() = None;
        assert!(!raced.acked && owed(), "the transcript switched without a new send");

        transcripts().lock().unwrap().remove(id);
        let _ = std::fs::remove_file(&path);
        forget(id);
        forget(caller);
    }

    #[test]
    fn a_report_read_keeps_to_the_reader_its_limit_and_its_cursor() {
        let id = "rr-cursor";
        let path = std::env::temp_dir().join(format!("luna-report-read-{}.jsonl", std::process::id()));
        let line = |role: &str, text: &str| {
            let content = if role == "user" { serde_json::json!(text) } else { serde_json::json!([{ "type": "text", "text": text }]) };
            format!("{}\n", serde_json::json!({ "type": role, "message": { "role": role, "content": content } }))
        };
        let long = format!("REPORT {}", "x".repeat(size::ANSWER + 500));
        let whole = format!("{}{}{}", line("user", "Do it."), line("assistant", "Working."), line("assistant", &long));
        let half = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"half"#;
        std::fs::write(&path, format!("{whole}{half}")).unwrap();
        transcripts().lock().unwrap().insert(id.to_string(), path.clone());

        let r = report_read("rr-caller", id, Provider::Claude, None);
        assert_eq!(r.messages.len(), 1);
        assert!(r.messages[0].text.starts_with("REPORT "), "the report");
        let answer = size::of_answer(&serde_json::json!(r));
        assert!(answer <= size::ANSWER && answer > size::ANSWER - 200, "as much as fits: {answer}");
        let file = r.file.unwrap();
        let (kept, more) = r.messages[0].text.split_once("\n\n[cut: ").unwrap();
        assert_eq!(more, format!("{} more characters; whole: {file}]", long.len() - kept.len()));
        assert!(std::fs::read_to_string(file).unwrap().starts_with(&format!("{long}\n\n---\n")), "the report whole, then the rest");
        assert_eq!(r.rest, 1, "the other message it said");
        assert_eq!(r.cursor, whole.len() as u64, "before the line still being written, not the file's end");

        // From that cursor nothing is there yet: nothing, not an older message.
        let r = report_read("rr-caller", id, Provider::Claude, Some(whole.len() as u64));
        assert!(r.messages.is_empty(), "{:?}", r.messages);
        assert_eq!(r.cursor, whole.len() as u64);

        // The line finished: it is the next read's.
        std::fs::write(&path, format!("{whole}{}", line("assistant", "Pushed."))).unwrap();
        let r = report_read("rr-caller", id, Provider::Claude, Some(whole.len() as u64));
        assert_eq!(r.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["Pushed."]);

        transcripts().lock().unwrap().remove(id);
        let _ = std::fs::remove_file(&path);
    }

    /// Whatever a conversation holds, one answer is what the CLIs take whole,
    /// and what a caller gets by going on as each says adds up to all of it.
    #[test]
    fn the_parts_of_a_long_conversation_add_up_to_it() {
        let (caller, id) = ("pg-caller", "pg-helper");
        register(caller, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, serde_json::json!({}));
        register(id, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some(caller), false, serde_json::json!({}));
        let path = std::env::temp_dir().join(format!("luna-parts-{}.jsonl", std::process::id()));
        transcripts().lock().unwrap().insert(id.to_string(), path.clone());
        // Quotes, backslashes and line ends, which take two bytes in an answer,
        // and letters that do in any text. The one amid them has room in none.
        let said: Vec<String> =
            (0..90).map(|n| format!("{n}: {}", "\"C:\\\u{e9}\u{6f22}\"\n".repeat(if n == 40 { 9000 } else { 20 + n * 3 }))).collect();
        let line = |text: &String| serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } });
        std::fs::write(&path, said.iter().map(|text| format!("{}\n", line(text))).collect::<String>()).unwrap();
        let read = |since: Option<u64>, last: Option<usize>| {
            let mut got = read(caller, id, since, last, false, false, &crate::mcp::Call::new()).unwrap();
            let size = size::of_answer(&serde_json::json!(got));
            assert!(size <= size::ANSWER, "{size}");
            for m in &mut got.messages {
                if let Some((_, file)) = m.text.split_once("; whole: ") {
                    m.text = std::fs::read_to_string(file.trim_end_matches(']')).unwrap();
                }
            }
            (got.messages.iter().map(|m| m.text.trim_end().to_owned()).collect::<Vec<_>>(), got.cursor, got.rest, got.rest_since)
        };
        let said: Vec<String> = said.iter().map(|text| text.trim_end().to_owned()).collect();

        let (mut got, mut cursor, mut pages) = (Vec::new(), 0, 0);
        loop {
            let (messages, at, rest, rest_since) = read(Some(cursor), None);
            got.extend(messages);
            assert_eq!((rest, rest_since), (said.len() - got.len(), None), "counted, and `cursor` says where they are");
            (cursor, pages) = (at, pages + 1);
            if rest == 0 {
                break;
            }
        }
        assert!(got == said && pages > 5, "{} in {pages}", got.len());

        // The newest first asked for: the ones left out are read from `restSince`.
        let (newest, _, rest, since) = read(None, Some(60));
        assert_eq!((newest.len() + rest, &newest[..]), (60, &said[said.len() - newest.len()..]));
        let (mut older, mut at) = (Vec::new(), since.unwrap());
        while older.len() < rest {
            let (messages, cursor, ..) = read(Some(at), None);
            older.extend(messages);
            at = cursor;
        }
        assert_eq!(older[..rest], said[30..30 + rest]);
        // What fits says nothing of a rest.
        assert_eq!(read(None, Some(2)).2, 0);

        transcripts().lock().unwrap().remove(id);
        let _ = std::fs::remove_file(&path);
        forget(id);
        forget(caller);
    }

    /// A long message a session was sent as a file reads as its words: the file is
    /// in that session's folder, which its reader is not let read.
    #[test]
    fn a_message_sent_as_a_file_is_read_as_its_words() {
        let (caller, id) = ("sf-caller", "sf-session");
        register(caller, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, serde_json::json!({}));
        register(id, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some(caller), false, serde_json::json!({}));
        let words = "word ".repeat(2000);
        let typed = crate::agents::delivery::spill_sent("sf-other", id, &words);
        let own = crate::agents::notes_of(id);
        assert!(typed.contains(&*own.to_string_lossy()), "{typed}");
        let path = std::env::temp_dir().join(format!("luna-spilled-{}.jsonl", std::process::id()));
        transcripts().lock().unwrap().insert(id.to_string(), path.clone());
        std::fs::write(&path, format!("{}\n", serde_json::json!({ "type": "user", "message": { "content": typed } }))).unwrap();
        let read = || read(caller, id, None, None, false, false, &crate::mcp::Call::new()).unwrap().messages.remove(0).text;
        assert_eq!(read(), words);

        // Too long for the result, they go to a file that is not taken for a
        // copy of the transcript, which only names the message's.
        let words = "word ".repeat(20_000);
        let typed_long = crate::agents::delivery::spill_sent("sf-other", id, &words);
        std::fs::write(&path, format!("{}\n", serde_json::json!({ "type": "user", "message": { "content": typed_long } }))).unwrap();
        let theirs = crate::agents::notes_of(caller);
        assert!(read().contains(&*theirs.to_string_lossy()));
        let files: Vec<_> = std::fs::read_dir(&theirs).unwrap().map(|f| f.unwrap().path()).collect();
        assert_eq!(files.len(), 1);
        assert!(!files[0].to_string_lossy().ends_with(crate::agents::keep::COPY), "{files:?}");
        assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), words);
        std::fs::remove_dir_all(&theirs).unwrap();

        std::fs::write(&path, format!("{}\n", serde_json::json!({ "type": "user", "message": { "content": typed } }))).unwrap();
        std::fs::remove_dir_all(&own).unwrap();
        assert_eq!(read(), typed, "swept, there is only the line");

        transcripts().lock().unwrap().remove(id);
        let _ = std::fs::remove_file(&path);
        forget(id);
        forget(caller);
    }

    /// Where the messages left out by a `last` end is found a page at a time,
    /// however many there are: a page is all one look is asked for.
    #[test]
    fn where_the_rest_begins_is_counted_in_pages() {
        // Messages of half a page each, ten bytes apart.
        let look = |at: u64, most: Most| {
            assert!(most.bytes <= PAGE, "asked for {most:?}");
            let said =
                |_| Message { role: "assistant".into(), text: "w".repeat(PAGE / 2), after_cli: false, joined: false, final_answer: false };
            let messages: Vec<Message> = (0..most.messages.min(2)).map(said).collect();
            Stretch { cursor: at + messages.len() as u64 * 10, messages, more: true, passed_over: 0 }
        };
        assert_eq!(past(&look, 100, 7), 170);
        assert_eq!(past(&look, 100, 1), 110);
    }

    /// Pages of one message each, and the newest few, over more than one look
    /// holds: every message comes once, in order, and what is left out is
    /// counted.
    #[test]
    fn a_conversation_longer_than_a_look_is_paged_and_counted_whole() {
        let path = std::env::temp_dir().join(format!("luna-pages-{}.jsonl", std::process::id()));
        let line = |i: usize| {
            let text = format!("{i} {}", "w".repeat(PAGE / 4));
            serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } }).to_string() + "\n"
        };
        std::fs::write(&path, (0..11).map(line).collect::<String>()).unwrap();
        for provider in [Provider::Claude, Provider::Codex] {
            if provider == Provider::Codex {
                let line = |i: usize| {
                    let content = serde_json::json!([{ "type": "output_text", "text": format!("{i} {}", "w".repeat(PAGE / 4)) }]);
                    serde_json::json!({ "type": "response_item", "payload": { "type": "message", "role": "assistant", "content": content } })
                        .to_string()
                        + "\n"
                };
                std::fs::write(&path, (0..11).map(line).collect::<String>()).unwrap();
            }
            let look = |at: u64, most: Most| crate::agents::said::stretch(&path, provider, at, most);
            let number = |m: &Message| m.text.split(' ').next().unwrap().parse::<usize>().unwrap();
            assert!(look(0, Most::bytes(PAGE)).messages.len() < 6, "one look is not the whole");
            let (found, end, passed_over) = counted(&look, 0);
            assert_eq!((found, end, passed_over), (11, std::fs::metadata(&path).unwrap().len(), 0));
            let (kept, found, at, _) = newest(&look, 0, 3);
            assert_eq!((kept.iter().map(number).collect::<Vec<_>>(), found, at), (vec![10], 11, end), "no more than a result has room for");
            let (mut at, mut seen) = (0, Vec::new());
            loop {
                let one = look(at, Most::messages(1));
                seen.extend(one.messages.iter().map(number));
                if !one.more {
                    break;
                }
                at = one.cursor;
            }
            assert_eq!(seen, (0..11).collect::<Vec<_>>(), "{provider:?}");
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_exit_says_how_it_went() {
        let none = serde_json::json!({});
        register("ex-bad", Provider::Codex, "C:\\p", "C:\\acc\\openai\\one", None, false, none.clone());
        let pty = crate::pty::manager();
        assert_eq!(failure_of(pty, "ex-bad", Provider::Codex), None);
        session_exited("ex-bad", Some(3));
        assert_eq!(failure_of(pty, "ex-bad", Provider::Codex).as_deref(), Some("its CLI exited with code 3"));
        session_exited("ex-bad", Some(0));
        assert_eq!(failure_of(pty, "ex-bad", Provider::Codex), None, "a clean exit is no error");
        session_exited("ex-bad", Some(3));
        register("ex-bad", Provider::Codex, "C:\\p", "C:\\acc\\openai\\one", None, false, none);
        assert_eq!(failure_of(pty, "ex-bad", Provider::Codex), None, "running again, that is behind it");
        forget("ex-bad");
    }

    #[test]
    fn a_read_of_a_lost_first_turn_collects_it_and_a_cancel_puts_it_back_with_the_debt() {
        let dir = std::env::temp_dir().to_string_lossy().into_owned();
        register("lr-parent", Provider::Claude, &dir, &dir, None, true, serde_json::json!({}));
        crate::background::test_helper("lr-parent", &dir, None, false);
        register("lb-child", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some("lr-parent"), false, serde_json::json!({}));
        crate::background::take_up_for_test("lb-child", "C:\\p", 0, &[], Some("do the whole job"));
        owe_from("lr-parent", "lb-child", 0, 0);
        let key = ("lr-parent".to_string(), "lb-child".to_string());
        let call = crate::mcp::Call::new();
        let note = read("lr-parent", "lb-child", None, None, false, false, &call).unwrap().undelivered.unwrap();
        assert!(note.contains("never got started"), "{note}");
        assert!(!reg().lock().unwrap().owed.contains_key(&key), "all there was: no notice is to say it again");
        assert_eq!(read("lr-parent", "lb-child", None, None, false, false, &crate::mcp::Call::new()).unwrap().undelivered, None);
        call.cancel();
        assert!(reg().lock().unwrap().owed.contains_key(&key), "payload and debt together");
        crate::background::remove("lb-child");
        forget("lb-child");
        crate::background::gone_for_test("lr-parent");
        forget("lr-parent");
    }
}
