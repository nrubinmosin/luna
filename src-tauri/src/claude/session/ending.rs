//! What the end of a transcript says of the session: the context and model of
//! the last answer, the words it ended on, the API error a turn ended on, the
//! tool call it stands on, and when what it waits on is due.

use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ContextRead {
    pub(crate) tokens: f64,
    pub(crate) window: f64,
    pub(crate) model: Option<String>,
    pub(crate) fresh_tokens: Option<f64>,
}

// Free context reading: the last assistant message in the session transcript
// carries cumulative input-side token usage. Returns raw tokens; the fraction
// is derived from it.
fn context_in(text: &str) -> Option<ContextRead> {
    scan_usage(text).map(|(tokens, model, compaction_tokens)| ContextRead {
        tokens,
        window: crate::claude::context::context_window(&model),
        model: (!model.is_empty() && !model.starts_with('<')).then_some(model),
        fresh_tokens: compaction_tokens,
    })
}

/// See `context_in`: the tokens, and the model whose window they fill.
pub(super) fn usage_in(text: &str) -> Option<(f64, String)> {
    scan_usage(text).map(|(tokens, model, _)| (tokens, model))
}

fn scan_usage(text: &str) -> Option<(f64, String, Option<f64>)> {
    let mut boundary = None;
    for line in text.lines().rev() {
        let has_usage = line.contains("\"usage\"");
        if !has_usage && !line.contains("\"compact_boundary\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        // Subagent turns are interleaved into the same transcript but run in
        // their own context window — their usage says nothing about this chat.
        if v["isSidechain"].as_bool().unwrap_or(false) {
            continue;
        }
        if boundary.is_none() && v["type"] == "system" && v["subtype"] == "compact_boundary" {
            // After compaction the boundary can give the new count before
            // the next answer has reported usage.
            boundary = Some(v["compactMetadata"]["postTokens"].as_f64().filter(|n| *n >= 0.0));
        }
        if !has_usage {
            continue;
        }
        let u = &v["message"]["usage"];
        if u.is_object() {
            // Input side only: output tokens of a turn become input of the
            // next one, so counting them here would double-count.
            let total = u["input_tokens"].as_f64().unwrap_or(0.0)
                + u["cache_read_input_tokens"].as_f64().unwrap_or(0.0)
                + u["cache_creation_input_tokens"].as_f64().unwrap_or(0.0);
            if total > 0.0 {
                return Some((total, v["message"]["model"].as_str().unwrap_or("").to_string(), boundary.unwrap_or(Some(total))));
            }
        }
    }
    None
}

/// The model of the last answer in a transcript: the id the CLI really used,
/// whatever alias it was started on. Read with the rest of its `Ending`: the
/// first turn's `prompt_snapshot` after it fills any short tail.
pub fn last_model(path: &Path) -> Option<String> {
    ending(path).model
}

/// The last answer's context (tokens and window) with the model and any newer count from a compaction boundary.
pub(crate) fn last_context(path: &Path) -> Option<ContextRead> {
    ending(path).context
}

/// See `last_model`: the CLI's own stand-in for a message no model wrote
/// reads `<synthetic>`.
pub(super) fn model_in(text: &str) -> Option<String> {
    text.lines().rev().find_map(model_line)
}

fn model_line(line: &str) -> Option<String> {
    if !line.contains("\"model\"") {
        return None;
    }
    let v = serde_json::from_str::<serde_json::Value>(line).ok()?;
    if v["isSidechain"].as_bool().unwrap_or(false) {
        return None;
    }
    v["message"]["model"].as_str().filter(|m| !m.starts_with('<')).map(str::to_owned)
}

/// What the end of a transcript says of the session: the context its last
/// answer used and the model that wrote it, and the API error the last turn
/// ended on, if it did.
#[derive(Clone, Default)]
pub(super) struct Ending {
    pub(super) context: Option<ContextRead>,
    pub(super) model: Option<String>,
    pub(super) api_error: Option<serde_json::Value>,
}

fn account_health_in(bytes: &[u8]) -> Option<crate::account_blocks::Observation> {
    bytes.rsplit(|&b| b == b'\n').find_map(|line| {
        if !line.windows(b"\"assistant\"".len()).any(|w| w == b"\"assistant\"") {
            return None;
        }
        let v = serde_json::from_slice(line).ok()?;
        crate::account_blocks::claude_observation(&v)
    })
}

/// Health does not need the context, model, or last user turn. Cache the last
/// complete line's offset and evidence, so appending metadata only reads the
/// new bytes. A new or replaced file gets one bounded tail read.
pub(super) fn transcript_account_health(path: &Path) -> Option<crate::account_blocks::Observation> {
    use crate::account_blocks::Observation;
    use crate::stamped::Stamp;
    use std::io::{Read, Seek, SeekFrom};
    const MAX: u64 = 8 * 1024 * 1024;
    #[derive(Clone, Copy)]
    struct ReadHealth {
        stamp: Stamp,
        complete: u64,
        committed: Option<Observation>,
        latest: Option<Observation>,
    }
    static SEEN: std::sync::LazyLock<Mutex<HashMap<PathBuf, ReadHealth>>> = std::sync::LazyLock::new(Default::default);
    let mut file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let stamp = Stamp::of(&meta);
    let floor = meta.len().saturating_sub(MAX);
    let old = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(path).copied();
    if let Some(old) = old.filter(|old| old.stamp == stamp) {
        return old.latest;
    }
    let append = old.filter(|old| stamp.grew_from(old.stamp) && old.complete >= floor);
    let start = append.map_or(floor, |old| old.complete);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(meta.len() - start).read_to_end(&mut bytes).ok()?;
    let skip = if append.is_none() && start != 0 { bytes.iter().position(|&b| b == b'\n').map_or(bytes.len(), |n| n + 1) } else { 0 };
    let body = &bytes[skip..];
    let complete = body.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1);
    let committed = account_health_in(&body[..complete]).or_else(|| append.and_then(|old| old.committed));
    let latest = account_health_in(&body[complete..]).or(committed);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(newer) = seen.get(path).filter(|newer| stamp != newer.stamp && newer.stamp.grew_from(stamp)) {
        return newer.latest;
    }
    if seen.len() >= CACHE_CAP {
        seen.clear();
    }
    seen.insert(path.to_path_buf(), ReadHealth { stamp, complete: start + (skip + complete) as u64, committed, latest });
    latest
}

/// The transcript's `Ending`, read back from the end in growing pieces: after
/// a turn Claude Code writes lines of 100 KB and more — the first turn's whole
/// system prompt (an attachment, `prompt_snapshot`, 150 KB), `api-request-shape`
/// and `-blob` lines — which a short tail is all of. Kept per file length and
/// change time, as it is asked for every few seconds and changes only when the
/// file grows.
pub(super) fn ending(path: &Path) -> Ending {
    type Stamp = (u64, Option<std::time::SystemTime>);
    static SEEN: std::sync::OnceLock<Mutex<HashMap<PathBuf, (Stamp, Ending)>>> = std::sync::OnceLock::new();
    let Ok(meta) = std::fs::metadata(path) else { return Ending::default() };
    let (len, stamp) = (meta.len(), (meta.len(), meta.modified().ok()));
    let seen = SEEN.get_or_init(Default::default);
    if let Some((at, end)) = seen.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
        if *at == stamp {
            return end.clone();
        }
    }
    let mut end = Ending::default();
    let mut error_known = false;
    for max in [128 * 1024, 1024 * 1024, 8 * 1024 * 1024] {
        let Some(text) = crate::pty::tail(path, max) else { break };
        if end.context.is_none() {
            end.context = context_in(&text);
        }
        if end.model.is_none() {
            end.model = model_in(&text);
        }
        if !error_known {
            if let Some(error) = api_error_line(&text) {
                end.api_error = error;
                error_known = true;
            }
        }
        if (end.context.is_some() && end.model.is_some() && error_known) || len <= max {
            break;
        }
    }
    let mut map = seen.lock().unwrap_or_else(|e| e.into_inner());
    if map.len() >= CACHE_CAP {
        map.clear();
    }
    map.insert(path.to_path_buf(), (stamp, end.clone()));
    end
}

/// See `Ending`: Some(what was said, if anything) once the text reaches
/// back to the model's last words or to a prompt, None if it does not.
pub(super) fn last_said_in(text: &str) -> Option<Option<(String, Option<String>)>> {
    for line in text.lines().rev() {
        if !line.contains("\"assistant\"") && !line.contains("\"user\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["isSidechain"].as_bool() == Some(true) || v["isMeta"].as_bool() == Some(true) {
            continue;
        }
        let content = &v["message"]["content"];
        match v["type"].as_str() {
            Some("assistant") => {
                if v["isApiErrorMessage"].as_bool() == Some(true) || v["message"]["model"] == "<synthetic>" {
                    return Some(None);
                }
                let said: Vec<&str> =
                    content.as_array().into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
                if !said.is_empty() {
                    return Some(Some((said.join("\n"), v["timestamp"].as_str().map(str::to_owned))));
                }
            }
            // A tool's result is the turn going on; anything else a prompt,
            // with nothing said since.
            Some("user") if content.as_array().is_some_and(|c| c.iter().any(|b| b["type"] == "tool_result")) => {}
            Some("user") => return Some(None),
            _ => {}
        }
    }
    None
}

/// See `last_api_error`, of a text alone.
#[cfg(test)]
fn api_error_in(text: &str) -> Option<&'static str> {
    api_error_line(text).flatten().map(|v| crate::activity::api_error_kind(v["error"].as_str().unwrap_or("")))
}

/// The last user or assistant line decides: Some(the error line, if it is
/// one), or None when the text does not reach back to either.
pub(super) fn api_error_line(text: &str) -> Option<Option<serde_json::Value>> {
    for line in text.lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        match v["type"].as_str() {
            Some("assistant") if v["isApiErrorMessage"].as_bool() == Some(true) => return Some(Some(v)),
            Some("assistant") | Some("user") => return Some(None),
            _ => {}
        }
    }
    None
}

/// What a caller is told of the API error a transcript's last turn ended on,
/// when it did: the CLI's kind of error and the words it shows for it.
pub fn api_error_of(path: &Path) -> Option<String> {
    Some(api_error_text(&ending(path).api_error?))
}

/// See `api_error_of`, of the error line.
pub(super) fn api_error_text(v: &serde_json::Value) -> String {
    let kind = crate::activity::api_error_kind(v["error"].as_str().unwrap_or(""));
    match content_text(&v["message"]["content"]).filter(|t| !t.trim().is_empty()) {
        Some(said) => format!("{kind}: {said}"),
        None => kind.to_string(),
    }
}

/// The tool call the conversation stands on:the last one the model made that
/// no result has come back for, as (name, input). `AskUserQuestion` waits on
/// a person by its nature; any other tool waits on one only while a
/// permission prompt is up — otherwise it is simply running.
pub fn pending_tool(path: &Path) -> Option<(String, serde_json::Value)> {
    pending_tool_in(&crate::pty::tail(path, 256 * 1024)?)
}

pub(super) fn pending_tool_in(text: &str) -> Option<(String, serde_json::Value)> {
    let mut open: Vec<(String, String, serde_json::Value)> = Vec::new();
    for line in text.lines() {
        if !line.contains("\"assistant\"") && !line.contains("\"user\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["isSidechain"].as_bool() == Some(true) || v["isMeta"].as_bool() == Some(true) {
            continue;
        }
        let content = &v["message"]["content"];
        match v["type"].as_str() {
            Some("assistant") => {
                for b in content.as_array().into_iter().flatten().filter(|b| b["type"] == "tool_use") {
                    let id = b["id"].as_str().unwrap_or("").to_string();
                    open.push((id, b["name"].as_str().unwrap_or("").to_string(), b["input"].clone()));
                }
            }
            Some("user") => {
                let results: Vec<&str> = content
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "tool_result")
                    .filter_map(|b| b["tool_use_id"].as_str())
                    .collect();
                if results.is_empty() {
                    // A new prompt: whatever was left open went with the turn.
                    open.clear();
                } else {
                    open.retain(|(id, _, _)| !results.contains(&id.as_str()));
                }
            }
            _ => {}
        }
    }
    open.pop().map(|(_, name, input)| (name, input))
}

/// When the commands the conversation waits on are due, the latest of them, in
/// ms since the epoch: a `Bash` or `PowerShell` call by its `timeout` (2 min
/// without one), a `Monitor` by its `timeout_ms` (5 min) or the one its result
/// says it got, from the line that made it. One in the foreground is waited on
/// until its result. One with `run_in_background`, and a `Monitor`, come back at
/// once and run on until a task notification with a status names them (a
/// Monitor's events have none). `claude -p`, its stdin closed, holds on for
/// them, as for background subagents, only up to
/// `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` (10 min by default, 2.1.319+) and
/// then stops them; a helper's turn sets it to 3 hours (background/command.rs).
/// A background job with no `timeout` of its own runs as long as the CLI's
/// flags say, which is no deadline to read.
pub fn due_ms(path: &Path) -> Option<u64> {
    due_in(&crate::pty::tail(path, DUE_TAIL)?)
}

/// How far back the calls a quiet turn waits on are looked for: far enough to
/// reach past the large tool results that may have come after a long job's
/// start, and cheap, as it is read only once a turn has gone quiet.
pub(crate) const DUE_TAIL: u64 = 4 * 1024 * 1024;

pub(super) fn due_in(text: &str) -> Option<u64> {
    open_calls(text).iter().filter_map(|c| c.due).max()
}

/// What the conversation left running in the background and has not heard the
/// end of, as the model asked for it: a shell's command line, a Monitor's
/// description (else its command), a subagent's description. What a turn that
/// has answered still waits on.
pub fn background_calls(path: &Path) -> Vec<String> {
    crate::pty::tail(path, DUE_TAIL).map(|t| background_calls_in(&t)).unwrap_or_default()
}

pub(super) fn background_calls_in(text: &str) -> Vec<String> {
    open_calls(text).into_iter().filter(|c| c.background).map(|c| c.what).collect()
}

/// A call the conversation has not heard the end of (`open_calls`).
struct Call {
    id: String,
    background: bool,
    /// The job a background call started, as its notifications name it.
    task: Option<String>,
    at: u64,
    /// None: it has no deadline of its own (a background shell without a
    /// `timeout`, a persistent Monitor, a subagent).
    due: Option<u64>,
    /// What it runs, as `background_calls` names it.
    what: String,
}

/// The calls of `text` that are still open: in the foreground until their
/// result, in the background until a task notification with a status names them.
fn open_calls(text: &str) -> Vec<Call> {
    // A timeout past any clock (`as` saturates) is a deadline never reached,
    // so the sums with it saturate too rather than wrap round to one long past.
    let ms = |v: &serde_json::Value| v.as_f64().filter(|t| *t > 0.0).map(|t| t as u64);
    let short = |s: &str| {
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if s.chars().count() > 160 {
            format!("{}…", s.chars().take(160).collect::<String>())
        } else {
            s
        }
    };
    let mut open: Vec<Call> = Vec::new();
    for line in text.lines() {
        if !line.contains("\"assistant\"") && !line.contains("\"user\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["isSidechain"].as_bool() == Some(true) || v["isMeta"].as_bool() == Some(true) {
            continue;
        }
        let content = &v["message"]["content"];
        match v["type"].as_str() {
            Some("assistant") => {
                let Some(at) = v["timestamp"].as_str().and_then(|t| t.parse::<jiff::Timestamp>().ok()) else { continue };
                let at = at.as_millisecond().max(0) as u64;
                for b in content.as_array().into_iter().flatten().filter(|b| b["type"] == "tool_use") {
                    let input = &b["input"];
                    let name = b["name"].as_str().unwrap_or("");
                    let text = |key: &str| input[key].as_str().map(short).unwrap_or_default();
                    let (background, timeout, what) = match name {
                        "Bash" | "PowerShell" if input["run_in_background"] == true => {
                            (true, ms(&input["timeout"]), format!("{name} `{}`", text("command")))
                        }
                        "Bash" | "PowerShell" => (false, Some(ms(&input["timeout"]).unwrap_or(120_000)), String::new()),
                        "Monitor" => {
                            let said = input["description"].as_str().map(short).unwrap_or_else(|| text("command"));
                            let timeout = (input["persistent"] != true).then(|| ms(&input["timeout_ms"]).unwrap_or(300_000));
                            (true, timeout, format!("Monitor \"{said}\""))
                        }
                        "Agent" | "Task" if input["run_in_background"] == true => {
                            (true, None, format!("subagent \"{}\"", text("description")))
                        }
                        _ => continue,
                    };
                    let id = b["id"].as_str().unwrap_or("").to_string();
                    open.push(Call { id, background, task: None, at, due: timeout.map(|t| at.saturating_add(t)), what });
                }
            }
            Some("user") => {
                let results: Vec<&str> = content
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "tool_result")
                    .filter_map(|b| b["tool_use_id"].as_str())
                    .collect();
                if !results.is_empty() {
                    // A background call whose result names no job started none. A
                    // Monitor's says the timeout it got, which a session may cap.
                    let made = &v["toolUseResult"];
                    // A subagent sent to the background is named by its `agentId`.
                    let task = made["backgroundTaskId"].as_str().or(made["taskId"].as_str()).or(made["agentId"].as_str());
                    open.retain_mut(|c| {
                        if !results.contains(&c.id.as_str()) {
                            return true;
                        }
                        // A foreground call moved to the background, by hand or
                        // on its timeout, names its job too, and runs on as one.
                        c.task = task.map(str::to_owned);
                        if c.task.is_some() && !c.background {
                            c.background = true;
                            c.what = format!("a command moved to the background (tool call {})", c.id);
                        }
                        if let Some(timeout) = ms(&made["timeoutMs"]).filter(|_| c.due.is_some()) {
                            c.due = Some(c.at.saturating_add(timeout));
                        }
                        c.task.is_some()
                    });
                    continue;
                }
                let said = content_text(content).unwrap_or_default();
                if said.contains("<task-notification>") {
                    if said.contains("<status>") {
                        let named = |c: &Call| {
                            said.contains(&format!("<tool-use-id>{}</tool-use-id>", c.id))
                                || c.task.as_ref().is_some_and(|t| said.contains(&format!("<task-id>{t}</task-id>")))
                        };
                        open.retain(|c| !named(c));
                    }
                } else {
                    // A new prompt: what ran in the foreground went with the turn.
                    open.retain(|c| c.background);
                }
            }
            _ => {}
        }
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compact_boundary_keeps_the_model_and_updates_usage_when_it_has_a_count() {
        let answer = r#"{"type":"assistant","message":{"model":"claude-sonnet-5-5","usage":{"input_tokens":960000}}}"#;
        let bare = r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":960000}}"#;
        let compact = r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":960000,"postTokens":18000}}"#;
        let next = r#"{"type":"assistant","message":{"model":"claude-opus-5-5","usage":{"input_tokens":20000}}}"#;
        for (boundary, tokens) in [(bare, None), (compact, Some(18_000.0))] {
            let text = format!("{answer}\n{boundary}\n");
            assert_eq!(usage_in(&text), Some((960_000.0, "claude-sonnet-5-5".into())));
            let context = context_in(&text).unwrap();
            assert_eq!(context.tokens, 960_000.0);
            assert_eq!(context.model.as_deref(), Some("claude-sonnet-5-5"));
            assert_eq!(context.fresh_tokens, tokens);
        }
        let context = context_in(&format!("{answer}\n{compact}\n{next}\n")).unwrap();
        assert_eq!(context.tokens, 20_000.0);
        assert_eq!(context.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(context.fresh_tokens, Some(20_000.0));
    }

    /// Claude Code 2.1.332 compacts a chat left idle for most of its prompt
    /// cache's hour, below the threshold, and may compact at the threshold
    /// with a summary written ahead (`precomputed`); both boundaries carry
    /// `postTokens`, and no answer with usage comes until the next prompt.
    /// The line shapes are those of 2.1.332's transcripts, the content made up.
    #[test]
    fn an_idle_or_precomputed_compaction_gives_the_count_after_it() {
        let answer = r#"{"parentUuid":"a1","isSidechain":false,"message":{"model":"claude-opus-5-5","id":"msg_1","type":"message","role":"assistant","content":[{"type":"text","text":"Done."}],"stop_reason":"end_turn","usage":{"input_tokens":2,"cache_creation_input_tokens":469,"cache_read_input_tokens":316805,"output_tokens":189,"cache_creation":{"ephemeral_1h_input_tokens":469,"ephemeral_5m_input_tokens":0}}},"requestedModel":"claude-opus-5-5","promptCacheRequested":"1h","type":"assistant","uuid":"a2","timestamp":"2026-11-30T00:26:33.505Z","version":"2.1.332"}"#;
        let quiet = [
            r#"{"parentUuid":"a2","isSidechain":false,"type":"system","subtype":"turn_duration","durationMs":9000,"messageCount":4,"isMeta":true,"timestamp":"2026-11-30T00:26:33.584Z","uuid":"a3","version":"2.1.332"}"#,
            r#"{"parentUuid":"a3","isSidechain":false,"type":"system","subtype":"away_summary","content":"The goal is a fix; it is done.","isMeta":true,"timestamp":"2026-11-30T00:29:37.531Z","uuid":"a4","version":"2.1.332"}"#,
        ];
        let boundary = |metadata: &str| {
            format!(
                r#"{{"parentUuid":null,"logicalParentUuid":"a4","isSidechain":false,"type":"system","subtype":"compact_boundary","content":"Conversation compacted","isMeta":false,"timestamp":"2026-11-30T01:21:51.513Z","uuid":"b1","level":"info","compactMetadata":{metadata},"version":"2.1.332"}}"#
            )
        };
        let idle = boundary(
            r#"{"trigger":"auto","preTokens":317465,"preCompactOrganizations":["o1"],"preCompactOrganizationsCoverStart":true,"durationMs":82565,"preCompactArtifactReadVersions":[],"preservedSegment":{"headUuid":"a2","anchorUuid":"b2","tailUuid":"a4"},"preservedMessages":{"anchorUuid":"b2","uuids":["a2","a4"],"allUuids":["a2","a3","a4"]},"postTokens":19852,"cumulativeDroppedTokens":475331}"#,
        );
        let precomputed = boundary(
            r#"{"trigger":"auto","preTokens":374490,"preCompactOrganizations":["o1"],"preCompactOrganizationsCoverStart":true,"durationMs":21,"precomputed":true,"preservedSegment":{"headUuid":"a2","anchorUuid":"b2","tailUuid":"a4"},"preservedMessages":{"anchorUuid":"b2","uuids":["a2"],"allUuids":["a2","a4"]},"postTokens":30204,"cumulativeDroppedTokens":344286}"#,
        );
        let after = [
            r#"{"parentUuid":"b1","isSidechain":false,"type":"user","message":{"role":"user","content":"This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier part."},"isVisibleInTranscriptOnly":true,"isCompactSummary":true,"uuid":"b2","timestamp":"2026-11-30T01:21:51.500Z","version":"2.1.332"}"#,
            r#"{"parentUuid":"b2","isSidechain":false,"attachment":{"type":"file","filename":"notes.md","displayPath":"notes.md","content":{"type":"text","file":{"content":"A note."}}},"type":"attachment","rendered":[{"type":"text","text":"A note."}],"renderedRole":"user","uuid":"b3","timestamp":"2026-11-30T01:21:51.961Z","version":"2.1.332"}"#,
            r#"{"parentUuid":"b3","isSidechain":false,"type":"system","subtype":"informational","content":"Compacted while idle, before the prompt cache expired · turn off with \"idleCompaction\": false in settings.json","isMeta":false,"timestamp":"2026-11-30T01:22:21.694Z","uuid":"b4","level":"notice","version":"2.1.332"}"#,
        ];
        let next = r#"{"parentUuid":"b5","isSidechain":false,"message":{"model":"claude-opus-5-5","role":"assistant","content":[{"type":"text","text":"On it."}],"usage":{"input_tokens":6,"cache_creation_input_tokens":60000,"cache_read_input_tokens":19674,"output_tokens":40}},"type":"assistant","uuid":"b6","timestamp":"2026-11-30T03:35:59.332Z","version":"2.1.332"}"#;
        for (boundary, post) in [(&idle, 19_852.0), (&precomputed, 30_204.0)] {
            let text = [&[answer][..], &quiet[..], &[boundary.as_str()][..], &after[..]].concat().join("\n") + "\n";
            let context = context_in(&text).unwrap();
            assert_eq!((context.tokens, context.fresh_tokens), (317_276.0, Some(post)));
            assert_eq!(context.model.as_deref(), Some("claude-opus-5-5"));
            // What the gauge shows: the count after compaction, not the last answer's.
            let gauge = crate::background::Context::measure("idle", None, context.tokens, context.window, None, context.fresh_tokens);
            assert_eq!(gauge.unwrap().0.tokens, post as u64);
            let context = context_in(&format!("{text}{next}\n")).unwrap();
            assert_eq!((context.tokens, context.fresh_tokens), (79_680.0, Some(79_680.0)));
        }
    }

    #[test]
    fn the_model_is_the_main_loop_s_last() {
        let path = std::env::temp_dir().join(format!("luna-last-model-{}.jsonl", std::process::id()));
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"assistant","message":{"model":"claude-opus-5-5","content":[]}}"#,
                "\n",
                r#"{"type":"assistant","message":{"model":"claude-haiku-5-5","content":[]}}"#,
                "\n",
                r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-sonnet-5-5","content":[]}}"#,
                "\n",
                r#"{"type":"assistant","message":{"model":"<synthetic>","content":[]}}"#,
                "\n",
                r#"{"type":"user","message":{"content":"the word \"model\" in passing"}}"#,
                "\n",
            ),
        )
        .unwrap();
        assert_eq!(last_model(&path).as_deref(), Some("claude-haiku-5-5"));
        let _ = std::fs::remove_file(&path);
        assert_eq!(last_model(&path), None, "no file");
    }

    #[test]
    fn a_turn_that_ended_on_a_usage_limit() {
        let limited = concat!(
            r#"{"type":"user","message":{"role":"user","content":"go on"}}"#,
            "\n",
            r#"{"type":"assistant","isApiErrorMessage":true,"error":"rate_limit","message":{"content":[{"type":"text","text":"You've hit your session limit"}]}}"#,
            "\n",
            r#"{"type":"system","subtype":"turn_duration"}"#,
            "\n",
        );
        assert_eq!(api_error_in(limited), Some("rate_limit"));
        // A prompt typed after the error is a new turn, not the stall.
        let retried = format!("{limited}{}\n", r#"{"type":"user","message":{"role":"user","content":"continue"}}"#);
        assert_eq!(api_error_in(&retried), None);
        // A sidechain's error is a subagent's, not the session's.
        let side = r#"{"type":"assistant","isSidechain":true,"isApiErrorMessage":true,"error":"rate_limit"}"#;
        assert_eq!(api_error_in(&format!("{}\n{side}\n", r#"{"type":"assistant","message":{}}"#)), None);
    }

    /// As Claude Code 2.1.314 writes a turn the API refused.
    const API_ERROR: &str = r#"{"parentUuid":"p","isSidechain":false,"type":"assistant","uuid":"u","message":{"id":"m","model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"Invalid API key · Fix external API key"}]},"error":"authentication_failed","isApiErrorMessage":true,"apiErrorStatus":401}"#;

    #[test]
    fn an_api_error_is_no_message_and_says_why() {
        let path = std::env::temp_dir().join(format!("luna-claude-api-error-{}.jsonl", std::process::id()));
        let prompt = r#"{"type":"user","message":{"role":"user","content":"go on"}}"#;
        let said = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Starting."}]}}"#;
        std::fs::write(&path, format!("{prompt}\n{said}\n{API_ERROR}\n")).unwrap();
        let (msgs, _) = messages_from(&path, 0, false);
        let texts: Vec<&str> = msgs.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["go on", "Starting."], "what the model said, and not what the CLI put in its place");
        assert_eq!(api_error_of(&path).as_deref(), Some("authentication_failed: Invalid API key · Fix external API key"));
        // A prompt since: that turn is another one.
        std::fs::write(&path, format!("{prompt}\n{API_ERROR}\n{prompt}\n")).unwrap();
        assert_eq!(api_error_of(&path), None);
        // Words of the model's after the error: it went on.
        std::fs::write(&path, format!("{API_ERROR}\n{said}\n")).unwrap();
        assert_eq!(api_error_of(&path), None);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_pending_tool_is_the_last_one_without_a_result() {
        let ask = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"AskUserQuestion","input":{"questions":[{"question":"Which color?","options":[{"label":"Red"},{"label":"Blue"}],"multiSelect":false}]}}]}}"#;
        let ran = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#;
        let ran_done = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"a"}]}}"#;
        let text = [ran, ran_done, ask].join("\n");
        let (name, input) = pending_tool_in(&text).unwrap();
        assert_eq!(name, "AskUserQuestion");
        let a = crate::agents::Ask::from_claude_questions(&input).unwrap();
        assert_eq!((a.questions[0].text.as_str(), a.questions[0].options.len()), ("Which color?", 2));
        let answered = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"Blue"}]}}"#;
        assert_eq!(pending_tool_in(&[text.as_str(), answered].join("\n")), None);
        // A prompt typed after it: the turn it stood in is over.
        let prompt = r#"{"type":"user","message":{"role":"user","content":"never mind"}}"#;
        assert_eq!(pending_tool_in(&[ran, prompt].join("\n")), None);
        assert_eq!(pending_tool_in(ran).map(|(n, _)| n).as_deref(), Some("Bash"));
    }

    /// As Claude Code 2.1.318 writes its commands: a background one's result
    /// names the job (`backgroundTaskId`, a Monitor's `taskId`), and the task
    /// notification of its end has a status, a Monitor's events none.
    #[test]
    fn a_command_is_due_by_its_own_timeout() {
        let at = "2026-11-04T15:10:00.000Z";
        let start = at.parse::<jiff::Timestamp>().unwrap().as_millisecond() as u64;
        let call = |id: &str, name: &str, input: &str| {
            format!(
                r#"{{"type":"assistant","timestamp":"{at}","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{input}}}]}}}}"#
            )
        };
        let result = |id: &str, made: &str| {
            format!(
                r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"…"}}]}},"toolUseResult":{made}}}"#
            )
        };
        let notice = |body: &str| {
            let text = serde_json::to_string(&format!("<task-notification>\n{body}\n</task-notification>")).unwrap();
            format!(r#"{{"type":"user","message":{{"role":"user","content":{text}}},"origin":{{"kind":"task-notification"}}}}"#)
        };
        let due = |lines: &[&str]| due_in(&lines.join("\n")).map(|d| d - start);
        let min = 60_000;

        let lane = call("t1", "Bash", r#"{"command":"./lane.sh","timeout":2400000}"#);
        assert_eq!(due(&[&lane]), Some(40 * min));
        assert_eq!(due(&[&lane, &result("t1", "{}")]), None, "its result ends it");
        assert_eq!(due(&[&call("t1", "PowerShell", r#"{"command":"ls"}"#)]), Some(2 * min), "the CLI's own default");
        let prompt = r#"{"type":"user","message":{"role":"user","content":"never mind"}}"#;
        assert_eq!(due(&[&lane, prompt]), None, "it went with its turn");
        assert_eq!(due(&[&call("t1", "mcp__x__run", r#"{"timeout":9000000}"#)]), None, "not a command of the CLI's");

        let job = call("t2", "Bash", r#"{"command":"./lane.sh","run_in_background":true,"timeout":3000000}"#);
        let started = result("t2", r#"{"stdout":"","backgroundTaskId":"b7"}"#);
        assert_eq!(due(&[&lane, &job, &started]), Some(50 * min), "the latest; a job runs on past its result");
        assert_eq!(due(&[&job, &started, prompt]), Some(50 * min), "and past its turn");
        assert_eq!(due(&[&job, &result("t2", r#"{"stdout":"","stderr":"refused"}"#)]), None, "one refused never ran");
        let ended = notice("<task-id>b7</task-id>\n<tool-use-id>t2</tool-use-id>\n<status>completed</status>");
        assert_eq!(due(&[&job, &started, &ended]), None);
        let open_ended = call("t2", "Bash", r#"{"command":"./lane.sh","run_in_background":true}"#);
        assert_eq!(due(&[&open_ended]), None, "no deadline of its own to read");
        // Moved to the background after it started: its result names a job,
        // which runs on with the deadline it was given.
        let moved = result("t1", r#"{"stdout":"","backgroundTaskId":"b9"}"#);
        assert_eq!(due(&[&lane, &moved, prompt]), Some(40 * min));
        let moved_over = notice("<task-id>b9</task-id>\n<status>completed</status>");
        assert_eq!(due(&[&lane, &moved, &moved_over]), None);

        let watch = call("t3", "Monitor", r#"{"command":"tail -f lane.log","timeout_ms":3600000}"#);
        assert_eq!(due(&[&watch]), Some(60 * min));
        let armed = result("t3", r#"{"taskId":"m4","timeoutMs":1800000,"persistent":false}"#);
        assert_eq!(due(&[&watch, &armed]), Some(30 * min), "as capped");
        let event = notice("<task-id>m4</task-id>\n<summary>Monitor event</summary>\n<event>STEP build exit=0</event>");
        assert_eq!(due(&[&watch, &armed, &event]), Some(30 * min), "an event is no end");
        let over = notice("<task-id>m4</task-id>\n<status>completed</status>");
        assert_eq!(due(&[&watch, &armed, &event, &over]), None);
        assert_eq!(due(&[&call("t3", "Monitor", r#"{"command":"tail -f x","persistent":true}"#)]), None);
    }

    /// What a turn that has answered still waits on, by what the model asked:
    /// a watcher with no deadline of its own counts as much as a gate with one,
    /// a background subagent (2.1.322 `agentId`) until its notification.
    #[test]
    fn a_turn_names_what_it_left_in_the_background() {
        let at = "2026-11-04T15:10:00.000Z";
        let call = |id: &str, name: &str, input: &str| {
            format!(
                r#"{{"type":"assistant","timestamp":"{at}","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{input}}}]}}}}"#
            )
        };
        let result = |id: &str, made: &str| {
            format!(
                r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"…"}}]}},"toolUseResult":{made}}}"#
            )
        };
        let done = |id: &str| {
            let text = serde_json::to_string(&format!(
                "<task-notification>\n<tool-use-id>{id}</tool-use-id>\n<status>completed</status>\n</task-notification>"
            ))
            .unwrap();
            format!(r#"{{"type":"user","message":{{"role":"user","content":{text}}}}}"#)
        };
        let lines = [
            call("t1", "Bash", r#"{"command":"npm run dev","run_in_background":true}"#),
            result("t1", r#"{"backgroundTaskId":"b1"}"#),
            call("t2", "Monitor", r#"{"command":"tail -f app.log | grep ERROR","description":"errors in app.log","persistent":true}"#),
            result("t2", r#"{"taskId":"m1"}"#),
            call("t3", "Agent", r#"{"description":"refactor the parser","prompt":"…","run_in_background":true}"#),
            result("t3", r#"{"isAsync":true,"status":"async_launched","agentId":"a1"}"#),
            call("t4", "Bash", r#"{"command":"cargo test","run_in_background":true}"#),
            result("t4", r#"{"stderr":"refused"}"#),
        ];
        let text = lines.join("\n");
        assert_eq!(
            background_calls_in(&text),
            ["Bash `npm run dev`", "Monitor \"errors in app.log\"", "subagent \"refactor the parser\""],
            "one refused never ran"
        );
        assert_eq!(due_in(&text), None, "none of them has a deadline of its own");
        assert_eq!(background_calls_in(&format!("{text}\n{}", done("t3"))).len(), 2, "the subagent has ended");
    }

    #[test]
    fn a_turn_ends_on_its_last_words() {
        let prompt = r#"{"type":"user","message":{"role":"user","content":"which one?"}}"#;
        let said = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Pick one.\nSTATUS: AWAITING OPERATOR"}]}}"#;
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"mcp__luna__luna_notify","input":{"text":"done"}}]}}"#;
        let result = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#;
        let title = r#"{"type":"ai-title","aiTitle":"x"}"#;
        let said_of = |text: &str| last_said_in(text).map(|said| said.map(|(said, _)| said));
        assert_eq!(said_of(&[prompt, said, tool, result, title].join("\n")), Some(Some("Pick one.\nSTATUS: AWAITING OPERATOR".into())));
        assert_eq!(said_of(&[said, prompt].join("\n")), Some(None), "a new prompt: nothing said to it yet");
        assert_eq!(said_of(&[prompt, said, API_ERROR].join("\n")), Some(None), "the API's words, not the model's");
        assert_eq!(said_of(title), None, "not far enough back to tell");

        // As Claude Code 2.1.3xx ends a turn: its system prompt, written after
        // the last words and the usage they came with, outgrows a short tail.
        let path = std::env::temp_dir().join(format!("luna-claude-last-said-{}.jsonl", std::process::id()));
        let answer = r#"{"type":"assistant","message":{"model":"claude-sonnet-5-5","usage":{"input_tokens":10,"cache_read_input_tokens":20000},"content":[{"type":"text","text":"Pick one.\nSTATUS: AWAITING OPERATOR"}]}}"#;
        let snapshot =
            format!(r#"{{"type":"attachment","attachment":{{"type":"prompt_snapshot","systemPrompt":["{}"]}}}}"#, "x".repeat(300 * 1024));
        std::fs::write(&path, [prompt, answer, &snapshot, title].join("\n") + "\n").unwrap();
        let end = ending(&path);
        assert_eq!(end.context.map(|c| c.tokens), Some(20010.0));
        assert_eq!(last_model(&path).as_deref(), Some("claude-sonnet-5-5"), "the model, past the snapshot too");
        assert!(end.api_error.is_none());
        let _ = std::fs::remove_file(&path);

        // A first turn that ended on an API error has its snapshot after it all the same.
        let path = std::env::temp_dir().join(format!("luna-claude-error-snapshot-{}.jsonl", std::process::id()));
        std::fs::write(&path, [prompt, API_ERROR, &snapshot, title].join("\n") + "\n").unwrap();
        let said = api_error_of(&path).expect("the error, past the snapshot");
        assert!(said.ends_with("Invalid API key · Fix external API key"), "{said}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn trailing_metadata_over_128_kib_hides_neither_a_refusal_nor_a_recovery() {
        use crate::account_blocks::{self, Reason};
        use std::io::Write;
        let account = crate::paths::data_dir().join(format!("transcript-health-test-{}", crate::secret::random_hex(8)));
        std::fs::create_dir(&account).unwrap();
        let path = account.join("sample.jsonl");
        let account_path = account.to_string_lossy();
        let id = crate::accounts::folder_identity(&account_path).unwrap();
        let snapshot =
            format!(r#"{{"type":"attachment","attachment":{{"type":"prompt_snapshot","systemPrompt":["{}"]}}}}"#, "x".repeat(300 * 1024));
        assert!(snapshot.len() > 128 * 1024);
        let refusal = r#"{"type":"assistant","timestamp":"2025-01-01T00:00:00Z","message":{"model":"<synthetic>"},"error":"verification_required","isApiErrorMessage":true}"#;
        let recovery = r#"{"type":"assistant","timestamp":"2025-01-01T00:01:00Z","message":{"model":"claude-sonnet-test"}}"#;
        std::fs::write(&path, format!("{refusal}\n{snapshot}\n")).unwrap();
        let blocked = transcript_account_health(&path).expect("the refusal is before the large snapshot");
        assert_eq!(blocked.blocked, Some(Reason::VerificationRequired));
        account_blocks::observe(&account_path, Some(&id), blocked);
        assert!(account_blocks::check_identity(crate::provider::Provider::Claude, Some(&id)).is_err(), "refusal blocks the account");

        writeln!(std::fs::OpenOptions::new().append(true).open(&path).unwrap(), "{recovery}\n{snapshot}").unwrap();
        let cleared = transcript_account_health(&path).expect("the recovery is before the large snapshot");
        assert_eq!(cleared.blocked, None);
        assert!(cleared.at > blocked.at);
        account_blocks::observe(&account_path, Some(&id), cleared);
        assert!(account_blocks::check_identity(crate::provider::Provider::Claude, Some(&id)).is_ok(), "recovery clears the account");

        crate::settings::update(|s| {
            s.provider_account_health.remove(&id);
        })
        .unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(account).unwrap();
    }

    /// The overflow the codex_rollout fuzz target found, here too: a timeout
    /// past any clock, on the call and on its result, is due never rather
    /// than long before the call.
    #[test]
    fn a_timeout_past_any_clock_is_due_never() {
        let call = r#"{"type":"assistant","timestamp":"2026-11-04T15:10:00.000Z","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"./lane.sh","timeout":1e300}}]}}"#;
        assert_eq!(due_in(call), Some(u64::MAX));
        let job = r#"{"type":"assistant","timestamp":"2026-11-04T15:10:00.000Z","message":{"content":[{"type":"tool_use","id":"t2","name":"Monitor","input":{"command":"tail -f x"}}]}}"#;
        let armed = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"…"}]},"toolUseResult":{"taskId":"m4","timeoutMs":18446744073709551615}}"#;
        assert_eq!(due_in(&[job, armed].join("\n")), Some(u64::MAX));
        assert_eq!(read_transcript([call, job, armed].join("\n").as_bytes()).due_ms, Some(u64::MAX));
    }
}
