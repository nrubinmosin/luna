//! Helpers as the window and the power rules see them: rows, signs, turn states,
//! the read-only view of one's conversation, and handing one over to the person
//! as a chat of their own.

use super::*;

/// A helper as the window lists it under its parent.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub parent: Option<String>,
    pub name: String,
    pub provider: Provider,
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<Ask>,
    /// The account folder's name.
    pub account: String,
    pub model: Option<String>,
    pub effort: String,
    pub started_ms: u64,
    /// While a turn runs, when it started.
    pub turn_started_ms: Option<u64>,
    /// Between turns, what its turns left running ("tail.exe (pid 22104)"):
    /// what its Stop ends then.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_running: Vec<String>,
    /// Being opened as a chat (`background_promote`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub promoting: bool,
    /// When it last did anything (`last_activity_ms`).
    pub last_activity_ms: Option<u64>,
    /// The first line of what it was spawned on (agents/ `task_of`).
    pub task: Option<String>,
    /// The chat at the top of its line, `parent` managing it ("managed by
    /// <parent> · chat <top>"); None with no chat above it.
    pub top: Option<String>,
    /// The person's chats waiting on it now that are not above it ("watched by").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub watched_by: Vec<String>,
}

/// Every helper, for the window.
pub fn background_helpers() -> Vec<Row> {
    type Seen = (String, Spec, u64, Option<u64>, Vec<String>, bool, Option<u64>);
    let ids: Vec<Seen> = lock()
        .entries
        .iter()
        .map(|(id, e)| {
            let left = if e.run.is_none() && e.left_running { e.left.iter().map(Leftover::label).collect() } else { Vec::new() };
            let turn = e.run.as_ref().map(|r| r.started_ms);
            (id.clone(), e.spec.clone(), e.started_ms, turn, left, e.promoting, activity_of(e))
        })
        .collect();
    ids.into_iter()
        .map(|(id, spec, started_ms, turn_started_ms, left_running, promoting, last_activity_ms)| {
            let owner = crate::agents::ownership_of(&id);
            Row {
                parent: crate::agents::parent_of(&id),
                name: crate::agents::chat_name(&id).unwrap_or_default(),
                state: crate::agents::state_of(&id).0,
                ask: ask(&id),
                provider: spec.provider,
                account: std::path::Path::new(&spec.account_path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                model: spec.model,
                effort: spec.effort,
                started_ms,
                turn_started_ms,
                left_running,
                promoting,
                last_activity_ms,
                task: crate::agents::task_of(&id),
                top: owner.top,
                watched_by: owner.watched_by,
                id,
            }
        })
        .collect()
}

/// Reading of the helper's latest process, including its provider startup reports.
pub(crate) struct HelperProperties {
    pub role: &'static str,
    pub model: Option<String>,
    pub effort: String,
    pub observed_model: Option<String>,
    pub rerouted_model: Option<String>,
    pub started_ms: u64,
    pub pid: Option<u32>,
    pub mode: Option<String>,
    pub servers: Option<Vec<luna_window::dto::Server>>,
    pub launch: Option<luna_window::dto::LaunchRecord>,
}

pub(crate) fn helper_properties(id: &str) -> Option<HelperProperties> {
    let registry = lock();
    let e = registry.entries.get(id)?;
    Some(HelperProperties {
        role: if e.spec.tools { "lead" } else { "helper" },
        model: e.spec.model.clone(),
        effort: e.spec.effort.clone(),
        observed_model: e.observed.model.clone(),
        rerouted_model: match &e.observed.rerouted {
            Some(Reroute::Pending(model)) => Some(model.clone()),
            _ => None,
        },
        started_ms: e.started_ms,
        pid: e.run.as_ref().filter(|run| !run.exited).and_then(|run| run.pid),
        mode: e.effective_mode.clone(),
        servers: e.mcp_servers.clone(),
        launch: e.properties.clone(),
    })
}

pub(super) fn server_status(value: &Value) -> Option<luna_window::dto::Server> {
    let name = value["name"].as_str().filter(|name| *name != "luna" && name.len() <= 256)?;
    // Error strings can carry credentials and URLs from server setup.
    let runtime = value["runtimeStatus"].as_str().or_else(|| value["runtime_status"].as_str()).or_else(|| value["status"].as_str());
    let auth = value["authStatus"].as_str().or_else(|| value["auth_status"].as_str());
    let status = match runtime.unwrap_or_default() {
        "connected" | "ready" => "Connected",
        "failed" => "Failed",
        "disabled" => "Disabled",
        "cancelled" => "Canceled", // lang-check: allow
        "notStarted" => "Not started",
        "starting" | "pending" => "Starting",
        "needs-auth" | "needsAuth" | "authenticationRequired" => "Needs sign-in",
        _ if auth == Some("notLoggedIn") => "Needs sign-in",
        _ => "Unavailable — the CLI did not report a recognized connection state",
    };
    let tools_failed = value["toolsError"].is_string() || value["tools_error"].is_string();
    let tool_count = if tools_failed { None } else { value["tools"].as_object().map(serde_json::Map::len) };
    let reason = match status {
        "Needs sign-in" => Some("The provider reported that authentication is required."),
        "Failed" => Some("The provider reported a startup failure."),
        _ if tools_failed => Some("The provider reported that tool discovery failed."),
        _ => None,
    };
    Some(luna_window::dto::Server { name: name.into(), status: status.into(), tool_count, reason: reason.map(str::to_owned) })
}

/// Tells the window the list has changed.
pub fn changed() {
    // A change may have freed a place: what waits for one starts (places.rs).
    wake();
    crate::emit::to_ui("agent://background", background_helpers());
}

fn activity_of(e: &Entry) -> Option<u64> {
    let o = &e.observed;
    let started = e.run.as_ref().map_or(0, |run| run.started_ms);
    [o.event_ms, o.turn_ended_ms, started].into_iter().max().filter(|ms| *ms > 0)
}

/// What `luna_session_get` says of a helper beyond its state.
pub fn signs(id: &str) -> Option<Signs> {
    let (mut signs, provider, launch) = {
        let r = lock();
        let e = r.entries.get(id)?;
        let o = &e.observed;
        let turn_started = e.run.as_ref().map(|run| run.started_ms);
        let last = [o.event_ms, o.turn_ended_ms, turn_started.unwrap_or(0)].into_iter().max().filter(|ms| *ms > 0);
        let signs = Signs {
            turn_started_at: turn_started.and_then(iso),
            last_activity_at: last.and_then(iso),
            // A Codex rollout that would not read: what it was asked to run on,
            // once a turn has got through on it.
            resolved_model: o.model.clone().or_else(|| e.spec.model.clone().filter(|_| e.spec.provider == Provider::Codex && o.answered)),
            context: None,
            context_to_compact: None,
            left_running: left_shown(e),
        };
        (signs, e.spec.provider, e.compaction.clone())
    };
    // Off the transcript, with the lock let go: every helper's events wait on it.
    if let Some((context, left)) = transcript(id).and_then(|path| Context::read(&path, id, provider, launch.as_ref())) {
        signs.context_to_compact = left;
        signs.context = Some(context);
    }
    Some(signs)
}

/// While a turn runs, how long its CLI has said nothing: no event on its
/// stdout or stderr since this long, or since the turn began. A tool call that
/// hangs shows as this and nothing else.
pub fn turn_quiet_ms(id: &str, now: u64) -> Option<u64> {
    let r = lock();
    let e = r.entries.get(id)?;
    let run = e.run.as_ref()?;
    Some(now.saturating_sub(e.observed.event_ms.max(run.started_ms)))
}

/// Whether a helper's turn has answered and is up only for what it left in the
/// background (`Run::after_result`), without reading its job.
pub fn turn_answered(id: &str) -> bool {
    lock().entries.get(id).and_then(|e| e.run.as_ref()).is_some_and(|run| run.after_result)
}

/// What a helper's turn that has answered waits on, as its job shows it.
pub struct Waiting {
    /// The processes in its job besides the CLI, by name, each once.
    pub procs: Vec<String>,
}

/// Whether a helper's turn is only waiting on what it left in the background:
/// its CLI has written the turn's result and is still up (`Run::after_result`).
/// Its job as last read (`lives`).
pub fn waits_on_background(id: &str) -> Option<Waiting> {
    let r = lock();
    let run = r.entries.get(id)?.run.as_ref().filter(|run| run.after_result)?;
    let mut procs: Vec<String> = Vec::new();
    for l in run.watched.iter().filter(|l| Some(l.pid) != run.pid) {
        if !procs.contains(&l.exe) {
            procs.push(l.exe.clone());
        }
    }
    Some(Waiting { procs })
}

/// The latest look at a running helper, for the arming report. Its CLI
/// itself is the running turn, separate from the work it started.
pub(crate) fn running_processes(id: &str) -> Vec<String> {
    let registry = lock();
    let Some(e) = registry.entries.get(id) else { return Vec::new() };
    let Some(run) = &e.run else { return Vec::new() };
    run.watched.iter().filter(|l| Some(l.pid) != run.pid).map(Leftover::label).chain(e.outside_names.iter().cloned()).collect()
}

/// What the window needs to make a helper a chat of the person's own. No parent:
/// the chat is nobody's helper.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Promoted {
    pub id: String,
    pub provider: Provider,
    pub account_path: String,
    pub folder: String,
    pub worktree_path: Option<String>,
    pub session_id: Option<String>,
    pub name: Option<String>,
    /// Whether its caller gave it that name, or it is its prompt's opening.
    pub name_given: bool,
    pub settings: Value,
    pub tools: bool,
}

/// Starts handing a helper over to the person as a chat row of their own, from
/// which on the window runs it by resuming its conversation in a terminal like
/// any chat's: what the row needs. Not while a turn runs — the conversation would
/// be in two processes at once. The helper stays, with no turn starting and out of
/// its parent's reach to stop or delete, until the window says how the row came out
/// (`background_promoted`): a row it could not make leaves the helper as it was,
/// its parent's, rather than neither.
///
/// `opening` is the window's id for this opening: refused if the window has
/// said that opening failed already (`Entry::called_off`), its word to begin it
/// having come after that one.
pub fn background_promote_as(id: String, opening: Option<String>) -> Result<Promoted, String> {
    let (spec, cwd, session) = {
        let mut r = lock();
        let e = r.entries.get_mut(&id).ok_or("no such helper")?;
        if opening.is_some() && e.called_off == opening {
            e.called_off = None;
            return Err("the window gave this opening up before the word to begin it came".into());
        }
        if e.run.is_some() {
            return Err("it is in the middle of a turn; open it once the turn is over".into());
        }
        // Its job goes with the entry, and what is still in it would run on
        // with nobody counting it for the machine or ending it.
        if e.occupied() || e.ending_left {
            return Err("what its turns left is still running; stop it first, or open it once that is over".into());
        }
        // Taken up after a core that did not end its turn (`unsure`): its CLI may
        // run on, untied, on the same conversation a pane would resume. Until
        // that process is seen gone (`settle_unsure`).
        if e.settle_unsure() {
            return Err("its last turn may still be running from before Luna restarted; open it once that process has ended".into());
        }
        // One opening at a time: a second would make a second row of the one id.
        if e.promoting {
            return Err("it is being opened as a chat already".into());
        }
        // A delete has it (agents/teardown.rs): it goes, not to the person.
        if e.deleting {
            return Err("it is being deleted".into());
        }
        e.promoting = true;
        e.promotion = opening;
        e.promoting_since = crate::throttle::now_ms();
        e.promoting_at = std::time::Instant::now();
        (e.spec.clone(), e.cwd.clone(), e.session.clone())
    };
    // A core killed now holds it the same way in the next (persist.rs), until the
    // window settles the row it may have made.
    save();
    changed();
    let worktree_path = cwd.filter(|c| !crate::pty::same_dir(c, &spec.folder));
    Ok(Promoted {
        provider: spec.provider,
        account_path: spec.account_path.clone(),
        folder: crate::checkout::project_of(&spec.folder).unwrap_or_else(|| spec.folder.clone()),
        worktree_path: worktree_path.or_else(|| crate::checkout::project_of(&spec.folder).map(|_| spec.folder.clone())),
        session_id: session,
        name: crate::agents::chat_name(&id),
        name_given: crate::agents::name_given(&id),
        settings: crate::agents::settings_of(&id),
        tools: spec.tools,
        id,
    })
}

/// The window's word on a helper `background_promote` began handing over: its
/// row made (`error` None), it is the person's for good (agents/handover.rs) and
/// its record goes, what was sent to it meanwhile and what never reached it told of
/// to whoever sent it; or the row could not be made, and it goes on as its parent's
/// helper, what was sent meanwhile its next turn. Also said by a window settling
/// what one gone before it was opening, whose row it finds or not. Whether it was
/// handed over: not for a row made for an opening that is over (PROMOTE_TIMEOUT_MS
/// gave it back to its parent), which the window lets go of. Said again (a retry
/// whose first answer was lost), it changes nothing: the handover happens once,
/// and what the person's chat has come to owe or be owed since stands. Nor does
/// a row not made undo one being handed over on an earlier word.
///
/// `opening` is the window's id for the opening the word is of. A failure for
/// one that has not begun here (its word to begin still on its way) is kept, so
/// that word begins nothing (`background_promote_as`); one for another opening
/// than the one under way undoes nothing.
pub fn background_promoted_as(id: String, error: Option<String>, opening: Option<String>) -> Result<bool, String> {
    let Some(why) = error else {
        let hook_grants = {
            let mut r = lock();
            match r.entries.get_mut(&id) {
                Some(e) if !e.promoting => return Ok(false),
                // Being handed over on an earlier word.
                Some(e) if e.handing => return Ok(true),
                // Not to lapse while it is handed over.
                Some(e) => {
                    e.handing = true;
                    e.promoting_since = crate::throttle::now_ms();
                    e.promoting_at = std::time::Instant::now();
                    (e.spec.provider == Provider::Codex).then(|| e.spec.project_hook_grants.clone().unwrap_or_default())
                }
                // Handed over already, or deleted meanwhile: nothing more to do.
                None => return Ok(true),
            }
        };
        let (mut count, mut thread) = (None, None);
        #[cfg(windows)]
        let mut receipts = Vec::new();
        let handed = crate::agents::take_over(&id, || {
            // A pane may start as soon as the helper entry is gone
            // (pty/start.rs `not_a_helper`). Give the chat its grants first.
            if let Some(grants) = hook_grants {
                crate::agents::carry_codex_project_hooks(&id, grants);
            }
            // Gone already (deleted meanwhile): the row has its conversation.
            let mut e = lock().entries.remove(&id)?;
            #[cfg(windows)]
            {
                receipts = e.take_receipts();
            }
            count = Some(e.turns_ended);
            thread = e.session.clone();
            let mut unsent = std::mem::take(&mut e.undelivered);
            unsent.extend(std::mem::take(&mut e.queue));
            Some(unsent)
        });
        // Nothing changed hands (a notice about it would not finish going in): it
        // is still being opened, and the window says it again.
        if let Err(e) = handed {
            if let Some(entry) = lock().entries.get_mut(&id) {
                entry.handing = false;
            }
            return Err(e);
        }
        #[cfg(windows)]
        if !receipts.is_empty() {
            save_and_discard(receipts);
        }
        // Its count goes on in the chat's track, so a count anyone was shown of it
        // stays one it has passed.
        if let Some(n) = count {
            crate::activity::count_at_least(&id, n);
        }
        // The conversation the pane resumes: a Codex one still carries what it
        // was started with, and is told so there (agents/handover.rs).
        crate::agents::started_in(&id, thread.as_deref());
        changed();
        // Or a core killed now would take it up beside the chat it has become.
        save();
        return Ok(true);
    };
    match lock().entries.get_mut(&id) {
        // Its row is made and it is being handed over on that word (a window
        // settling what one gone before it was opening, or a word come late):
        // undone now, its next turn would start beside the chat it becomes.
        Some(e) if e.handing => return Ok(true),
        // Not being opened (given back already, PROMOTE_TIMEOUT_MS, or its
        // word to begin still on its way): nothing to undo, and nothing to go
        // on with twice; that word, come late, begins nothing.
        Some(e) if !e.promoting => {
            if opening.is_some() {
                e.called_off = opening;
            }
            return Ok(false);
        }
        // Another opening than the one that failed.
        Some(e) if opening.is_some() && e.promotion.is_some() && e.promotion != opening => return Ok(false),
        Some(e) => {
            e.promoting = false;
            e.promotion = None;
        }
        None => return Ok(false),
    }
    crate::log::warn("background", &format!("{} was not opened as a chat: {}", crate::agents::label(&id), crate::agents::for_log(&why)));
    save();
    go_on(&id);
    Ok(false)
}

/// `background_promote_as` of no opening id in particular, for the tests.
#[cfg(test)]
pub fn background_promote(id: String) -> Result<Promoted, String> {
    background_promote_as(id, None)
}

/// `background_promoted_as` of no opening id in particular, for the tests.
#[cfg(test)]
pub fn background_promoted(id: String, error: Option<String>) -> Result<bool, String> {
    background_promoted_as(id, error, None)
}

/// How long an opening as a chat may go unsettled before the helper goes back to
/// its parent: the window confirms in seconds and tries again for minutes, and one
/// that went away settles it when it comes back, as does one that finds a core
/// again (the window's workspace.rs `settle_openings`). Past this the
/// parent, which can neither stop nor delete it meanwhile, has waited enough.
pub(super) const PROMOTE_TIMEOUT_MS: u64 = 15 * 60 * 1000;

/// Openings unsettled past PROMOTE_TIMEOUT_MS at `now`, on the monotonic clock,
/// go back to their parents, which hear so (agents/handover.rs `opening_lapsed`).
/// Never one being handed over on the window's word that its row is made
/// (`handing`): given back then, its queued turn would start beside the chat.
/// From each read of the records (`lives`).
fn lapse_openings(now: std::time::Instant) {
    lapse_openings_matching(now, |_| true);
}

/// Let tests advance the deadline for their own helpers in the shared registry.
fn lapse_openings_matching(now: std::time::Instant, includes: impl Fn(&str) -> bool) {
    let timeout = std::time::Duration::from_millis(PROMOTE_TIMEOUT_MS);
    let overdue = |e: &Entry| e.promoting && !e.handing && now.saturating_duration_since(e.promoting_at) >= timeout;
    let ids: Vec<String> = lock().entries.iter().filter(|(id, e)| includes(id) && overdue(e)).map(|(id, _)| id.clone()).collect();
    for id in ids {
        // Again under the lock: a window settling it meanwhile has it.
        let lapsed = lock().entries.get_mut(&id).filter(|e| overdue(e)).map(|e| e.promoting = false).is_some();
        if !lapsed {
            continue;
        }
        crate::log::warn(
            "background",
            &format!(
                "{} was not opened as a chat: the window did not settle the opening within {} minutes",
                crate::agents::label(&id),
                PROMOTE_TIMEOUT_MS / 60_000
            ),
        );
        save();
        crate::agents::opening_lapsed(&id);
        go_on(&id);
    }
}

pub fn background_kill(id: String) {
    kill(&id);
}

/// The person's Delete. A helper at work goes only with `stop_working`, a yes of
/// its own, which a box ticked for the chat above it is not (agents/teardown.rs).
/// `of_chat`, from a chat's Delete dialog: refused if the helper hangs from
/// another chat by now.
pub fn background_delete(id: String, stop_working: Option<bool>, of_chat: Option<String>) -> Result<(), String> {
    crate::agents::delete_by_user(&id, stop_working.unwrap_or(false), of_chat.as_deref())
}

/// What each helper named has at stake in a delete (agents/teardown.rs `AtStake`),
/// for the Delete dialog to list before anything goes.
pub fn background_at_stake(ids: Vec<String>) -> Vec<crate::agents::AtStake> {
    // A dialog lists a chat's helpers, a handful: more is no call of the window's.
    crate::agents::at_stake(&ids[..ids.len().min(MAX_AT_STAKE)])
}

/// The most helpers one `background_at_stake` looks at: each takes a git status.
const MAX_AT_STAKE: usize = 32;

/// The most messages a look at a helper's conversation gives, the newest; and
/// the most characters of each. A first look at a long conversation would
/// otherwise carry all of it to the window at once.
const VIEW_MESSAGES: usize = 200;
const VIEW_TEXT: usize = 20_000;
/// The most of a conversation's file one look reads, back from its end: a first
/// look at a long one, or one grown by more since the last, starts that far back,
/// at a line's start, and says it passed over what came before. With tool results
/// in it a transcript runs to hundreds of MB, and a look comes every second.
const VIEW_SCAN: u64 = 2 * 1024 * 1024;
/// A line longer than this (a tool's whole output, a file read in) is passed over
/// unread rather than parsed.
const VIEW_LINE: usize = 256 * 1024;

/// What the window's read-only view of a helper shows (`background_transcript`).
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    pub messages: Vec<crate::agents::Message>,
    /// Pass back as `since` for what comes after.
    pub cursor: u64,
    /// The file it was read from: another one (a new conversation) starts the
    /// view over from the top.
    pub file: Option<String>,
    /// A turn is running: the view looks again soon.
    pub running: bool,
    /// Older messages a first look left out (VIEW_MESSAGES).
    #[serde(skip_serializing_if = "is_zero")]
    pub left_out: usize,
    /// Part of the conversation was passed over unread: too far back (VIEW_SCAN),
    /// or a line too long (VIEW_LINE).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub passed_over: bool,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// A helper's conversation from `since` on, for the window's read-only view of it:
/// read off its transcript by the same readers `luna_message_list` uses, tool calls marked.
/// The file comes from the helper's own record, never from the window; `file` is
/// the one `since` was a cursor into, and a cursor into another reads from the top.
pub fn background_transcript(id: String, since: Option<u64>, file: Option<String>) -> Result<Transcript, String> {
    let (provider, running) = {
        let r = lock();
        let e = r.entries.get(&id).ok_or("no such helper")?;
        (e.spec.provider, e.run.is_some())
    };
    let Some(path) = transcript(&id) else {
        return Ok(Transcript { messages: Vec::new(), cursor: 0, file: None, running, left_out: 0, passed_over: false });
    };
    let same = file.is_some_and(|f| std::path::Path::new(&f) == path);
    Ok(view_of(&path, provider, if same { since.unwrap_or(0) } else { 0 }, running))
}

/// `background_transcript` of a file: at most VIEW_SCAN of it read into memory,
/// its complete lines no longer than VIEW_LINE given to the transcript readers
/// that work on bytes (`luna_lib::transcripts`), the newest VIEW_MESSAGES kept.
pub(crate) fn view_of(path: &std::path::Path, provider: Provider, since: u64, running: bool) -> Transcript {
    let len = std::fs::metadata(path).map_or(0, |m| m.len());
    // A cursor past the end is one into a file since cut short or written anew.
    let since = if since > len { 0 } else { since };
    let start = since.max(len.saturating_sub(VIEW_SCAN));
    let bytes = read_span(path, start, len);
    // Started past the cursor, most likely mid-line: from the next line on. With
    // none yet, from here, the fragment read as no message.
    let skip = if start > since { bytes.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1) } else { 0 };
    let span = &bytes[skip..];
    // A last line without its newline is still being written: the next look's.
    let whole = span.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let mut lines = Vec::with_capacity(whole);
    let mut too_long = false;
    for line in span[..whole].split_inclusive(|b| *b == b'\n') {
        if line.len() > VIEW_LINE {
            too_long = true;
            lines.push(b'\n');
        } else {
            lines.extend_from_slice(line);
        }
    }
    drop(bytes);
    let mut messages = match provider {
        Provider::Claude => crate::claude::session::messages_in(&lines, 0, true).0,
        Provider::Codex => crate::codex::session::messages_in(&lines).0,
    };
    let left_out = messages.len().saturating_sub(VIEW_MESSAGES);
    messages.drain(..left_out);
    for m in &mut messages {
        if m.text.chars().count() > VIEW_TEXT {
            m.text = format!("{}…", m.text.chars().take(VIEW_TEXT).collect::<String>());
        }
    }
    let cursor = start + (skip + whole) as u64;
    let passed_over = start > since || too_long;
    Transcript { messages, cursor, file: Some(path.to_string_lossy().into_owned()), running, left_out, passed_over }
}

/// Bytes `from..to` of a file, fewer if it is shorter by now; none if it will not read.
fn read_span(path: &std::path::Path, from: u64, to: u64) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    if f.seek(SeekFrom::Start(from)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::with_capacity(to.saturating_sub(from) as usize);
    let _ = f.take(to.saturating_sub(from)).read_to_end(&mut bytes);
    bytes
}

/// A helper's lifecycle record, off what Luna holds of it: its turn's process
/// and what its stream-json events said (a question or permission its CLI
/// asked on its stdout, held), and between turns what its turns left in its job, each a
/// shell running for as long as it is there.
pub(super) fn life_of(e: &Entry) -> crate::activity::Life {
    use crate::activity::{Background, Life, Outcome, Phase};
    let left = e.run.is_none() && e.left_running;
    let mut names: Vec<_> = if left { e.left.iter().map(Leftover::label).collect() } else { Vec::new() };
    if e.run.is_none() {
        names.extend(e.outside_names.iter().cloned());
    }
    let phase = match &e.run {
        Some(_) if !e.held.is_empty() => Phase::Asking,
        Some(_) => Phase::Running,
        None => Phase::Ended,
    };
    let ended = phase == Phase::Ended && e.turns_ended > 0;
    Life {
        phase,
        outcome: ended.then(|| match e.error.as_deref() {
            Some(why) if is_stop(why) => Outcome::Stopped,
            why => Outcome::of_error(why),
        }),
        error: e.error.clone().filter(|_| ended),
        turn_started_ms: e.run.as_ref().map(|run| run.started_ms),
        background: Background {
            // One read as left that a stop is still ending, or one not yet
            // looked at by name, is there all the same.
            shells: names.len().max(usize::from(left)) as u32,
            names,
            unlisted: e.run.is_none() && (e.left_unlisted || e.in_doubt() || !e.outside.is_empty()),
            ..Default::default()
        },
        turns_ended: e.turns_ended,
        at_prompt: false,
    }
}

/// A helper's record, None for no helper of that id.
pub fn life(id: &str) -> Option<crate::activity::Life> {
    lock().entries.get(id).map(life_of)
}

/// The helper's turn as the agent layer counts it, off its record.
pub fn turn_state(id: &str) -> Option<crate::activity::TurnState> {
    life(id).map(|l| crate::activity::TurnState::of(&l))
}

/// What a helper's turns left in its job, as read now, by name.
pub(super) fn left_of(read: Vec<(crate::procs::ProcRead, String)>) -> Vec<Leftover> {
    read.into_iter().map(|(r, exe)| Leftover { pid: r.pid, exe, started_ms: r.started_ms }).collect()
}

/// Notes what a helper's job held at a look between its turns (`procs::left_in`):
/// None, a job that would not list, keeps what was last seen and marks it not
/// known (`left_unlisted`), which its record counts as active. Whether what is
/// there changed, for the window.
pub(super) fn note_left(e: &mut Entry, read: Option<Vec<(crate::procs::ProcRead, String)>>) -> bool {
    let Some(read) = read else {
        let changed = !e.left_unlisted;
        e.left_unlisted = true;
        return changed;
    };
    let read = left_of(read);
    let pids = |left: &[Leftover]| left.iter().map(|l| (l.pid, l.started_ms)).collect::<Vec<_>>();
    let changed = e.left_unlisted || pids(&read) != pids(&e.left);
    e.left_unlisted = false;
    e.left_running = !read.is_empty();
    e.left = read;
    changed
}

#[cfg(all(test, windows))]
pub fn lives() -> Vec<(String, crate::activity::Life)> {
    lives_on(&Default::default()).into_iter().map(|(id, life, _)| (id, life)).collect()
}

/// Every helper's record, for the board power/ follows: between turns what
/// its turns left is read afresh from its job first, to be shown: it is no
/// activity, so a leftover that keeps starting others does not hold a
/// power-off's quiet window open. With each, whether a turn an earlier core
/// left may still be running (`Entry::in_doubt`), looked at afresh. Each read
/// lapses the openings the window never settled too.
pub(crate) fn lives_on(desktop: &crate::procs::Desktop) -> Vec<(String, crate::activity::Life, bool)> {
    lapse_openings(std::time::Instant::now());
    let mut moved = false;
    #[cfg(windows)]
    {
        let receipts: Vec<_> = {
            let mut r = lock();
            if r.closed {
                Vec::new()
            } else {
                r.entries
                    .iter_mut()
                    .flat_map(|(id, e)| {
                        let unlisted = e.left_unlisted;
                        let retired = finish_job_handoff(id, e);
                        moved |= unlisted != e.left_unlisted;
                        retired
                    })
                    .collect()
            }
        };
        if !receipts.is_empty() {
            save_and_discard(receipts);
        }
    }
    // Its CLIs' asks on stdout nobody answered in time are refused, and those
    // that can no longer be answered go (ask.rs `expire_asks`).
    let expired = expire_asks();
    moved |= expired;
    // Observe active turns too: the launcher may exit before the turn does.
    let jobs: Vec<_> = lock()
        .entries
        .iter()
        .filter_map(|(id, e)| {
            let run = e.run.as_ref();
            if run.is_some_and(|r| r.pid.is_none() || (!cfg!(windows) && !r.after_result)) {
                return None;
            }
            Some((id.clone(), e.job.clone()?, e.work.clone(), run.and_then(|r| r.pid)))
        })
        .collect();
    for (id, job, work, running) in jobs {
        let read = work.read(desktop, Some(&job), running, |_| true);
        let mut registry = lock();
        let Some(e) =
            registry.entries.get_mut(&id).filter(|e| !e.ending_left && e.job.as_ref().is_some_and(|j| std::sync::Arc::ptr_eq(j, &job)))
        else {
            continue;
        };
        match (&mut e.run, running) {
            (Some(run), Some(pid)) if run.pid == Some(pid) => run.watched = left_of(read.unwrap_or_default()),
            (None, None) => moved |= note_left(e, read),
            _ => {}
        }
    }
    refresh_outside(desktop, &mut moved);
    if expired {
        crate::activity::touch();
    }
    if moved {
        changed();
    }
    let mut r = lock();
    let read = |(id, e): (&String, &mut Entry)| {
        e.settle_unsure();
        (id.clone(), life_of(e), e.in_doubt())
    };
    r.entries.iter_mut().map(read).collect()
}

fn refresh_outside(desktop: &crate::procs::Desktop, moved: &mut bool) {
    let outside: Vec<_> = lock()
        .entries
        .iter_mut()
        .filter(|(_, e)| (cfg!(windows) || e.run.is_none()) && !e.outside.is_empty())
        .map(|(id, e)| (id.clone(), e.turns_ended, e.run.as_ref().map(|run| run.claim), walks(e)))
        .collect();
    // Only a snapshot taken after observing the turn end can retire a
    // walk. An active turn can record app ancestry and worker names.
    let after_turns = crate::procs::Desktop::default();
    for (id, ended, claim, turns) in outside {
        let reads = read_walks(if claim.is_none() { &after_turns } else { desktop }, turns);
        if let Some(e) = lock().entries.get_mut(&id).filter(|e| e.turns_ended == ended && e.run.as_ref().map(|run| run.claim) == claim) {
            *moved |= see_outside(e, reads);
        }
    }
}

type Walks = Vec<((u32, u64), crate::procs::Work)>;

pub(super) fn walks(e: &mut Entry) -> Walks {
    e.outside.iter().map(|turn| (*turn, e.walks.entry(*turn).or_default().clone())).collect()
}

pub(super) fn read_walks(
    desktop: &crate::procs::Desktop,
    turns: Walks,
) -> Vec<((u32, u64), Option<Vec<(crate::procs::ProcRead, String)>>)> {
    turns.into_iter().map(|((pid, since), work)| ((pid, since), work.below(desktop, pid, since))).collect()
}

/// What a walk found below each turn that was in no job (`Entry::outside`):
/// one with nothing left below it is done with; one that could not be walked,
/// or with something there, stays not known. Whether any went.
pub(super) fn see_outside(e: &mut Entry, reads: Vec<((u32, u64), Option<Vec<(crate::procs::ProcRead, String)>>)>) -> bool {
    let before = e.outside.len();
    let mut names = Vec::new();
    for (turn, read) in reads {
        let Some(left) = read else { continue };
        if left.is_empty() && e.run.is_none() {
            e.outside.retain(|t| *t != turn);
            e.walks.remove(&turn);
        } else if e.outside.contains(&turn) {
            names.extend(left_of(left).iter().map(Leftover::label));
        }
    }
    let changed = e.outside.len() != before || e.outside_names != names;
    e.outside_names = names;
    changed
}

#[cfg(test)]
mod tests {
    #[test]
    fn properties_show_mcp_status_without_publishing_provider_error_text() {
        let failed = server_status(&serde_json::json!({
            "name": "Example tools", "runtimeStatus": "failed", "toolsError": "credentials=secret", "tools": {}
        }))
        .unwrap();
        assert_eq!(failed.status, "Failed");
        assert_eq!(failed.name, "Example tools");
        assert_eq!(failed.tool_count, None);
        assert!(!serde_json::to_string(&failed).unwrap().contains("secret"));
        let ready = server_status(&serde_json::json!({
            "name": "example", "runtimeStatus": "connected", "tools": { "list": {} }
        }))
        .unwrap();
        assert_eq!(ready.tool_count, Some(1));
        assert!(server_status(&serde_json::json!({ "name": "luna", "status": "connected" })).is_none());
    }

    use super::*;

    /// A background helper's comes from the transcript its conversation is in.
    #[test]
    fn a_helpers_context_is_read_off_its_transcript() {
        let account = std::env::temp_dir().join(format!("luna-helper-context-{}", std::process::id()));
        let account = account.to_string_lossy().into_owned();
        test_helper("context-0", &account, None, false);
        assert_eq!(signs("context-0").unwrap().context, None, "no conversation yet");
        test_helper("context-1", &account, Some("sid-context"), false);
        assert_eq!(signs("context-1").unwrap().context, None, "no turn has run");
        let path = crate::claude::session::transcript_file(&account, &account, "sid-context");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let answer = r#"{"type":"assistant","message":{"model":"claude-sonnet-4-5","usage":{"input_tokens":150000},"content":[]}}"#;
        std::fs::write(&path, format!("{answer}\n")).unwrap();
        let s = signs("context-1").unwrap();
        assert_eq!(s.context, Some(Context { pct: 75, tokens: 150_000, window: 200_000, basis: "model" }));
        assert_eq!(s.context_to_compact, None);
        assert!(serde_json::to_string(&s).unwrap().contains(r#""context":{"pct":75,"tokens":150000,"window":200000,"basis":"model"}"#));
        lock().entries.get_mut("context-1").unwrap().compaction = Some(crate::to_compact::Launch {
            provider: Provider::Claude,
            account_path: account.clone(),
            folder: account.clone(),
            start: 1,
            claude_window: Some(100_000),
            codex: None,
        });
        let boundary = r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"postTokens":10000}}"#;
        std::fs::write(&path, format!("{answer}\n{boundary}\n")).unwrap();
        let compacted = signs("context-1").unwrap();
        assert_eq!(compacted.context, Some(Context { pct: 15, tokens: 10_000, window: 67_000, basis: "autoCompact" }));
        assert_eq!(compacted.context_to_compact, Some(57_000));
        lock().entries.remove("context-0");
        lock().entries.remove("context-1");
        let _ = std::fs::remove_dir_all(&account);
    }

    #[test]
    fn the_pane_and_session_get_use_the_same_context_basis() {
        let (parent, kid, sid) = ("pane-ctx-parent", "pane-ctx-helper", "abcdef");
        let dir = std::env::temp_dir().join(format!("luna-pane-context-{}", std::process::id()));
        let account = dir.to_str().unwrap();
        let path = crate::claude::session::transcript_file(account, account, sid);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            concat!(r#"{"type":"assistant","message":{"model":"claude-sonnet-4-5","usage":{"input_tokens":150000},"content":[]}}"#, "\n"),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("sessions")).unwrap();
        std::fs::write(dir.join("sessions/1.json"), json!({ "cwd": account, "sessionId": sid }).to_string()).unwrap();
        test_helper(kid, account, Some(sid), false);
        crate::agents::register(parent, Provider::Claude, account, account, None, true, json!({}));
        crate::agents::register(kid, Provider::Claude, account, account, Some(parent), false, json!({}));
        lock().entries.get_mut(kid).unwrap().compaction = Some(crate::to_compact::Launch {
            provider: Provider::Claude,
            account_path: account.into(),
            folder: account.into(),
            start: 1,
            claude_window: None,
            codex: None,
        });

        let settings = dir.join("settings.json");
        std::fs::write(&settings, r#"{"autoCompactWindow": 195000}"#).unwrap();
        let context = || crate::agents::session_get(parent, kid, false, &["diagnostics".into()]).unwrap()["context"].clone();
        let pane = || serde_json::to_value(crate::pty::probe::resumed_claude_look_for_test(kid, account, 1)).unwrap()["meta"].clone();
        assert_eq!(context(), json!({ "pct": 93, "tokens": 150_000, "window": 162_000, "basis": "autoCompact" }));
        assert_eq!(pane()["contextToCompact"], 12_000);
        assert_eq!(pane()["context"], 150_000.0 / 162_000.0);

        std::fs::write(&settings, r#"{"autoCompactEnabled": false}"#).unwrap();
        assert_eq!(context(), json!({ "pct": 75, "tokens": 150_000, "window": 200_000, "basis": "model" }));
        assert!(pane()["contextToCompact"].is_null());
        assert_eq!(pane()["context"], 0.75);

        gone_for_test(kid);
        crate::agents::forget(kid);
        crate::agents::forget(parent);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A turn that could not be put in the helper's job left what it started in
    /// no job: after it, the helper is not known (active), not ended on an
    /// empty job, until a walk below the turn finds nothing left.
    #[test]
    fn a_turn_in_no_job_is_not_known_until_a_walk_finds_nothing() {
        test_helper("outside-1", "C:\\acc", Some("s"), false);
        let mut r = lock();
        let e = r.entries.get_mut("outside-1").unwrap();
        e.turns_ended = 1;
        e.outside.push((4242, 1_000));
        assert!(e.job.is_none(), "nothing to list: no job at all");
        let l = life_of(e);
        assert!(l.background.unlisted && l.active(), "{l:?}");
        assert!(!see_outside(e, vec![((4242, 1_000), None)]), "a walk that could not be made says nothing");
        let shell = (crate::procs::ProcRead { pid: 4300, started_ms: 2_000 }, "node.exe".to_string());
        assert!(see_outside(e, vec![((4242, 1_000), Some(vec![shell]))]));
        assert_eq!(life_of(e).background.names, ["node.exe (pid 4300)"]);
        assert!(life_of(e).active(), "something of it still runs");
        assert!(see_outside(e, vec![((4242, 1_000), Some(Vec::new()))]));
        assert!(!life_of(e).active(), "nothing of it left");
        r.entries.remove("outside-1");
    }

    #[cfg(windows)]
    #[test]
    fn fallback_retirement_uses_a_snapshot_after_the_turn_ended() {
        use crate::procs::testkit::{idler, isolated, Kids};
        if !isolated("background::rows::tests::fallback_retirement_uses_a_snapshot_after_the_turn_ended") {
            return;
        }
        let id = "outside-server";
        let pid = std::process::id();
        let mut e = entry(Provider::Codex);
        e.outside.push((pid, 0));
        e.run = Some(Run::claimed(Some(pid), 0));
        lock().entries.insert(id.into(), e);
        let early = crate::procs::Desktop::default();
        let mut moved = false;
        refresh_outside(&early, &mut moved);
        let kids = Kids(vec![idler(30)]);
        test_turn_ended(id);
        refresh_outside(&early, &mut moved);
        let e = lock().entries.remove(id).unwrap();
        assert_eq!(e.outside, [(pid, 0)]);
        let life = life_of(&e);
        assert!(life.active());
        assert_eq!(life.background.names[0].to_ascii_lowercase(), format!("ping.exe (pid {})", kids.0[0].id()));
    }

    #[test]
    fn signs_say_when_the_turn_began_and_what_it_was_last_seen_doing() {
        test_helper("signs-1", "C:\\acc", Some("s"), false);
        let s = signs("signs-1").unwrap();
        assert_eq!((s.turn_started_at.clone(), s.last_activity_at.clone(), s.context.as_ref()), (None, None, None), "nothing known yet");
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(text, r#"{"turnStartedAt":null}"#, "null between turns, the rest left out");
        {
            let mut r = lock();
            let e = r.entries.get_mut("signs-1").unwrap();
            e.run = Some(Run::claimed(None, 1_793_000_000_000));
            e.observed.event_ms = 1_793_000_060_000;
        }
        let s = signs("signs-1").unwrap();
        assert_eq!(s.turn_started_at.as_deref(), iso(1_793_000_000_000).as_deref());
        assert_eq!(s.last_activity_at.as_deref(), iso(1_793_000_060_000).as_deref());
        assert!(s.turn_started_at.unwrap().ends_with('Z'));
        lock().entries.remove("signs-1");
    }

    /// The window's view of a helper tails its conversation: a first look has
    /// what there is (the newest, if long), each next one what came since, both
    /// providers by the readers `luna_message_list` uses; another file starts over.
    #[test]
    fn the_view_of_a_helper_tails_its_conversation_read_only() {
        let dir = std::env::temp_dir().join(format!("luna-view-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let append = |path: &std::path::Path, line: String| {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
            writeln!(f, "{line}").unwrap();
        };
        let claude_user = |t: &str| json!({ "type": "user", "message": { "role": "user", "content": t } }).to_string();
        let claude_said = |t: &str| json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": t }] } }).to_string();
        let codex_user = |t: &str| {
            json!({ "type": "response_item", "payload": { "type": "message", "role": "user", "content": [{ "type": "input_text", "text": t }] } }).to_string()
        };
        let codex_said = |t: &str| {
            json!({ "type": "response_item", "payload": { "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": t }] } }).to_string()
        };
        for (provider, user, said) in [
            (Provider::Claude, &claude_user as &dyn Fn(&str) -> String, &claude_said as &dyn Fn(&str) -> String),
            (Provider::Codex, &codex_user, &codex_said),
        ] {
            let path = dir.join(format!("{}.jsonl", provider.as_str()));
            append(&path, user("do the job"));
            append(&path, said("starting on it"));
            let first = view_of(&path, provider, 0, true);
            let texts: Vec<&str> = first.messages.iter().map(|m| m.text.as_str()).collect();
            assert_eq!(texts, ["do the job", "starting on it"], "{provider:?}");
            assert!(first.running && first.left_out == 0);
            // Nothing new: nothing.
            assert!(view_of(&path, provider, first.cursor, true).messages.is_empty());
            // A line still being written is not read until it is whole.
            {
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
                write!(f, "{}", &said("half")[..10]).unwrap();
            }
            let half = view_of(&path, provider, first.cursor, true);
            assert!(half.messages.is_empty() && half.cursor == first.cursor, "{provider:?}");
            let _ = std::fs::write(&path, format!("{}\n{}\n{}\n", user("do the job"), said("starting on it"), said("done: all green")));
            let next = view_of(&path, provider, first.cursor, false);
            assert_eq!(next.messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["done: all green"], "{provider:?}");
            assert!(!next.running);
            let _ = std::fs::remove_file(&path);
        }
        // A long conversation: the newest, each cut to its length.
        let long = dir.join("long.jsonl");
        for i in 0..(VIEW_MESSAGES + 5) {
            append(&long, claude_said(&format!("message {i}")));
        }
        append(&long, claude_said(&"x".repeat(VIEW_TEXT + 10)));
        let v = view_of(&long, Provider::Claude, 0, false);
        assert_eq!((v.messages.len(), v.left_out), (VIEW_MESSAGES, 6));
        assert!(v.messages.last().unwrap().text.ends_with('…') && v.messages.last().unwrap().text.chars().count() == VIEW_TEXT + 1);
        let _ = std::fs::remove_dir_all(&dir);
        // Only a helper there is, and by its own record.
        assert!(background_transcript("view-nobody".into(), None, None).unwrap_err().contains("no such helper"));
        test_helper("view-0", "C:\\acc", None, false);
        let none = background_transcript("view-0".into(), Some(99), Some("C:\\elsewhere.jsonl".into())).unwrap();
        assert!(none.messages.is_empty() && none.file.is_none(), "no conversation yet");
        lock().entries.remove("view-0");
    }

    /// A look reads no more than VIEW_SCAN back from the end, whatever the file or
    /// the cursor, from a line's start, and passes over a line past VIEW_LINE
    /// unread; it says when it did either.
    #[test]
    fn the_view_of_a_helper_reads_a_bounded_tail() {
        let dir = std::env::temp_dir().join(format!("luna-view-bounded-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let said = |t: &str| json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": t }] } }).to_string();
        let codex_said = |t: &str| {
            json!({ "type": "response_item", "payload": { "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": t }] } }).to_string()
        };
        for (provider, line) in [(Provider::Claude, &said as &dyn Fn(&str) -> String), (Provider::Codex, &codex_said)] {
            let path = dir.join(format!("{}.jsonl", provider.as_str()));
            // Old lines worth more than a look reads, then the newest.
            let filler = line(&"o".repeat(1000));
            let mut text = String::new();
            while (text.len() as u64) < VIEW_SCAN + 4096 {
                text.push_str(&filler);
                text.push('\n');
            }
            text.push_str(&format!("{}\n", line(&"x".repeat(VIEW_LINE + 1))));
            text.push_str(&format!("{}\n", line("the newest")));
            std::fs::write(&path, &text).unwrap();
            let v = view_of(&path, provider, 0, false);
            assert!(v.passed_over, "{provider:?}");
            assert_eq!(v.cursor, text.len() as u64);
            assert_eq!(v.messages.last().map(|m| m.text.as_str()), Some("the newest"), "{provider:?}");
            assert!(v.messages.iter().all(|m| !m.text.starts_with('x')), "the long line was not read");
            assert!(v.messages.len() <= VIEW_MESSAGES);
            // Grown by more than a look reads since the last: the same.
            let later = view_of(&path, provider, 10, false);
            assert!(later.passed_over && later.cursor == text.len() as u64);
            // Nothing new: nothing, and nothing passed over.
            let again = view_of(&path, provider, v.cursor, false);
            assert!(again.messages.is_empty() && !again.passed_over);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_codex_promotion_hands_over_the_helpers_grants_before_the_pane_can_start() {
        let id = "promotion-codex-hook-grants";
        let thread = "019a0000-0000-7000-8000-000000000c0d";
        let folder = crate::golden::project();
        let account = "/accounts/openai/test";
        let empty = crate::codex::project_hooks::GrantSet::default();
        crate::agents::register(
            id,
            Provider::Codex,
            &folder,
            account,
            None,
            false,
            json!({ "background": true, (crate::agents::CODEX_PROJECT_HOOKS): empty }),
        );
        idle_for_test(id, Provider::Codex, 1, false);
        let original = json!({ "entries": { "source:stop:0:0": "sha256:example" } });
        lock().entries.get_mut(id).unwrap().spec.project_hook_grants = Some(serde_json::from_value(original.clone()).unwrap());
        background_promote(id.into()).unwrap();
        let early = crate::runtime::block_on(crate::pty::ensure_codex_session(
            None,
            id.into(),
            folder,
            account.into(),
            None,
            "low".into(),
            "never".into(),
            "read-only".into(),
            None,
            Some(thread.into()),
            false,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ));
        assert!(early.err().unwrap().contains("still a helper"));
        assert_eq!(background_promoted(id.into(), None), Ok(true));
        assert!(!has(id));
        let inherited = crate::agents::codex_chat_project_hooks(id).unwrap();
        assert_eq!(serde_json::to_value(inherited).unwrap(), original);
        crate::agents::forget(id);
        crate::activity::forget(id);
    }

    /// An opening the window never settles goes back to the helper's parent past
    /// PROMOTE_TIMEOUT_MS, which hears so; the row a window makes for it after
    /// that is refused, the helper its parent's still. Both providers alike.
    #[test]
    fn an_opening_left_unsettled_goes_back_to_its_parent() {
        for (provider, tag) in [(Provider::Claude, "cl"), (Provider::Codex, "cx")] {
            let (parent, id) = (format!("lo-{tag}-parent"), format!("lo-{tag}-helper"));
            crate::agents::register(&parent, Provider::Claude, "C:\\p", "C:\\acc\\one", None, true, json!({}));
            crate::agents::register(&id, provider, "C:\\p", "C:\\acc\\one", Some(&parent), false, json!({ "background": true }));
            idle_for_test(&id, provider, 1, false);
            background_promote(id.clone()).unwrap();
            let since = lock().entries[&id].promoting_at;
            let timeout = std::time::Duration::from_millis(PROMOTE_TIMEOUT_MS);
            // The wall clock set forward a day counts for nothing.
            lock().entries.get_mut(&id).unwrap().promoting_since -= 24 * 3600 * 1000;
            lapse_openings_matching(since + timeout - std::time::Duration::from_millis(1), |candidate| candidate == id);
            assert!(promoting(&id), "not yet");
            lapse_openings_matching(since + timeout, |candidate| candidate == id);
            assert!(!promoting(&id), "its parent's again");
            let told = crate::agents::news_for(&parent);
            assert!(told.iter().any(|l| l.contains(&format!("your helper {id}")) && l.contains("did not open")), "{told:?}");
            assert_eq!(background_promoted(id.clone(), None), Ok(false), "a row made now is refused");
            assert!(has(&id) && crate::agents::parent_of(&id).as_deref() == Some(parent.as_str()));
            gone_for_test(&id);
            crate::agents::forget(&id);
            crate::agents::forget(&parent);
        }
    }

    /// A helper taken up after a core that did not end its turn may have its
    /// CLI still running on the conversation: it is neither opened as a chat,
    /// whose pane would resume it beside that process, nor given a turn, until
    /// that process is seen gone, on every OS. Nothing known of the process, it
    /// waits.
    #[test]
    fn a_helper_whose_last_turn_may_still_run_is_not_opened() {
        // This test's own process stands for the CLI still running.
        let me = std::process::id();
        let started = crate::procs::started_of(me).expect("its own start");
        for (provider, tag) in [(Provider::Claude, "cl"), (Provider::Codex, "cx")] {
            let id = format!("un-{tag}-helper");
            idle_for_test(&id, provider, 1, false);
            for cli in [None, Some((me, started))] {
                let mut r = lock();
                let e = r.entries.get_mut(&id).unwrap();
                (e.unsure, e.cli) = (true, cli);
                drop(r);
                assert!(background_promote(id.clone()).err().is_some_and(|e| e.contains("may still be running")), "{tag} {cli:?}");
                assert!(!promoting(&id));
                let sent = send_tracked(&id, "go on".into());
                assert!(sent.err().is_some_and(|e| e.contains("may still be running")), "{tag} {cli:?}: no turn beside it");
                let interrupted = interrupt(&id, "go on".into());
                assert!(interrupted.err().is_some_and(|e| e.contains("may still be running")), "{tag} {cli:?}");
            }
            // The pid is another process's by now: started at another time.
            lock().entries.get_mut(&id).unwrap().cli = Some((me, started + 1));
            assert!(background_promote(id.clone()).is_ok(), "{tag}: once its CLI is seen gone");
            assert!(!lock().entries[&id].unsure);
            gone_for_test(&id);
        }
    }

    /// A word that an opening failed that comes before the word to begin it (a
    /// begin the window gave up waiting on, still on its way): that begin,
    /// when it lands, holds nothing. A failure of another opening than the one
    /// under way undoes nothing of it. Claude Code and Codex helpers alike.
    #[test]
    fn a_begin_that_comes_after_its_failure_holds_nothing() {
        for (provider, tag) in [(Provider::Claude, "cl"), (Provider::Codex, "cx")] {
            let id = format!("oo-{tag}-helper");
            idle_for_test(&id, provider, 1, false);
            let (o1, o2) = (Some("o1".to_string()), Some("o2".to_string()));
            assert_eq!(background_promoted_as(id.clone(), Some("gave up".into()), o1.clone()), Ok(false));
            assert!(background_promote_as(id.clone(), o1.clone()).is_err(), "{tag}: the late begin is refused");
            assert!(!promoting(&id), "{tag}: held by nothing");
            assert!(background_promote_as(id.clone(), o2.clone()).is_ok(), "{tag}: the next opening begins");
            assert_eq!(background_promoted_as(id.clone(), Some("not this one".into()), o1.clone()), Ok(false));
            assert!(promoting(&id), "{tag}: o1's failure does not undo o2");
            assert_eq!(background_promoted_as(id.clone(), Some("its own".into()), o2.clone()), Ok(false));
            assert!(!promoting(&id), "{tag}: undone by its own");
            gone_for_test(&id);
        }
    }

    /// A window settling what one gone before it was opening may say the row
    /// was not made while the core hands the helper over on an earlier word
    /// that it was: that word stands, and the helper stays held, no turn of
    /// its starting beside the chat it becomes; nor does the opening lapse
    /// then. One given back already is not given back twice.
    #[test]
    fn an_opening_being_handed_over_is_not_undone() {
        for (provider, tag) in [(Provider::Claude, "cl"), (Provider::Codex, "cx")] {
            let (parent, id) = (format!("hu-{tag}-parent"), format!("hu-{tag}-helper"));
            crate::agents::register(&parent, Provider::Claude, "C:\\p", "C:\\acc\\one", None, true, json!({}));
            crate::agents::register(&id, provider, "C:\\p", "C:\\acc\\one", Some(&parent), false, json!({ "background": true }));
            idle_for_test(&id, provider, 1, false);
            background_promote(id.clone()).unwrap();
            lock().entries.get_mut(&id).unwrap().handing = true;
            assert_eq!(background_promoted(id.clone(), Some("the window went away".into())), Ok(true));
            assert!(promoting(&id), "still held for the handover");
            // Nor does it lapse while handed over, however long that takes.
            let late = lock().entries[&id].promoting_at + std::time::Duration::from_millis(PROMOTE_TIMEOUT_MS);
            lapse_openings_matching(late, |candidate| candidate == id);
            assert!(promoting(&id), "not lapsed while handing");
            lock().entries.get_mut(&id).unwrap().handing = false;
            lapse_openings_matching(late, |candidate| candidate == id);
            assert!(!promoting(&id));
            assert_eq!(background_promoted(id.clone(), Some("the window went away".into())), Ok(false), "nothing to undo");
            gone_for_test(&id);
            crate::agents::forget(&id);
            crate::agents::forget(&parent);
        }
    }

    /// The window reads the core's rows (`agent://background`,
    /// `background_helpers`) into its own, and a chat's pane counts them.
    #[test]
    fn the_windows_helper_rows_read_the_cores() {
        let row = |id: &str, parent: &str, state: &'static str| Row {
            id: id.into(),
            parent: Some(parent.into()),
            name: id.into(),
            provider: Provider::Codex,
            state,
            ask: None,
            account: "one".into(),
            model: Some("m".into()),
            effort: "high".into(),
            started_ms: 1,
            turn_started_ms: Some(2),
            left_running: vec!["tail.exe (pid 1)".into()],
            promoting: false,
            last_activity_ms: Some(3),
            task: Some("fix it".into()),
            top: Some(parent.into()),
            watched_by: vec![],
        };
        let mut opening = row("h2", "chat-a", "question");
        (opening.promoting, opening.watched_by) = (true, vec!["chat-b".into()]);
        let json = serde_json::to_value(vec![row("h1", "chat-a", "working"), opening]).unwrap();
        let read: Vec<luna_window::dialogs::rows::Helper> = serde_json::from_value(json).unwrap();
        assert_eq!(
            (read[0].parent.as_deref(), read[0].state.as_str(), read[0].task.as_deref()),
            (Some("chat-a"), "working", Some("fix it"))
        );
        // Whose it is, and an opening under way, which a window settles as a core comes up.
        assert!(!read[0].promoting && read[1].promoting);
        assert_eq!((read[1].top.as_deref(), read[1].watched_by.as_slice()), (Some("chat-a"), ["chat-b".to_owned()].as_slice()));
        let under = luna_window::dialogs::rows::helpers_under(&read, "chat-a");
        use luna_window::dialogs::rows::HelperCounts;
        assert_eq!(HelperCounts::of(&under), HelperCounts { working: 1, waiting: 1 });
    }

    #[test]
    fn a_row_carries_its_task_and_last_activity() {
        let mut e = entry(Provider::Claude);
        e.observed.event_ms = 42;
        lock().entries.insert("row-task".into(), e);
        crate::agents::set_task_for_test("row-task", "Check the changelog");
        let row = background_helpers().into_iter().find(|r| r.id == "row-task").unwrap();
        assert_eq!(row.task.as_deref(), Some("Check the changelog"));
        assert_eq!(row.last_activity_ms, Some(42));
        let json = serde_json::to_value(&row).unwrap();
        assert_eq!(json["lastActivityMs"], 42);
        assert_eq!(json["task"], "Check the changelog");
        lock().entries.remove("row-task");
        crate::agents::forget("row-task");
    }

    #[test]
    fn a_job_left_running_reads_as_one_between_turns_only() {
        let mut e = entry(Provider::Claude);
        e.turns_ended = 1;
        e.left_running = true;
        lock().entries.insert("left-job".into(), e);
        let children_busy = || turn_state("left-job").unwrap().children_busy;
        assert!(children_busy(), "between turns, what its turn left is a job");
        lock().entries.get_mut("left-job").unwrap().run = Some(Run::claimed(Some(1), 0));
        assert!(!children_busy(), "in a turn it is simply working");
        lock().entries.remove("left-job");
    }
}
