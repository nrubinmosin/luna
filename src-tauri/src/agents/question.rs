//! What a chat's last report leaves with its person: a turn whose last
//! message ends on one of the texts listed in Settings (`WaitingTexts`) reads
//! as a question standing, until the person writes, clears it, or a newer
//! report's status line has none.
//!
//! Only finished messages are read, off the transcript both CLIs keep, and
//! only of the person's own chats: a helper's questions are its parent's
//! (notifier/). It is a word beside the lifecycle record, never in it: for
//! power/ the turn is over, and neither the PC nor "off when done" waits on a
//! question nobody may be there to answer (ADR-0030, ADR-0031).

use crate::agents::read::{transcript_seen, Message};
use crate::agents::registry::is_persons_chat;
use crate::agents::stretch::Most;
use crate::provider::Provider;
use luna_window::dto::{bare, Question, WaitingTexts};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// How far back a conversation that was there before Luna looked is read for
/// the question it ended on.
const HISTORY: u64 = 4 * 1024 * 1024;

/// The most questions a report counts as having.
const MOST_COUNTED: u32 = 999;

/// What a report's last line says of its person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    /// `count`: how many questions it says there are, 0 where it says none
    /// but waits. `waits`: it says the chat waits, not only that there are
    /// questions. `goes_on`: its status is `WORKING`. With any other status, or
    /// none, it says neither.
    Asks { count: u32, waits: bool, goes_on: bool },
    /// A status line with no question.
    Settled,
    /// No status line.
    Silent,
}

/// What follows `listed` where `part` starts with it, as a word of its own.
fn after<'a>(part: &'a str, listed: &str) -> Option<&'a str> {
    let rest = part.strip_prefix(listed)?;
    let ends_in_word = listed.ends_with(char::is_alphanumeric);
    (!ends_in_word || !rest.starts_with(char::is_alphanumeric)).then_some(rest)
}

/// How a message ends, by its last line that is not empty: a part of it
/// between ` · ` counts as its start does, `STATUS:` before one or not. A
/// listed text ending in a colon takes a number, and 0 is no question. A line
/// quoted, or indented as code, says nothing, nor does a fence's end.
fn ending(said: &str, texts: &[String]) -> Ending {
    let Some(line) = said.lines().rev().find(|l| !l.trim().is_empty()) else { return Ending::Silent };
    if line.trim_start().starts_with('>') || line.starts_with("    ") || line.starts_with('\t') {
        return Ending::Silent;
    }
    let texts: Vec<(bool, &str)> = texts.iter().map(|t| WaitingTexts::words(t)).filter(|(_, words)| !words.is_empty()).collect();
    let (mut count, mut waits, mut asks, mut status, mut works) = (0, false, false, false, false);
    for part in bare(line).split('·') {
        let (stated, part) = WaitingTexts::words(part);
        status |= stated;
        // A text listed with `STATUS:` before it wants that of the line too.
        let listed = texts.iter().filter(|(of_status, _)| stated || !of_status).find_map(|(_, t)| Some((*t, after(part, t)?)));
        match listed {
            Some((text, rest)) if text.ends_with(':') => {
                status = true;
                let digits = rest.trim_start_matches([' ', '*', '_', '`']);
                let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
                // A number too long to read is a great many, not none.
                let n = if end == 0 { 0 } else { digits[..end].parse::<u32>().unwrap_or(MOST_COUNTED).min(MOST_COUNTED) };
                count = count.max(n);
                asks |= n > 0;
            }
            Some(_) => (waits, asks) = (true, true),
            None => works |= stated && after(part, "WORKING").is_some(),
        }
    }
    match (asks, status) {
        (true, _) => Ending::Asks { count, waits, goes_on: works && !waits },
        (false, true) => Ending::Settled,
        (false, false) => Ending::Silent,
    }
}

/// Text Luna typed into the chat, by how it opens: a notice of its own, or
/// what another session sent. The person said none of it.
fn typed_by_luna(text: &str) -> bool {
    let opens =
        |start: &str, end: &str| text.strip_prefix(start).and_then(|t| t.split_once(']')).is_some_and(|(tag, _)| tag.ends_with(end));
    opens("[Luna ", "not typed by the user") || opens("[From session ", " via Luna")
}

/// One chat's reports as far as they were read.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Reports {
    /// The conversation read, and the cursor in it past the last message that
    /// changed anything here: what a core started later reads on from.
    transcript: PathBuf,
    provider: Option<Provider>,
    from: u64,
    /// How far this core has read.
    #[serde(skip)]
    read: u64,
    /// The key of the last report that asked something: the time it was read,
    /// or the next number, so that no later one repeats it.
    last: u64,
    /// How many questions the person was left with at the last report since
    /// their last message.
    count: u32,
    question: Option<Question>,
    /// The person cleared it: hidden until something is worth telling again.
    cleared: bool,
}

impl Reports {
    /// Takes in one message; whether it was one that says anything here.
    fn take(&mut self, message: &Message, texts: &[String]) -> bool {
        if message.role == "user" {
            if typed_by_luna(&message.text) {
                return false;
            }
            self.settle();
            return true;
        }
        if !message.final_answer {
            return false;
        }
        match ending(&message.text, texts) {
            Ending::Silent => return false,
            Ending::Settled => self.settle(),
            Ending::Asks { count, waits, goes_on } => {
                self.last = crate::throttle::now_ms().max(self.last + 1);
                let key = self.last.to_string();
                // A chat that goes on says the same question in every report.
                let news = waits || count > self.count;
                let tell = match self.question.take() {
                    Some(was) if !news => was.tell,
                    _ => key.clone(),
                };
                self.cleared &= !news;
                self.count = count.max(1);
                self.question = Some(Question { count, waits, goes_on, key, tell });
            }
        }
        true
    }

    fn settle(&mut self) {
        (self.count, self.question, self.cleared) = (0, None, false);
    }

    /// Reads on in `path`. `resumed`: the chat's session went on from an
    /// earlier one, so what is there at a first look was said before it.
    fn read_on(&mut self, path: &Path, provider: Provider, resumed: bool, texts: &[String]) {
        let Ok(at) = std::fs::metadata(path) else { return };
        let moved = self.transcript != path;
        let first = self.transcript.as_os_str().is_empty();
        // The same conversation gone on in another file: what it asked stands,
        // told as it was. Whether what was said before is there again.
        let forked = (moved && !first).then(|| forked_off(path, provider, &self.transcript)).flatten();
        let history = if !moved {
            at.len() < self.read
        } else if first {
            resumed
        } else if let Some(copied) = forked {
            copied
        } else {
            // Another conversation: the person went to it, and what the last
            // one asked stays behind there.
            let made = |p: &Path| std::fs::metadata(p).and_then(|m| m.created()).ok();
            !matches!((made(path), made(&self.transcript)), (Some(now), Some(was)) if now > was)
        };
        if moved {
            (self.transcript, self.provider) = (path.to_owned(), Some(provider));
        }
        if forked == Some(false) {
            (self.read, self.from) = (0, 0);
        } else if moved || history {
            self.settle();
            self.read = if history { at.len().saturating_sub(HISTORY) } else { 0 };
            self.from = self.read;
        } else if at.len() == self.read {
            return;
        }
        let mut said = false;
        loop {
            let most = Most::bytes(1024 * 1024);
            let heard = match provider {
                Provider::Claude => crate::claude::session::heard_from(path, self.read, history, most),
                Provider::Codex => crate::codex::session::heard_from(path, self.read, most),
            };
            // The readers start over in a file shorter than the cursor.
            if heard.cursor < self.read {
                return;
            }
            self.read = heard.cursor;
            for message in &heard.messages {
                said |= self.take(message, texts);
            }
            if said || moved || history {
                self.from = heard.cursor;
            }
            if !heard.more {
                break;
            }
        }
        // Said before Luna looked: shown, and nobody is called to it.
        if let Some(q) = self.question.as_mut().filter(|_| history) {
            q.tell.clear();
        }
    }

    /// Reads on in the transcript read last: its session does not run, or has
    /// yet to show one.
    fn read_last(&mut self, texts: &[String]) {
        if let Some(provider) = self.provider {
            let path = self.transcript.clone();
            // Deleted or put away, while its folder is there to say so: there is
            // nothing left to answer.
            let gone = |p: &Path| std::fs::metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            if gone(&path) && path.parent().is_some_and(Path::is_dir) {
                self.settle();
                return;
            }
            self.read_on(&path, provider, true, texts);
        }
    }

    fn shown(&self) -> Option<Question> {
        self.question.clone().filter(|_| !self.cleared)
    }
}

/// Whether the conversation at `path` was forked off the one at `last`, and if so
/// whether it holds what was said there as if said in it: Claude Code marks the
/// lines it copies, which its reader leaves out, and Codex copies none, or, an
/// older one, all of them unmarked.
fn forked_off(path: &Path, provider: Provider, last: &Path) -> Option<bool> {
    let (id, copied) = match provider {
        Provider::Claude => (crate::claude::session::forked_from(path)?, false),
        Provider::Codex => crate::codex::session::forked_from(path)?,
    };
    // Claude Code names the file by the session, Codex ends the name on it.
    last.file_stem()?.to_str()?.ends_with(&id).then_some(copied)
}

/// Whether `path` is the chat's for certain. A Claude Code chat gone on from an
/// earlier session is found by its folder until its own registry entry is there,
/// and that may be another chat's: moved there and back, its question would be
/// lost, or told again.
fn surely_its(path: &Path, probe: &crate::pty::ActivityProbe) -> bool {
    probe.provider != Provider::Claude
        || probe.resume.is_none()
        || crate::claude::session::named_transcript(probe.pid, probe.resume.as_deref(), &probe.account_path).is_some_and(|p| p == path)
}

pub(super) type Chats = BTreeMap<String, Reports>;

/// Every chat's reports. A read of a transcript is done under it, so it is taken
/// before the registry, never under it.
pub(super) fn chats() -> MutexGuard<'static, Chats> {
    static CHATS: Mutex<Chats> = Mutex::new(BTreeMap::new());
    CHATS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the chat's last report asks of its person, read up to now. It stands
/// while no session of the chat runs, too: neither an exit nor a restart
/// answers it. Settings never read are nobody's choice, and say nothing.
pub fn question_of(id: &str) -> Option<Question> {
    question_by(id, &crate::settings::known().ok()?.waiting_texts)
}

fn question_by(id: &str, listed: &WaitingTexts) -> Option<Question> {
    let pty = crate::pty::manager();
    let probe = pty.probe(id);
    if probe.is_some() && !is_persons_chat(id) {
        return None;
    }
    let seen = probe.and_then(|probe| Some((transcript_seen(pty, id).0?, probe)));
    let mut chats = chats();
    // Turned off, the reports are read past all the same: turned on again, it
    // goes by those from then on.
    let texts: &[String] = if listed.on { &listed.texts } else { &[] };
    let asked = match seen {
        Some((path, probe)) => {
            let asked = chats.entry(id.to_owned()).or_default();
            if asked.transcript == path || surely_its(&path, &probe) {
                asked.read_on(&path, probe.provider, probe.resume.is_some(), texts);
            } else {
                asked.read_last(texts);
            }
            asked
        }
        // Only a chat of the person's is ever in here.
        None => {
            let asked = chats.get_mut(id)?;
            asked.read_last(texts);
            asked
        }
    };
    if !listed.on && asked.question.is_some() {
        asked.settle();
    }
    asked.shown()
}

/// The person says it is dealt with. Only the report they saw (`key`): one
/// that came meanwhile stands.
pub fn clear_question(id: String, key: String) {
    if let Some(asked) = chats().get_mut(&id).filter(|a| a.question.as_ref().is_some_and(|q| q.key == key)) {
        asked.cleared = true;
    }
}

/// What the next core goes on from.
pub(super) fn saved_questions() -> Chats {
    chats().clone()
}

pub(super) fn take_up_questions(saved: Chats) {
    let mut chats = chats();
    for (id, mut asked) in saved {
        asked.read = asked.from;
        chats.entry(id).or_insert(asked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Provider;
    use serde_json::json;

    fn texts() -> Vec<String> {
        WaitingTexts::default().texts
    }

    fn ends(said: &str) -> Ending {
        ending(said, &texts())
    }

    #[test]
    fn a_report_is_read_by_its_last_line() {
        let waits = |count| Ending::Asks { count, waits: true, goes_on: false };
        let goes_on = |count| Ending::Asks { count, waits: false, goes_on: true };
        let neither = |count| Ending::Asks { count, waits: false, goes_on: false };
        for (said, want) in [
            ("Ship it?\n\nAWAITING OPERATOR", waits(0)),
            ("Ship it?\n\n`STATUS: AWAITING OPERATOR · QUESTIONS: 2`\n\n", waits(2)),
            ("**STATUS: AWAITING OPERATOR**", waits(0)),
            ("STATUS: **AWAITING OPERATOR**: which one?", waits(0)),
            ("On it.\nSTATUS: WORKING · QUESTIONS: 1", goes_on(1)),
            ("`STATUS: WORKING` · `QUESTIONS: 12`", goes_on(12)),
            // A status that says neither, or none.
            ("STATUS: BLOCKED · QUESTIONS: 1", neither(1)),
            ("STATUS: SESSION COMPLETE · QUESTIONS: 1", neither(1)),
            ("**QUESTIONS:** 3", neither(3)),
            // More than can be read is not none.
            ("STATUS: WORKING · QUESTIONS: 99999999999999999999", goes_on(MOST_COUNTED)),
            ("QUESTIONS: 5000", neither(MOST_COUNTED)),
            ("STATUS: WORKING", Ending::Settled),
            ("`STATUS: SESSION COMPLETE`", Ending::Settled),
            ("STATUS: WORKING · QUESTIONS: 0", Ending::Settled),
            ("QUESTIONS: none", Ending::Settled),
            ("Done.", Ending::Silent),
            ("", Ending::Silent),
            // Quoted, in code, along the way, or another word.
            ("> STATUS: AWAITING OPERATOR", Ending::Silent),
            ("    AWAITING OPERATOR", Ending::Silent),
            ("```\nAWAITING OPERATOR\n```", Ending::Silent),
            ("`AWAITING OPERATOR` is the text it looks for", Ending::Silent),
            ("The text is AWAITING OPERATOR", Ending::Silent),
            ("AWAITING OPERATORS", Ending::Silent),
            ("AWAITING OPERATOR\n\nNever mind, found it.", Ending::Silent),
        ] {
            assert_eq!(ends(said), want, "{said:?}");
        }
        assert_eq!(ending("AWAITING OPERATOR", &[]), Ending::Silent, "nothing listed");
    }

    /// A text is listed as people write it: with `STATUS:`, which the line must
    /// have then too, or with marks round it.
    #[test]
    fn a_listed_text_matches_without_its_marks_and_with_its_status() {
        let waits = Ending::Asks { count: 0, waits: true, goes_on: false };
        for (listed, said, want) in [
            ("STATUS: BLOCKED", "`STATUS: BLOCKED`", waits),
            ("STATUS: BLOCKED", "**STATUS:** BLOCKED · PR 12", waits),
            ("STATUS: BLOCKED", "BLOCKED", Ending::Silent),
            ("STATUS: BLOCKED", "STATUS: WORKING", Ending::Settled),
            ("BLOCKED", "STATUS: BLOCKED", waits),
            ("**BLOCKED**", "BLOCKED", waits),
            ("`STATUS: ASKS:`", "STATUS: ASKS: 2", Ending::Asks { count: 2, waits: false, goes_on: false }),
            ("STATUS:", "STATUS: WORKING", Ending::Settled),
        ] {
            assert_eq!(ending(said, &[listed.into()]), want, "{listed:?} in {said:?}");
        }
    }

    fn message(role: &str, text: &str) -> Message {
        Message { role: role.into(), text: text.into(), after_cli: false, joined: false, final_answer: role == "assistant" }
    }

    /// Takes each of them in; what is shown after the last.
    fn after_all(asked: &mut Reports, said: &[(&str, &str)]) -> Option<Question> {
        for (role, text) in said {
            asked.take(&message(role, text), &texts());
        }
        asked.shown()
    }

    const WORKING_1: (&str, &str) = ("assistant", "STATUS: WORKING · QUESTIONS: 1");
    const WORKING_2: (&str, &str) = ("assistant", "STATUS: WORKING · QUESTIONS: 2");
    const AWAITING: (&str, &str) = ("assistant", "STATUS: AWAITING OPERATOR");

    #[test]
    fn a_chat_that_goes_on_is_told_of_when_its_questions_grow() {
        let mut asked = Reports::default();
        let first = after_all(&mut asked, &[WORKING_1]).unwrap();
        let again = after_all(&mut asked, &[WORKING_1]).unwrap();
        assert_ne!(first.key, again.key, "another report");
        assert_eq!(first.tell, again.tell, "with the same question");
        let more = after_all(&mut asked, &[WORKING_2]).unwrap();
        assert_ne!(more.tell, again.tell);
        let fewer = after_all(&mut asked, &[WORKING_1]).unwrap();
        assert_eq!(fewer.tell, more.tell);
        assert_ne!(after_all(&mut asked, &[WORKING_2]).unwrap().tell, fewer.tell, "up again");
        let told = asked.shown().unwrap().tell;
        let since = after_all(&mut asked, &[("user", "Take the first."), WORKING_1]).unwrap();
        assert_ne!(since.tell, told, "the first since the person wrote");
        // One that waits is told of each time.
        let waits = after_all(&mut asked, &[AWAITING]).unwrap();
        assert_ne!(waits.tell, since.tell);
        assert_ne!(after_all(&mut asked, &[AWAITING]).unwrap().tell, waits.tell);
    }

    #[test]
    fn the_person_or_a_status_without_a_question_ends_it() {
        let stands = |said: (&str, &str)| after_all(&mut Reports::default(), &[AWAITING, said]).is_some();
        assert!(!stands(("user", "Yes, ship it.")));
        assert!(!stands(("assistant", "STATUS: WORKING")));
        assert!(!stands(("assistant", "`STATUS: SESSION COMPLETE`")));
        assert!(stands(("assistant", "A helper finished; nothing new.")));
        assert!(stands(("user", "[Luna notice, not typed by the user] Your helper \"tests\" finished its turn.")));
        assert!(stands(("user", "[From session 5f0c via Luna] The build is green.")));
        assert!(!stands(("user", "[From session notes] what does this mean?")));
        let working = Message { final_answer: false, ..message("assistant", "STATUS: WORKING") };
        let mut asked = Reports::default();
        after_all(&mut asked, &[AWAITING]);
        asked.take(&working, &texts());
        assert!(asked.shown().is_some(), "a message along the way is no answer");
    }

    #[test]
    fn a_question_cleared_by_hand_stays_so_until_there_is_news() {
        let mut asked = Reports::default();
        after_all(&mut asked, &[WORKING_1]);
        asked.cleared = true;
        assert!(after_all(&mut asked, &[WORKING_1]).is_none(), "the same question in the next report");
        assert!(after_all(&mut asked, &[WORKING_2]).is_some());
        asked.cleared = true;
        assert!(after_all(&mut asked, &[AWAITING]).is_some());
    }

    struct Transcript(PathBuf, Provider);

    impl Transcript {
        fn new(name: &str, provider: Provider) -> Self {
            let path = std::env::temp_dir().join(format!("luna-question-{name}-{}.jsonl", std::process::id()));
            std::fs::write(&path, "").unwrap();
            Self(path, provider)
        }

        /// One line of the CLI's own, as each writes it.
        fn say(&self, role: &str, text: &str) {
            let lines = match (self.1, role) {
                (Provider::Claude, "user") => vec![json!({ "type": "user", "message": { "role": "user", "content": text } })],
                (Provider::Claude, _) => vec![json!({
                    "type": "assistant",
                    "message": { "role": "assistant", "stop_reason": "end_turn", "content": [{ "type": "text", "text": text }] },
                })],
                (Provider::Codex, "user") => vec![
                    json!({ "type": "event_msg", "payload": { "type": "task_started" } }),
                    json!({ "type": "response_item", "payload": { "type": "message", "role": "user", "content": [{ "type": "input_text", "text": text }] } }),
                ],
                (Provider::Codex, _) => vec![
                    json!({ "type": "response_item", "payload": { "type": "message", "role": "assistant", "phase": "final_answer", "content": [{ "type": "output_text", "text": text }] } }),
                    json!({ "type": "event_msg", "payload": { "type": "task_complete", "last_agent_message": text } }),
                ],
            };
            for line in lines {
                self.line(&line);
            }
        }

        fn line(&self, line: &serde_json::Value) {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().append(true).open(&self.0).unwrap();
            writeln!(file, "{line}").unwrap();
        }

        fn look(&self, asked: &mut Reports, resumed: bool) -> Option<Question> {
            asked.read_on(&self.0, self.1, resumed, &texts());
            asked.shown()
        }
    }

    impl Drop for Transcript {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn both_clis_transcripts_are_read_on_as_they_grow() {
        for provider in [Provider::Claude, Provider::Codex] {
            let t = Transcript::new(&format!("grow-{provider:?}"), provider);
            let mut asked = Reports::default();
            assert_eq!(t.look(&mut asked, false), None);
            t.say("user", "Go on.");
            t.say("assistant", "Which one?\n\n`STATUS: WORKING · QUESTIONS: 1`");
            let first = t.look(&mut asked, false).unwrap();
            assert_eq!((first.count, first.goes_on, first.tell.is_empty()), (1, true, false), "{provider:?}");
            assert_eq!(t.look(&mut asked, false), Some(first.clone()), "nothing new");
            t.say("user", "[Luna notice, not typed by the user] Your helper finished its turn.");
            t.say("assistant", "STATUS: AWAITING OPERATOR");
            let waits = t.look(&mut asked, false).unwrap();
            assert_eq!((waits.count, waits.goes_on), (0, false));
            assert_ne!(waits.tell, first.tell);
            t.say("user", "The first.");
            assert_eq!(t.look(&mut asked, false), None, "{provider:?}");
        }
    }

    /// The core after this one shows what stood, cleared what was, and calls
    /// nobody again.
    #[test]
    fn a_question_outlives_the_core_without_being_told_again() {
        for provider in [Provider::Claude, Provider::Codex] {
            let t = Transcript::new(&format!("restart-{provider:?}"), provider);
            let mut asked = Reports::default();
            t.say("user", "Go on.");
            t.say("assistant", "STATUS: WORKING · QUESTIONS: 1");
            let stood = t.look(&mut asked, false).unwrap();
            t.say("assistant", "No status here.");
            t.look(&mut asked, false);
            let restarted = |asked: &Reports| {
                let mut next: Reports = serde_json::from_value(serde_json::to_value(asked).unwrap()).unwrap();
                next.read = next.from;
                next
            };
            let mut next = restarted(&asked);
            assert_eq!(t.look(&mut next, true), Some(stood.clone()), "{provider:?}");
            t.say("assistant", "STATUS: WORKING · QUESTIONS: 1");
            assert_eq!(t.look(&mut next, true).unwrap().tell, stood.tell);
            next.cleared = true;
            assert_eq!(t.look(&mut restarted(&next), true), None);
        }
    }

    /// The command and skill lines as Claude Code 2.1.358 writes them, and a
    /// subagent's message taken into the turn under way, as 2.1.357 does.
    #[test]
    fn a_skill_is_the_persons_word_and_another_sessions_message_is_not() {
        let stands = |line: serde_json::Value| {
            let t = Transcript::new("line", Provider::Claude);
            t.say("assistant", "STATUS: AWAITING OPERATOR");
            t.line(&line);
            t.look(&mut Reports::default(), false).is_some()
        };
        let user = |content: &str| json!({ "type": "user", "origin": { "kind": "human" }, "turnOrigin": "human", "message": { "role": "user", "content": content } });
        assert!(!stands(user(
            "<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>the first</command-args>"
        )));
        assert!(stands(user(
            "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args></command-args>"
        )));
        assert!(stands(user("<local-command-stdout>Set model to Opus</local-command-stdout>")));
        let mut scheduled = user("<command-message>review</command-message>\n<command-name>/review</command-name>");
        (scheduled["origin"], scheduled["turnOrigin"]) = (serde_json::Value::Null, "scheduled".into());
        assert!(stands(scheduled), "a schedule gave it");
        let queued = |origin: serde_json::Value, prompt: &str| json!({ "type": "attachment", "attachment": { "type": "queued_command", "prompt": prompt, "origin": origin } });
        assert!(stands(queued(json!({ "kind": "peer", "from": "tests" }), "<agent-message from=\"tests\">\nAll green.\n</agent-message>")));
        assert!(!stands(queued(json!({ "kind": "human" }), "Ship it.")));
        // With no word of where it came from, the tag tells.
        let bare_line = |content: &str| json!({ "type": "user", "message": { "role": "user", "content": content } });
        assert!(stands(bare_line("<cross-session-message from=\"a\">\nDone.\n</cross-session-message>")));
        assert!(stands(bare_line("<teammate-message teammate_id=\"a\">\nDone.\n</teammate-message>")));
        assert!(!stands(user("<agent-message> is what I saw, why?")), "the person's own, by its origin");
    }

    /// Codex writes a skill as the words typed, and its text after them.
    #[test]
    fn a_skill_ends_the_question_in_codex() {
        let t = Transcript::new("skill", Provider::Codex);
        t.say("assistant", "STATUS: AWAITING OPERATOR");
        let mut asked = Reports::default();
        assert!(t.look(&mut asked, false).is_some());
        t.say("user", "$review the first");
        t.say("user", "<skill>\n<name>review</name>\n</skill>");
        assert_eq!(t.look(&mut asked, false), None);
    }

    /// A look between a Codex message with no `phase` and the end of its turn:
    /// the turn's end makes it the answer, once.
    #[test]
    fn a_codex_answer_read_before_its_turn_ended_is_taken_when_it_does() {
        let t = Transcript::new("race", Provider::Codex);
        let said = "Which one?\n\nSTATUS: AWAITING OPERATOR";
        let message = |phase: Option<&str>| {
            let mut payload = json!({ "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": said }] });
            if let Some(phase) = phase {
                payload["phase"] = phase.into();
            }
            json!({ "type": "response_item", "payload": payload })
        };
        let end = json!({ "type": "event_msg", "payload": { "type": "task_complete", "last_agent_message": said } });
        t.say("user", "Go on.");
        let mut asked = Reports::default();
        t.line(&message(None));
        assert_eq!(t.look(&mut asked, false), None, "no word that it is the answer");
        t.line(&end);
        let first = t.look(&mut asked, false).expect("its turn ended on it");
        t.say("user", "Again.");
        t.line(&message(Some("final_answer")));
        let second = t.look(&mut asked, false).unwrap();
        assert_ne!(second.key, first.key);
        t.line(&end);
        assert_eq!(t.look(&mut asked, false), Some(second), "one report, not two");
    }

    /// Claude Code copies the conversation into the fork, each line marked;
    /// Codex names the one it left and copies nothing (0.180.0).
    #[test]
    fn a_fork_keeps_the_question_and_tells_nothing_again() {
        for provider in [Provider::Claude, Provider::Codex] {
            let t = Transcript::new(&format!("forked-{provider:?}"), provider);
            let mut asked = Reports::default();
            t.say("user", "Go on.");
            t.say("assistant", "STATUS: AWAITING OPERATOR");
            let stood = t.look(&mut asked, false).unwrap();
            // A file made in the same tick is no newer one.
            std::thread::sleep(std::time::Duration::from_millis(30));
            let fork = Transcript::new(&format!("fork-{provider:?}"), provider);
            let left = t.0.file_stem().unwrap().to_str().unwrap();
            match provider {
                Provider::Claude => fork.line(&json!({
                    "type": "assistant", "forkedFrom": { "sessionId": left, "messageUuid": "m" },
                    "message": { "role": "assistant", "stop_reason": "end_turn", "content": [{ "type": "text", "text": "STATUS: AWAITING OPERATOR" }] },
                })),
                Provider::Codex => fork.line(&json!({ "type": "session_meta", "payload": { "id": "f", "forked_from_id": left, "history_mode": "paginated" } })),
            }
            assert_eq!(fork.look(&mut asked, false), Some(stood.clone()), "{provider:?}");
            fork.say("assistant", "STATUS: AWAITING OPERATOR");
            assert_ne!(fork.look(&mut asked, false).unwrap().tell, stood.tell, "a report of its own");
            fork.say("user", "The first.");
            assert_eq!(fork.look(&mut asked, false), None);
        }
        // An older Codex copied it all, with no mark: shown, and told by nobody.
        let t = Transcript::new("copied", Provider::Codex);
        let mut asked = Reports::default();
        t.say("assistant", "STATUS: AWAITING OPERATOR");
        t.look(&mut asked, false);
        let fork = Transcript::new("copy", Provider::Codex);
        let left = t.0.file_stem().unwrap().to_str().unwrap();
        fork.line(&json!({ "type": "session_meta", "payload": { "id": "f", "forked_from_id": left } }));
        fork.say("assistant", "STATUS: AWAITING OPERATOR");
        assert_eq!(fork.look(&mut asked, false).map(|q| q.tell), Some(String::new()));
    }

    #[test]
    fn what_was_asked_before_luna_looked_is_shown_and_not_told() {
        let t = Transcript::new("history", Provider::Claude);
        t.say("user", "Go on.");
        t.say("assistant", "STATUS: AWAITING OPERATOR");
        let mut asked = Reports::default();
        assert_eq!(t.look(&mut asked, true).map(|q| q.tell), Some(String::new()));
        t.say("assistant", "STATUS: AWAITING OPERATOR");
        assert!(!t.look(&mut asked, true).unwrap().tell.is_empty());
    }

    /// A live chat of the person's, a helper beside it, and the setting.
    #[test]
    fn only_a_persons_chat_asks_and_only_while_the_setting_is_on() {
        let (chat, helper) = ("question-chat", "question-helper");
        let on = WaitingTexts::default();
        let register = |id: &str, parent: Option<&str>| {
            crate::agents::register(id, Provider::Claude, "C:/p", "C:/acc/anthropic/one", parent, false, json!({}));
        };
        register(chat, None);
        register(helper, Some(chat));
        let terminals = [chat, helper].map(|id| crate::pty::notice_terminal(id, Provider::Claude, false));
        let transcripts = [chat, helper].map(|id| Transcript::new(id, Provider::Claude));
        for (id, t) in [chat, helper].into_iter().zip(&transcripts) {
            t.say("assistant", "STATUS: AWAITING OPERATOR");
            crate::agents::read::transcripts().lock().unwrap().insert(id.into(), t.0.clone());
        }
        assert_eq!(question_by(helper, &on), None, "its parent answers");
        let asks = question_by(chat, &on).expect("asks");
        clear_question(chat.into(), "another".into());
        assert_eq!(question_by(chat, &on), Some(asks.clone()), "not the report the person saw");
        clear_question(chat.into(), asks.key);
        assert_eq!(question_by(chat, &on), None);
        transcripts[0].say("assistant", "STATUS: AWAITING OPERATOR");
        assert!(question_by(chat, &on).is_some());
        assert!(saved_questions().contains_key(chat));

        let off = WaitingTexts { on: false, ..on.clone() };
        assert_eq!(question_by(chat, &off), None);
        transcripts[0].say("assistant", "STATUS: AWAITING OPERATOR");
        assert_eq!(question_by(chat, &off), None);
        assert_eq!(question_by(chat, &on), None, "what came while it was off is past");

        // Its CLI ends: what it asked stands, also in a core that has not run
        // the chat, until the person answers it somewhere.
        transcripts[0].say("assistant", "STATUS: AWAITING OPERATOR");
        let asks = question_by(chat, &on).expect("asks");
        drop(terminals);
        assert_eq!(question_by(chat, &on), Some(asks.clone()), "its CLI ended");
        let saved = serde_json::from_value(serde_json::to_value(saved_questions()).unwrap()).unwrap();
        crate::agents::forget(chat);
        assert_eq!(question_by(chat, &on), None);
        take_up_questions(saved);
        assert_eq!(question_by(chat, &on), Some(asks.clone()), "a core started since, the chat not opened in it");
        clear_question(chat.into(), asks.key);
        assert_eq!(question_by(chat, &on), None);
        transcripts[0].say("assistant", "STATUS: AWAITING OPERATOR");
        assert!(question_by(chat, &on).is_some(), "written as it ended, read after");
        transcripts[0].say("user", "The first.");
        assert_eq!(question_by(chat, &on), None);
        for id in [helper, chat] {
            crate::agents::forget(id);
        }
        assert!(!saved_questions().contains_key(chat));
    }

    /// Two chats in one folder, one gone on from an earlier session and yet to
    /// write its registry entry: the other's looks like its own by the folder.
    #[test]
    fn a_resumed_chat_does_not_go_by_another_chats_conversation() {
        let (id, on) = ("question-resumed", WaitingTexts::default());
        let account = std::env::temp_dir().join(format!("luna-question-account-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&account);
        std::fs::create_dir_all(account.join("sessions")).unwrap();
        let acct = account.to_string_lossy().into_owned();
        let cwd = if cfg!(windows) { "E:\\p" } else { "/p" };
        let of = |session: &str| {
            let path = crate::claude::session::transcript_file(&acct, cwd, session);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            path
        };
        let (own, other) = (Transcript(of("own"), Provider::Claude), Transcript(of("other"), Provider::Claude));
        own.say("assistant", "STATUS: AWAITING OPERATOR");
        other.say("assistant", "STATUS: AWAITING OPERATOR · QUESTIONS: 7");
        let register = |session: &str| {
            let entry = json!({ "pid": std::process::id(), "sessionId": session, "cwd": cwd, "startedAt": u64::MAX, "entrypoint": "cli" });
            std::fs::write(account.join("sessions").join(format!("{session}.json")), entry.to_string()).unwrap();
        };
        crate::agents::register(id, Provider::Claude, cwd, &acct, None, false, json!({}));
        let terminal = crate::pty::notice_terminal(id, Provider::Claude, false);
        terminal.resumed("own", cwd, &acct);
        register("other");
        let seen = || transcript_seen(crate::pty::manager(), id).0;
        assert_eq!(seen().as_ref(), Some(&other.0), "by the folder");
        assert_eq!(question_by(id, &on), None, "with nothing of its own read yet");

        register("own");
        assert_eq!(seen().as_ref(), Some(&own.0));
        let asks = question_by(id, &on).expect("its own");
        assert_eq!(asks.count, 0);
        clear_question(id.into(), asks.key);
        std::fs::remove_file(account.join("sessions").join("own.json")).unwrap();
        assert_eq!(seen().as_ref(), Some(&other.0));
        assert_eq!(question_by(id, &on), None, "not the other's, and cleared as it was");
        register("own");
        assert_eq!(question_by(id, &on), None, "nor told again");
        drop(terminal);
        crate::agents::forget(id);
        let _ = std::fs::remove_dir_all(&account);
    }

    #[test]
    fn a_question_goes_with_its_transcript() {
        let t = Transcript::new("gone", Provider::Codex);
        t.say("assistant", "STATUS: AWAITING OPERATOR");
        let mut asked = Reports::default();
        assert!(t.look(&mut asked, false).is_some());
        asked.read_last(&texts());
        assert!(asked.shown().is_some());
        std::fs::remove_file(&t.0).unwrap();
        asked.read_last(&texts());
        assert_eq!(asked.shown(), None);
    }

    #[test]
    fn another_conversation_leaves_the_question_behind() {
        let (old, new) = (Transcript::new("old", Provider::Claude), Transcript::new("new", Provider::Claude));
        old.say("assistant", "STATUS: AWAITING OPERATOR");
        let mut asked = Reports::default();
        assert!(old.look(&mut asked, false).is_some());
        assert_eq!(new.look(&mut asked, false), None);
    }
}
