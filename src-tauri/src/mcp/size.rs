//! How long one answer of a tool may be, and what becomes of one that is
//! longer. Codex keeps 10,000 tokens of a tool's result, at four bytes each,
//! and cuts the rest out of its middle; Claude Code takes 25,000 tokens or
//! 50,000 characters and puts a longer result in a file
//! (docs/cli-compatibility.md). So all here counts bytes, as Codex does, which
//! also weighs text beyond ASCII, of which a token holds fewer characters. What
//! is counted is the text a CLI is handed: an answer's JSON, where a quote or a
//! line's end of a message takes two bytes, and the screens beside it.
//!
//! A tool with a cursor ends its answer at it (agents/read.rs, agents/list.rs).
//! Every other is held here, at the one way out of all of them (`answered`):
//! what does not fit is in a file whole, as a notice's answer is, and the
//! answer says how much that is and names the file. None is cut unsaid.

use super::content;
use crate::agents::Reader;
use serde::Serialize;
use serde_json::{json, Map, Value};

/// The most one answer comes to, in bytes. Under Codex's 40,000 with room for
/// what it puts around a result, and so far that text of which nearly every
/// byte is a token, such as base64, stays under Claude Code's.
pub(crate) const ANSWER: usize = 30_000;

/// The most of an error: Claude Code keeps 5,000 characters of each end of one
/// that is over some 11,000.
const ERROR: usize = 8_000;

/// What a character comes to in a string of an answer's JSON.
fn escaped(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        c if c < ' ' => 6,
        c => c.len_utf8(),
    }
}

/// A text that is to be a string of an answer.
pub(crate) fn of_text(text: &str) -> usize {
    text.chars().map(escaped).sum()
}

/// A value of an answer, with what stands between two.
pub(crate) fn of_value(value: &impl Serialize) -> usize {
    serde_json::to_string(value).map_or(0, |text| text.len()) + 1
}

/// A whole answer, its screens beside it.
pub(crate) fn of_answer(answer: &Value) -> usize {
    content(answer.clone()).iter().filter_map(|block| block["text"].as_str()).map(str::len).sum()
}

/// The start of `text` that there is `room` for: whole characters, and whole
/// lines unless the last one is half of it.
pub(crate) fn head(text: &str, mut room: usize) -> &str {
    let past = text.char_indices().find(|(_, c)| match room.checked_sub(escaped(*c)) {
        Some(left) => {
            room = left;
            false
        }
        None => true,
    });
    let Some((end, _)) = past else { return text };
    let lines = text[..end].rfind('\n').map_or(0, |at| at + 1);
    &text[..if lines * 2 >= end { lines } else { end }]
}

/// Its end, the same way: a screen's last lines are the ones that matter. As a
/// screen goes out, not escaped.
fn tail(text: &str, room: usize) -> &str {
    let mut from = text.len().saturating_sub(room);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let kept = &text[from..];
    if from == 0 || text[..from].ends_with('\n') {
        return kept;
    }
    kept.split_once('\n').map(|(_, lines)| lines).filter(|lines| lines.len() * 2 >= kept.len()).unwrap_or(kept)
}

/// `text` held to `room`: its start, how much more there is, and `rest`, where
/// that is to be had.
pub(crate) fn cut(text: &str, room: usize, rest: &str) -> String {
    let mark = |more: usize| format!("\n\n[cut: {more} more characters; {rest}]");
    let all = text.chars().count();
    let head = head(text, room.saturating_sub(of_text(&mark(all))));
    format!("{head}{}", mark(all - head.chars().count()))
}

const NO_FILE: &str = "no file could be written for them";

/// `text` whole in a file the session `reader` can open, by its path.
fn kept(reader: Reader, name: &str, text: &str) -> Option<String> {
    crate::agents::note_file(reader, name, text).map(|path| path.to_string_lossy().into_owned())
}

/// `cut`, with the whole of it in `file`, or `without` one where it says.
fn cut_to(file: Option<String>, text: &str, room: usize, without: &str) -> String {
    cut(text, room, &file.map_or(without.into(), |path| format!("whole: {path}")))
}

/// An error's text for `reader`, held to what is kept of one.
pub(super) fn error(reader: Reader, text: String) -> String {
    if of_text(&text) <= ERROR {
        text
    } else {
        cut_to(kept(reader, "error", &text), &text, ERROR, NO_FILE)
    }
}

/// A tool's answer to `reader` as its blocks, held to `ANSWER`; `name` is for the files.
pub(super) fn answered(reader: Reader, name: &str, mut answer: Value) -> Vec<Value> {
    if of_answer(&answer) > ANSWER {
        screens(reader, name, &mut answer);
        replies(reader, name, &mut answer);
        fields(reader, name, &mut answer);
    }
    content(answer)
}

/// Each session's part of an answer: the answer, or every one of `results`.
fn sessions(answer: &mut Value) -> Vec<&mut Map<String, Value>> {
    if answer["results"].is_array() {
        answer["results"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut).collect()
    } else {
        answer.as_object_mut().into_iter().collect()
    }
}

/// The strings `field` of an answer's sessions, taken out of it.
fn taken(answer: &mut Value, field: &str) -> Vec<Option<String>> {
    let take = |of: &mut Map<String, Value>| match of.get_mut(field) {
        Some(Value::String(text)) => Some(std::mem::take(text)),
        _ => None,
    };
    sessions(answer).into_iter().map(take).collect()
}

fn put_back(answer: &mut Value, field: &str, texts: Vec<Option<String>>) {
    for (of, text) in sessions(answer).into_iter().zip(texts) {
        if let Some(text) = text {
            of.insert(field.into(), text.into());
        }
    }
}

/// What each of `sizes` gets of `room`: the short ones all they need, the rest
/// an even share of what is left.
fn shares(sizes: &[usize], room: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&i| sizes[i]);
    let (mut left, mut others) = (room, sizes.len());
    let mut out = vec![0; sizes.len()];
    for i in order {
        out[i] = sizes[i].min(left / others);
        left -= out[i];
        others -= 1;
    }
    out
}

/// The terminals: no more than a quarter of the answer, their last lines.
fn screens(reader: Reader, name: &str, answer: &mut Value) {
    let mut texts = taken(answer, "screen");
    let sizes: Vec<usize> = texts.iter().map(|text| text.as_ref().map_or(0, String::len)).collect();
    for ((text, size), share) in texts.iter_mut().zip(&sizes).zip(shares(&sizes, ANSWER / 4)) {
        if let Some(text) = text.as_mut().filter(|_| *size > share) {
            let all = kept(reader, name, text).map_or("no file could be written for it".into(), |path| format!("whole: {path}"));
            let mark = |more: usize| format!("[cut: {more} characters above; {all}]\n");
            let count = text.chars().count();
            let shown = tail(text, share.saturating_sub(mark(count).len()));
            *text = format!("{}{shown}", mark(count - shown.chars().count()));
        }
    }
    put_back(answer, "screen", texts);
}

/// What sessions said: all of it that the rest of the answer leaves room for,
/// shared among them. In an answer on several, the rest makes that room first
/// (`rows`).
fn replies(reader: Reader, name: &str, answer: &mut Value) {
    let mut texts = taken(answer, "reply");
    let sizes: Vec<usize> = texts.iter().map(|text| text.as_deref().map_or(0, of_text)).collect();
    put_back(answer, "reply", texts.iter().map(|text| text.as_ref().map(|_| String::new())).collect());
    rows(reader, name, answer, ANSWER - sizes.iter().sum::<usize>().min(ANSWER / 4));
    let room = ANSWER.saturating_sub(of_answer(answer)).max(ANSWER / 4);
    let ids: Vec<String> = sessions(answer).iter().map(|of| of.get("id").and_then(Value::as_str).unwrap_or(name).to_owned()).collect();
    for (((text, size), share), id) in texts.iter_mut().zip(&sizes).zip(shares(&sizes, room)).zip(ids) {
        if let Some(text) = text.as_mut().filter(|_| *size > share) {
            // Collected by now, so no notice brings it again.
            let file = crate::agents::copy_file(reader, &id, text).map(|path| path.to_string_lossy().into_owned());
            *text = cut_to(file, text, share, &format!("{NO_FILE}: read luna_message_list with id {id}"));
        }
    }
    put_back(answer, "reply", texts);
}

/// The fewest bytes of a field worth a file: what names the file takes nearly
/// as many.
const WORTH: usize = 400;

/// Holds an answer on several sessions to `room` by what is long inside its
/// rows, so that each session is still in it with how it went and the id of
/// what it asks: short rows stay as they are, the others share what is left.
fn rows(reader: Reader, name: &str, answer: &mut Value, room: usize) {
    let over = of_answer(answer).saturating_sub(room);
    if over == 0 || !answer["results"].is_array() {
        return;
    }
    // They go out beside the JSON, held already.
    let shown = taken(answer, "screen");
    let mut of = sessions(answer);
    let sizes: Vec<usize> = of.iter().map(of_value).collect();
    let room = sizes.iter().sum::<usize>().saturating_sub(over);
    for (row, share) in of.iter_mut().zip(shares(&sizes, room)) {
        let name = row.get("id").and_then(Value::as_str).unwrap_or(name).to_owned();
        while of_value(row) > share {
            let Some(field) = longest(row).filter(|field| of_value(&row[field]) > WORTH) else { break };
            take_out(reader, &name, row, &field);
        }
    }
    put_back(answer, "screen", shown);
}

/// The longest field of `fields` that can go to a file: not what says which
/// session this is, how it went and what is not here.
fn longest(fields: &Map<String, Value>) -> Option<String> {
    let kept = ["id", "outcome", "state", "askId", "leftOut"];
    let others = fields.iter().filter(|(field, _)| !kept.contains(&field.as_str()));
    others.max_by_key(|(_, value)| of_value(value)).map(|(field, _)| field.clone())
}

/// Takes `field` out of `fields` into a file that has it whole, a list a row a
/// line, a text as it is. `leftOut` says how much that is and names the file.
fn take_out(reader: Reader, name: &str, fields: &mut Map<String, Value>, field: &str) -> Value {
    let value = fields.remove(field).unwrap_or_default();
    let whole = match &value {
        Value::String(text) => text.clone(),
        Value::Array(rows) => {
            // What the list is said to be, for who opens the file alone.
            let head = fields.get("source").map(|source| json!({ "source": source }).to_string());
            head.into_iter().chain(rows.iter().map(Value::to_string)).collect::<Vec<_>>().join("\n")
        }
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    let mut said = match &value {
        Value::Array(rows) => json!({ "rows": rows.len() }),
        _ => json!({ "bytes": whole.len() }),
    };
    match kept(reader, name, &whole) {
        Some(path) => said["file"] = path.into(),
        None if field == "ask" => said["why"] = format!("{NO_FILE}: luna_session_get has it").into(),
        None => said["why"] = NO_FILE.into(),
    }
    // An answer to it names it, whatever becomes of the words.
    if field == "ask" && !value["id"].is_null() {
        fields.insert("askId".into(), value["id"].clone());
    }
    if let Some(left) = fields.entry("leftOut").or_insert_with(|| json!({})).as_object_mut() {
        left.insert(field.into(), said);
    }
    value
}

/// Lists that are read from their start: what comes after a row with no room
/// goes with it, as a gap in a conversation, or in what came last, would not
/// show. Of any other list each row that fits is given.
const IN_ORDER: [&str; 3] = ["messages", "runs", "sessions"];

/// Then field by field, the longest first, until the answer fits. A list keeps
/// rows there is room for; anything else goes out whole, as a text that ends
/// early could be taken for all of it and written back (`take_out`).
fn fields(reader: Reader, name: &str, answer: &mut Value) {
    let mut held: Vec<String> = Vec::new();
    while of_answer(answer) > ANSWER {
        let Some(fields) = answer.as_object_mut() else { return };
        let Some(field) = longest(fields) else { return };
        // Held once already, and there is still no room: none of it, then. Its
        // file has it all.
        if held.contains(&field) {
            let rows = fields.remove(&field).and_then(|rows| rows.as_array().map(Vec::len)).unwrap_or(0);
            let said = &mut answer["leftOut"][&field]["rows"];
            *said = (said.as_u64().unwrap_or(0) + rows as u64).into();
            continue;
        }
        let Value::Array(rows) = take_out(reader, name, fields, &field) else { continue };
        answer[&field] = json!([]);
        let mut room = ANSWER.saturating_sub(of_answer(answer)).max(ANSWER / 4);
        let all = rows.len();
        let fits = |row: &Value| {
            let after = room.checked_sub(of_value(row));
            room = after.unwrap_or(room);
            after.is_some()
        };
        let rows: Vec<Value> = match IN_ORDER.contains(&field.as_str()) {
            true => rows.into_iter().take_while(fits).collect(),
            false => rows.into_iter().filter(fits).collect(),
        };
        answer["leftOut"][&field]["rows"] = (all - rows.len()).into();
        answer[&field] = rows.into();
        held.push(field);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind of text that is longer in an answer than it reads.
    const HARD: &str = "say \"C:\\dir\\\u{e9}t\u{e9}\" \u{6f22}\u{1f600}\u{1}\n";

    /// The blocks as a CLI gets them: their JSON, and the size of them all.
    fn told(blocks: &[Value]) -> (Value, usize) {
        let texts: Vec<&str> = blocks.iter().map(|block| block["text"].as_str().unwrap()).collect();
        (serde_json::from_str(texts[0]).unwrap(), texts.iter().map(|text| text.len()).sum())
    }

    fn held(answer: Value) -> Value {
        let (told, size) = told(&answered(Reader("size-reader"), "size-test", answer));
        assert!(size <= ANSWER, "{size}");
        told
    }

    /// What is in the file at `path`, which is its reader's own.
    fn file(path: &Value) -> String {
        let path = std::path::Path::new(path.as_str().unwrap());
        assert_eq!(path.parent(), Some(crate::agents::notes_of("size-reader").as_path()));
        std::fs::read_to_string(path).unwrap()
    }

    /// What a cut text says it left out, and the file it names.
    fn cut_of(text: &str) -> (&str, usize, String) {
        let (kept, mark) = text.rsplit_once("\n\n[cut: ").unwrap();
        let (more, path) = mark.split_once(" more characters; whole: ").unwrap();
        (kept, more.parse().unwrap(), file(&path.trim_end_matches(']').into()))
    }

    #[test]
    fn a_text_is_counted_as_an_answer_has_it() {
        let all: String = (0..0x3000).filter_map(char::from_u32).collect::<String>() + HARD;
        assert_eq!(of_text(&all) + 2, serde_json::to_string(&all).unwrap().len());
        assert_eq!(of_answer(&json!({ "text": all })), json!({ "text": all }).to_string().len());
    }

    #[test]
    fn an_answer_at_the_limit_is_left_alone_and_one_over_it_is_not() {
        for field in ["text", "reply"] {
            let empty = json!({ (field): "", "n": 1 }).to_string().len();
            let text = "\u{e9}".repeat((ANSWER - empty) / 2);
            let fits = json!({ (field): text, "n": 1 });
            assert_eq!(of_answer(&fits), ANSWER - (ANSWER - empty) % 2);
            assert_eq!(held(fits.clone()), fits, "{field}");
            let over = json!({ (field): format!("{text}\""), "n": 1 });
            assert_ne!(held(over.clone()), over, "{field}");
        }
    }

    #[test]
    fn a_long_reply_is_cut_at_a_line_and_names_a_file_with_all_of_it() {
        let reply = HARD.repeat(3000);
        let told = held(json!({ "outcome": "turn_done", "reply": reply, "rest": 2 }));
        let (kept, more, whole) = cut_of(told["reply"].as_str().unwrap());
        assert_eq!(whole, reply);
        assert!(reply.starts_with(kept) && kept.ends_with('\n') && kept.len() > ANSWER / 2, "{}", kept.len());
        assert_eq!(kept.chars().count() + more, reply.chars().count(), "all of it is accounted for");
        assert_eq!((&told["outcome"], &told["rest"], told.get("leftOut")), (&json!("turn_done"), &json!(2), None));
        // One long line: at a character, then.
        let told = held(json!({ "reply": "\u{6f22}".repeat(ANSWER) }));
        assert!(cut_of(told["reply"].as_str().unwrap()).0.len() > ANSWER - 300);
    }

    #[test]
    fn several_replies_share_an_answer_and_a_short_one_stays_whole() {
        let long = |c: &str| format!("{c}{HARD}").repeat(1500);
        let one = |id: &str, reply: Value| json!({ "id": id, "reply": reply });
        let results = [one("a", "Short.".into()), one("b", Value::Null), one("c", long("c").into()), one("d", long("d").into())];
        let told = held(json!({ "outcome": "turn_done", "results": results }));
        assert_eq!((&told["results"][0]["reply"], &told["results"][1]["reply"]), (&json!("Short."), &Value::Null));
        for (at, c) in [(2, "c"), (3, "d")] {
            let (kept, _, whole) = cut_of(told["results"][at]["reply"].as_str().unwrap());
            assert!(whole == long(c) && kept.len() > ANSWER / 4, "{}", kept.len());
        }
    }

    /// The most sessions a wait takes, their asks as long as Luna keeps one:
    /// what is long goes out of a row, never the row.
    #[test]
    fn every_session_of_a_wait_is_in_its_answer() {
        let detail = |n: usize| format!("{n} {HARD}").repeat(8 * 1024 / HARD.len());
        let row = |n: usize| match n {
            0..10 => json!({ "id": format!("s-{n}"), "outcome": "waiting", "state": "waiting", "turnsEnded": n, "reply": null,
                "screen": detail(n), "ask": { "id": format!("q-{n}"), "kind": "permission", "tool": "Bash", "detail": detail(n) } }),
            10 => json!({ "id": "s-10", "outcome": "turn_done", "state": "idle", "turnsEnded": n, "reply": detail(n).repeat(9) }),
            _ => json!({ "id": format!("s-{n}"), "outcome": "turn_done", "state": "idle", "turnsEnded": n, "reply": "Done." }),
        };
        let results: Vec<Value> = (0..16).map(row).collect();
        for screens in [false, true] {
            let mut results = results.clone();
            if !screens {
                results.iter_mut().for_each(|row| drop(row.as_object_mut().unwrap().remove("screen")));
            }
            let told = held(json!({ "outcome": "finished", "finished": ["s-10"], "results": results }));
            let rows = told["results"].as_array().unwrap();
            assert_eq!((rows.len(), told.get("leftOut")), (16, None));
            for (n, (row, was)) in rows.iter().zip(&results).enumerate() {
                for field in ["id", "outcome", "state", "turnsEnded"] {
                    assert_eq!(row[field], was[field], "{n}");
                }
                match n {
                    // One that fits is as it was; of the others the id is here, and the rest a file away.
                    0..10 if row.get("ask").is_some() => assert_eq!(row["ask"], was["ask"]),
                    0..10 => {
                        assert_eq!(row["askId"], was["ask"]["id"]);
                        assert_eq!(serde_json::from_str::<Value>(&file(&row["leftOut"]["ask"]["file"])).unwrap(), was["ask"]);
                    }
                    10 => assert_eq!(cut_of(row["reply"].as_str().unwrap()).2, was["reply"].as_str().unwrap()),
                    _ => assert_eq!(row, was),
                }
            }
            assert!(rows[..10].iter().any(|row| row.get("ask").is_none()), "there was no room for all");
        }
    }

    /// With no file to name, an answer says where else the words are.
    #[test]
    fn where_no_file_can_be_written_the_mark_says_where_the_words_are() {
        let told = crate::agents::with_no_notes(|| {
            let several = held(json!({ "results": [{ "id": "s-1", "reply": HARD.repeat(3000) }, { "id": "s-2", "reply": "Done." }] }));
            let one = held(json!({ "reply": HARD.repeat(3000) }));
            let ask = held(json!({ "ask": { "id": "q-1", "detail": HARD.repeat(3000) } }));
            let text = held(json!({ "text": HARD.repeat(3000) }));
            [
                several["results"][0]["reply"].clone(),
                one["reply"].clone(),
                ask["leftOut"]["ask"]["why"].clone(),
                text["leftOut"]["text"]["why"].clone(),
                error(Reader("size-reader"), HARD.repeat(3000)).into(),
            ]
        });
        let ends = |at: usize, with: &str| assert!(told[at].as_str().unwrap().ends_with(with), "{}", told[at]);
        ends(0, "read luna_message_list with id s-1]");
        ends(1, "read luna_message_list with id size-test]");
        ends(2, "luna_session_get has it");
        ends(3, NO_FILE);
        ends(4, "no file could be written for them]");
    }

    #[test]
    fn a_long_terminal_keeps_its_last_lines() {
        let screen = (0..4000).map(|n| format!("{n} {HARD}")).collect::<String>();
        let blocks = answered(Reader("size-reader"), "size-test", json!({ "reply": HARD.repeat(3000), "screen": screen }));
        let (told, size) = told(&blocks);
        assert!(size <= ANSWER, "{size}");
        assert!(cut_of(told["reply"].as_str().unwrap()).0.len() > ANSWER / 3);
        let shown = blocks[1]["text"].as_str().unwrap();
        let (mark, lines) = shown.split_once("]\n").unwrap();
        assert!(screen.ends_with(lines) && lines.len() > ANSWER / 5, "{}", lines.len());
        assert_eq!(std::fs::read_to_string(mark.split_once("; whole: ").unwrap().1).unwrap(), screen);
    }

    #[test]
    fn a_list_keeps_the_rows_that_fit_and_its_file_has_them_all() {
        let rows: Vec<Value> = (0..900).map(|n| json!({ "id": n, "note": HARD.repeat(n % 7) })).collect();
        let told = held(json!({ "source": "Untrusted edits", "edits": rows, "n": 900 }));
        let kept = told["edits"].as_array().unwrap();
        let mut from = rows.iter();
        assert!(kept.len() > 100 && kept.iter().all(|row| from.any(|of| of == row)), "whole, and in their order: {}", kept.len());
        assert_eq!(told["leftOut"]["edits"]["rows"], 900 - kept.len());
        let all = file(&told["leftOut"]["edits"]["file"]);
        let mut lines = all.lines();
        assert_eq!(lines.next(), Some(r#"{"source":"Untrusted edits"}"#), "what they are, for who reads the file alone");
        assert_eq!(lines.map(|line| serde_json::from_str(line).unwrap()).collect::<Vec<Value>>(), rows);
        // A row there is no room for takes only itself out, unless the list is
        // read from its start.
        let rows = json!([HARD.repeat(3000), 1]);
        let told = held(json!({ "items": rows }));
        assert_eq!((&told["items"], &told["leftOut"]["items"]["rows"]), (&json!([1]), &json!(1)));
        let told = held(json!({ "runs": rows }));
        assert_eq!((&told["runs"], &told["leftOut"]["runs"]["rows"]), (&json!([]), &json!(2)));
    }

    #[test]
    fn a_text_that_could_be_written_back_goes_out_whole_or_not_at_all() {
        let (text, luna) = (HARD.repeat(3000), HARD.repeat(300));
        let told = held(json!({ "key": "system/x", "version": "v", "text": text, "luna": luna }));
        assert_eq!((told.get("text"), &told["luna"], &told["version"]), (None, &json!(luna), &json!("v")));
        assert_eq!(told["leftOut"]["text"]["bytes"], text.len());
        assert_eq!(file(&told["leftOut"]["text"]["file"]), text);
        let told = held(json!({ "text": text, "luna": text.to_uppercase() }));
        assert_eq!(file(&told["leftOut"]["luna"]["file"]), text.to_uppercase());
        assert_eq!(file(&told["leftOut"]["text"]["file"]), text);
    }

    #[test]
    fn a_long_ask_is_in_a_file_and_can_still_be_answered() {
        let ask = json!({ "id": "q-1", "detail": HARD.repeat(3000) });
        let told = held(json!({ "state": "waiting", "ask": ask }));
        assert_eq!((&told["askId"], &told["state"]), (&json!("q-1"), &json!("waiting")));
        assert_eq!(serde_json::from_str::<Value>(&file(&told["leftOut"]["ask"]["file"])).unwrap(), ask);
    }

    #[test]
    fn a_long_error_is_shorter_than_an_answer_and_names_its_file() {
        assert_eq!(error(Reader("size-reader"), "No.".into()), "No.");
        let text = HARD.repeat(3000);
        let cut = error(Reader("size-reader"), text.clone());
        assert!(of_text(&cut) <= ERROR, "{}", of_text(&cut));
        assert_eq!(cut_of(&cut).2, text);
    }
}
