//! What is done to a running session: a person's keys and Luna's text into
//! it, resizes, quitting it the way a person would before it is killed,
//! deleting a chat, and the sessions no chat claims any more.

use super::probe::{meta_from_disk, probe_of, Probe};
use super::screen::{draft_after, opens_editor, paste_lapsed, typed_by_person};
use super::start::claude_instructions_dir;
use super::{manager, now_ms, GuestUi, Input, PendingKeys, PtyManager, Session, READER_WAIT};
use crate::provider::Provider;
use portable_pty::PtySize;
use serde::Serialize;
#[cfg(windows)]
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Input for a session. `reply`: the terminal's own answer to the program's
/// query (its size, a color, the device's attributes), which the native
/// window's terminal sends itself: it goes straight to the PTY, neither held
/// with a person's keys nor counted as their typing (`typed_ago_ms`,
/// `has_draft`), which an OSC color reply would otherwise count as text. Only
/// a write that is one such answer whole (`terminal_reply`) is taken for one;
/// anything else so labeled takes the keys' path, held and counted as keys
/// are. The page never sends it: xterm.js's replies take the keys' path as
/// before.
#[cfg(test)]
pub fn write_session(id: String, data: String, reply: Option<bool>) -> Result<(), String> {
    write_for(id, data, reply, None, None)
}

pub(crate) fn write_for(id: String, data: String, reply: Option<bool>, generation: Option<u64>, undo: Option<bool>) -> Result<(), String> {
    let undo = undo == Some(true) && data.is_empty();
    let reply = reply == Some(true) && terminal_reply(&data);
    // A terminal query response is not a keystroke. A guest cannot send
    // input through a closing lease, even while another guest replies.
    #[cfg(target_os = "linux")]
    let _admitted = if !reply && crate::core_volume::root().is_some() {
        match crate::power::guest_input() {
            Ok(held) => Some(held),
            Err((canceled, committed)) => {
                crate::emit::to_ui(
                    "pty://input-refused",
                    serde_json::json!({"id":id,"powerCanceled":canceled,"powerCommitted":committed,"closing":true}),
                );
                return Err("Guest input refused during power closure.".into());
            }
        }
    } else {
        None
    };
    if !reply && (undo || typed_by_person(&data)) {
        crate::activity::touch();
    }
    let state = manager();
    let sessions = {
        let _time = crate::diagnostics::time("lock-wait", "pty-sessions");
        state.sessions.lock().unwrap_or_else(|e| e.into_inner())
    };
    let s = sessions.get(&id).ok_or("no such session")?;
    if generation.is_some_and(|g| g != s.generation || s.login_owner.is_some() || !s.alive.load(Ordering::SeqCst)) {
        return Err("The attachment destination chat ended.".into());
    }
    if reply {
        return s.input_tx.send(Input::Bytes(data.into_bytes()));
    }
    let mut held = {
        let _time = crate::diagnostics::time("lock-wait", "pty-held-keys");
        s.held_keys.lock().unwrap_or_else(|e| e.into_inner())
    };
    let keys = PendingKeys { data, undo };
    if let Some(held) = held.as_mut() {
        held.push(keys);
        return Ok(());
    }
    drop(held);
    take_keys(s, keys)
}

/// The longest terminal answer taken as one (`terminal_reply`): a color is 26
/// bytes, a size report 20 or so.
const REPLY_MAX: usize = 64;

/// Whether `data` is one answer a terminal makes to its program's query, whole,
/// and nothing else: what alacritty_terminal 0.26 answers (src/term/mod.rs),
/// the device's attributes (`CSI ? 6 c`, `CSI > 0 ; v ; 1 c`), its status and
/// the cursor's place (`CSI 0 n`, `CSI r ; c R`), a mode's state
/// (`CSI ? m ; s $ y`), the keyboard protocol's flags (`CSI ? f u`), the text
/// area's size (`CSI 4|8 ; h ; w t`), a color (`OSC 4|10..19 ; ... rgb:...`
/// ended by BEL or ST), and the focus coming and going (`CSI I`, `CSI O`);
/// and a DCS status answer (`DCS 0|1 $|+ r ... ST`); and the pane's own report
/// of a dark or light theme (`CSI ? 997 ; 1|2 n`). Keys never take these
/// shapes but for an F3 with modifiers, which shares the cursor's; a paste
/// is framed, or has no ESC.
pub(super) fn terminal_reply(data: &str) -> bool {
    if data.len() > REPLY_MAX {
        return false;
    }
    if let Some(csi) = data.strip_prefix("\x1b[") {
        if matches!(csi, "I" | "O") {
            return true;
        }
        let (prefix, rest) = match csi.as_bytes().first() {
            Some(c @ (b'?' | b'>')) => (Some(*c), &csi[1..]),
            _ => (None, csi),
        };
        let Some(last) = rest.bytes().last().filter(u8::is_ascii) else { return false };
        let body = &rest[..rest.len() - 1];
        let body = body.strip_suffix('$').filter(|_| last == b'y').unwrap_or(body);
        let params = !body.is_empty() && body.bytes().all(|c| c.is_ascii_digit() || c == b';');
        return params
            && matches!(
                (prefix, last),
                (Some(b'?' | b'>'), b'c') | (None | Some(b'?'), b'n' | b'y') | (None, b'R' | b't') | (Some(b'?'), b'u')
            );
    }
    if let Some(osc) = data.strip_prefix("\x1b]") {
        let Some(body) = osc.strip_suffix('\x07').or_else(|| osc.strip_suffix("\x1b\\")) else { return false };
        let (number, rest) = body.split_once(';').unwrap_or((body, ""));
        let colored = match number.parse::<u8>() {
            Ok(4) => rest.split_once(';').is_some_and(|(i, c)| i.bytes().all(|b| b.is_ascii_digit()) && c.starts_with("rgb:")),
            Ok(10..=19) => rest.starts_with("rgb:"),
            _ => false,
        };
        return colored && rest.bytes().all(|b| b.is_ascii_graphic());
    }
    if let Some(dcs) = data.strip_prefix("\x1bP") {
        let Some(body) = dcs.strip_suffix("\x1b\\") else { return false };
        let b = body.as_bytes();
        return b.len() >= 3
            && matches!(b[0], b'0' | b'1')
            && matches!(b[1], b'$' | b'+')
            && b[2] == b'r'
            && b.iter().all(|c| c.is_ascii_graphic());
    }
    false
}

/// A person's keys into the session, noted for `typed_ago_ms` and
/// `has_draft`.
fn take_keys(s: &Session, PendingKeys { data, undo }: PendingKeys) -> Result<(), String> {
    // Keys, not what the terminal reports by itself (focus, mouse), which
    // arrives as escape sequences on the same path.
    // A paste and Esc-led keys of a person's count too: before the CLI
    // repaints, its screen may still show the old empty placeholder.
    // A paste with no end marker by now is over (`paste_lapsed`): looked at
    // against the key before this one, then this one is stamped.
    let last = s.typed_ms.load(Ordering::Relaxed);
    let now = now_ms();
    s.draft.store(paste_lapsed(s.draft.load(Ordering::Relaxed), last, now), Ordering::Relaxed);
    if undo || typed_by_person(&data) {
        s.typed_ms.store(now, Ordering::Relaxed);
    }
    let draft = draft_after(s.draft.load(Ordering::Relaxed), &data);
    s.draft.store(draft, Ordering::Relaxed);
    if s.provider == Provider::Claude && data.contains('\x13') {
        s.stashing.store(true, Ordering::Relaxed);
    }
    let mut ctrl_x = s.ctrl_x.load(Ordering::Relaxed);
    if opens_editor(s.provider, &data, &mut ctrl_x) {
        s.editing.store(now, Ordering::Relaxed);
    }
    s.ctrl_x.store(ctrl_x, Ordering::Relaxed);
    // Queueing, so the command returns at once however busy the pty is.
    let key = crate::diagnostics::keys::take();
    if undo {
        return s.input_tx.send(Input::Undo(key));
    }
    let data = data.into_bytes();
    s.input_tx.send(match key {
        Some(key) => Input::Traced(data, key),
        None => Input::Bytes(data),
    })
}

/// Codex on Windows takes its text as key events (`as_key_events`), not as a
/// paste.
fn takes_keys(provider: Provider) -> bool {
    cfg!(windows) && provider == Provider::Codex
}

/// A person's keys held back from a session (`PtyManager::hold_keys`); they
/// go on when this is dropped.
pub struct KeyHold {
    id: String,
}

impl Drop for KeyHold {
    fn drop(&mut self) {
        // Under the session map, which every key takes on its way in: none
        // can overtake the ones held.
        let sessions = manager().sessions.lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = sessions.get(&self.id) else { return };
        let held = s.held_keys.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        for data in held {
            let _ = take_keys(s, data);
        }
    }
}

/// Queued behind the keystrokes that preceded it and applied on the writer
/// thread. A failure there is logged rather than returned: by the time it
/// happens the caller has moved on, and it never looked at the result anyway.
pub fn resize_session(
    id: String,
    cols: u16,
    rows: u16,
    pixel_width: Option<u16>,
    pixel_height: Option<u16>,
    reattach: Option<[u64; 2]>,
) -> Result<(), String> {
    let state = manager();
    let sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
    let s = sessions.get(&id).ok_or("no such session")?;
    // The grid's size in pixels, as TIOCSWINSZ carries it on Unix (ConPTY
    // takes the cells only): the native window sends it, the page does not.
    let (pixel_width, pixel_height) = (pixel_width.unwrap_or(0), pixel_height.unwrap_or(0));
    s.input_tx.send(Input::Resize(PtySize { rows, cols, pixel_width, pixel_height }))?;
    if let Some([_, end]) = reattach.filter(|[generation, _]| *generation == s.generation) {
        s.sent.lock().unwrap_or_else(|e| e.into_inner()).nudged(end);
    }
    Ok(())
}

/// How long `taskkill` gets to end a tree before it is given up on: a process
/// that will not die (one in a driver's wait) is left as it is rather than hold
/// up whoever stops it, a core's going and a window replacing a core among them
/// (corelink.rs `LINK_WAIT`, which counts this).
#[cfg(windows)]
const KILL_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

// The pty child is the CLI; everything it spawned (node, MCP servers, shells)
// is a grandchild and survives a plain kill. Sweep the tree first, then kill
// the child directly as a backstop.
pub(crate) fn kill_tree(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let killer = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Ok(mut killer) = killer {
            let deadline = std::time::Instant::now() + KILL_WAIT;
            loop {
                match killer.try_wait() {
                    Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(10)),
                    Ok(None) => {
                        crate::log::warn("pty", &format!("taskkill of pid {pid}'s tree was not through within {KILL_WAIT:?}; left to it"));
                        let _ = killer.kill();
                        let _ = killer.wait();
                        break;
                    }
                    _ => break,
                }
            }
        }
    }
    // No one call does it here: the CLIs start each tool command in a session of
    // its own, out of the CLI's group and with children of its own.
    #[cfg(unix)]
    crate::keeper::end_tree(pid, None);
    #[cfg(not(any(windows, unix)))]
    let _ = pid;
}

/// How long a session gets to leave on its own before it is taken down.
/// Neither CLI is out within two seconds of its second Ctrl+C: Claude Code
/// runs its exit hooks first — among them Luna's own SessionEnd hook, a post
/// with a 3 s timeout — and Codex shuts its MCP servers down. At 1.5 s every
/// deleted chat ended in the hard kill this is meant to avoid. The same for
/// every session at once: an update, Quit and shut-down-when-done.
pub const GRACE: std::time::Duration = std::time::Duration::from_secs(10);
/// How long Claude Code removing its worktree on its way out is given
/// (`Session::removing`): 2.1.332 gives the removal ten minutes before it
/// stops waiting for it, then runs its exit hooks. A removal cut short leaves
/// the tree half deleted, nested worktrees and all, which the hard kill at
/// `GRACE` did to a large one. Nothing kills it meanwhile (`see_removal_out`):
/// a core leaving waits this long for it (coreproc.rs `see_removals_out`),
/// and a window stopping that core waits with it (corelink.rs `stop_as`).
pub const REMOVAL_WAIT: std::time::Duration = std::time::Duration::from_secs(11 * 60);
/// Past its grace, a deleted chat's Claude Code is held off the kill for as
/// long as a git of its own has run within this (`ask_by_keys`): the commands
/// its look over the worktree runs come one after another, a moment apart.
const GIT_QUIET: std::time::Duration = std::time::Duration::from_secs(3);
/// How often a git is looked for while that hold lasts: a command shorter
/// than the Enters' gap (`EXIT_DIALOG_WAIT`) is seen all the same.
const GIT_SAMPLE: std::time::Duration = std::time::Duration::from_millis(200);
/// How long a Claude Code not yet saying it removes its worktree is given,
/// right before its kill, for the reader to read what it wrote last: the
/// line may be in the pipe still, written but not read.
const READ_SETTLE: std::time::Duration = std::time::Duration::from_millis(250);
/// Longer than any CLI waits to see whether an Esc starts an escape sequence.
const ESC_GAP: std::time::Duration = std::time::Duration::from_millis(300);
/// Ctrl+C is one keystroke to the CLI and two in a row mean quit; one write
/// carrying both lands in a single input tick, where the second cannot see
/// the state the first set. Space them the way a hand would.
const CTRL_C_GAP: std::time::Duration = std::time::Duration::from_millis(150);
/// How long the CLI gets after the Ctrl+Cs to be on its way out before an
/// exit dialog is assumed to be holding it, and between the Enters that
/// answer one.
const EXIT_DIALOG_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);
/// Ctrl+Break as one key event in the console's own encoding
/// (win32-input-mode: VK_CANCEL, its scan code, no character, down then up,
/// left Ctrl held). The pseudoconsole raises CTRL_BREAK_EVENT for it in every
/// process attached, whatever mode their input is in: Claude Code reads its
/// keys raw, where Ctrl+C is a key and no signal, but Ctrl+Break is always
/// one. Seen through ConPTY on Windows 11 24H2 (issue #137).
#[cfg(windows)]
const CTRL_BREAK: &[u8] = b"\x1b[3;70;0;1;8;1_\x1b[3;70;0;0;8;1_";
/// How many deleted chat ids a core keeps refusing to start (`delete`).
const DELETED_KEPT: usize = 4096;

/// Why a session is ended, which decides what its CLI may do on its way out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quit {
    /// The person is done with it: a chat deleted, the login window closed.
    /// The CLI leaves as it would at their hand, its own exit whole: Claude
    /// Code started with `--worktree` removes a worktree it finds clean, and
    /// is given the time to finish (`REMOVAL_WAIT`).
    Exit,
    /// Luna ends it and the chat goes on: Quit, an update, a core's restart,
    /// the PC going down, a launch an update's stop sealed off, an orphan's
    /// kill. Nothing of the chat's may go with it. Claude Code is ended by a
    /// signal, which runs its exit hooks, SessionEnd among them, and never
    /// its worktree's removal: that comes only with the exit its keys ask
    /// for (2.1.332). The chat resumes in the worktree at its next start.
    Stop,
}

/// How a CLI is asked to go.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    /// The keys a person would type: Esc, Ctrl+C until it goes, Enter on an
    /// exit dialog.
    Keys,
    /// A signal to end (`ask_by_signal`).
    Signal,
}

/// Claude Code stopped by Luna is signaled; anything else gets the keys.
/// Codex removes no worktree on its way out (0.172.0: its CLI keeps the
/// managed-worktree cleanup off, and removes one only on the person's Remove
/// in its worktree picker), so it keeps the exit the keys give it.
fn asked_by(provider: Provider, quit: Quit) -> Asked {
    match (provider, quit) {
        (Provider::Claude, Quit::Stop) => Asked::Signal,
        _ => Asked::Keys,
    }
}

/// Claude Code's way out without its exit dialog, its worktree removal with
/// it: Ctrl+Break into its console on Windows (`CTRL_BREAK`, SIGBREAK to it),
/// SIGTERM elsewhere. Either runs its shutdown, exit hooks and all
/// (2.1.332's `SIGBREAK` and `SIGTERM` handlers). Whether it was sent.
fn ask_by_signal(s: &Session) -> bool {
    #[cfg(windows)]
    let sent = s.input_tx.send(Input::Bytes(CTRL_BREAK.to_vec())).is_ok();
    // Under the child's lock, as the kill in `shut_down`: a process found
    // unreaped stays so, its pid its own, until the signal is sent.
    #[cfg(unix)]
    let sent = {
        let mut child = s.child.lock().unwrap_or_else(|e| e.into_inner());
        match (child.try_wait(), s.pid.and_then(|pid| libc::pid_t::try_from(pid).ok())) {
            // SAFETY: a plain signal to a child of ours not reaped yet.
            (Ok(None), Some(pid)) => unsafe { libc::kill(pid, libc::SIGTERM) == 0 },
            _ => false,
        }
    };
    #[cfg(not(any(windows, unix)))]
    let sent = {
        let _ = s;
        false
    };
    sent
}

/// Whether Claude Code has said it is removing its worktree, latched by the
/// reader as the line came (`Session::removing`, removal.rs).
fn removing(s: &Session) -> bool {
    s.provider == Provider::Claude && s.removing.load(Ordering::SeqCst)
}

/// Whether a git runs under the session's CLI now. Claude Code looks its
/// worktree over with git before it asks to keep or remove it, and removes it
/// with git: a deleted chat's Claude Code past its grace with one running is
/// still at its worktree, whatever its output says, or a version words it.
fn git_under(s: &Session) -> bool {
    let job = {
        let mut child = s.child.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(child.try_wait(), Ok(None)) {
            return false;
        }
        child.job()
    };
    crate::procs::listed(job.as_deref(), s.pid).is_some_and(|all| all.iter().any(|(_, name)| is_git(name)))
}

fn is_git(name: &str) -> bool {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    file.eq_ignore_ascii_case("git") || file.eq_ignore_ascii_case("git.exe")
}

/// How `shut_down` left its session.
#[must_use]
enum Left {
    /// Gone: it quit, or it was killed with its tree.
    Gone,
    /// Claude Code is removing its worktree (`removing`), and nothing has
    /// ended it: it is for `see_removal_out` to let finish. Boxed: a
    /// session is large and `Gone` holds nothing.
    Removing(Box<Session>),
}

/// Asks the CLI to quit, and kills it only if it does not.
///
/// `taskkill /F` ends the process without its exit hooks, and the CLI keeps
/// state that only those hooks clean up. A fullscreen launch records itself as
/// pending until it has been healthy for ten seconds; a launch that dies with
/// the record still there costs the next launch on that account its fullscreen
/// renderer ("didn't finish starting last time"), and two of them turn the
/// renderer off. Deleting a chat you had just made, or closing the login
/// window, did exactly that. So first the CLI is asked (`asked_by`) — the
/// keystrokes a user would type, Ctrl+C and again when it asks, or for Claude
/// Code stopped by Luna a signal — and the hard kill only for a process that
/// is past listening. Codex reads Ctrl+C the same way: interrupt, then quit.
///
/// The keys are Claude Code's own exit, which in a `--worktree` session
/// removes a worktree git sees as clean without asking, its gitignored
/// content with it: nested worktrees under `.claude/worktrees/`, their
/// uncommitted files and all. Luna's Quit, an update or a core's restart did
/// that to every worktree chat it stopped, and killed the removal half done
/// when it outlasted `grace`. A stop now signals it instead. A removal under
/// way, the delete's or the person's own (`/exit`), is never cut: it is not
/// asked again (Ctrl+Break, SIGTERM or SIGHUP stops Claude Code waiting for
/// it), and it is looked for again right before the kill, which it is spared
/// (`Left::Removing`).
///
/// Blocks for up to `grace`, longer only while a deleted chat's Claude Code
/// still runs git (`ask_by_keys`): callers run it off the main thread.
fn shut_down(s: Session, grace: std::time::Duration, quit: Quit) -> Left {
    // A guest login must not stay usable through a grace period after
    // its window goes away. It has no chat or worktree to preserve.
    if s.login_owner.is_some() {
        take_down(&s);
        return Left::Gone;
    }
    let exited = || s.child.lock().unwrap_or_else(|e| e.into_inner()).try_wait().map(|status| status.is_some()).unwrap_or(true);
    let began = std::time::Instant::now();
    let deadline = began + grace;
    let wait = |until: std::time::Instant| {
        while !exited() && !removing(&s) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    };
    if removing(&s) {
        crate::log::info("pty", &format!("pid {:?} was removing its worktree already; not asked to quit", s.pid));
    } else {
        match asked_by(s.provider, quit) {
            Asked::Signal => {
                if ask_by_signal(&s) {
                    wait(deadline);
                }
            }
            Asked::Keys => ask_by_keys(&s, quit, began, deadline, &exited, &wait, &|| git_under(&s)),
        }
    }
    // Right before the kill: the line may have come since the last look, or
    // be in the pipe still, which the reader is given a moment to read.
    if s.provider == Provider::Claude && !exited() && !removing(&s) {
        wait(std::time::Instant::now() + READ_SETTLE);
    }
    if !exited() && removing(&s) {
        return Left::Removing(Box::new(s));
    }
    if !exited() {
        crate::log::warn("pty", &format!("pid {:?} did not quit when asked within {grace:?}; killing it", s.pid));
    }
    take_down(&s);
    Left::Gone
}

/// What follows a CLI's end, or ends it: its own children (shells, MCP
/// servers), which do not follow it out, and it with them where it still runs.
fn take_down(s: &Session) {
    s.child.lock().unwrap_or_else(|e| e.into_inner()).end();
    end_leftovers(s);
}

/// The keys a person would type to quit (`Asked::Keys`), up to `deadline`.
/// A deleted chat's Claude Code (`Quit::Exit`) is given longer while a git of
/// its own runs (`git`: `git_under`; `GIT_QUIET`), looked for every
/// `GIT_SAMPLE` meanwhile, `REMOVAL_WAIT` at most: its look over a large
/// worktree can outlast the grace, and its removal comes after it.
fn ask_by_keys(
    s: &Session,
    quit: Quit,
    began: std::time::Instant,
    deadline: std::time::Instant,
    exited: &dyn Fn() -> bool,
    wait: &dyn Fn(std::time::Instant),
    git: &dyn Fn() -> bool,
) {
    // A modal question — Claude Code's "wait for the limit to reset?", a
    // picker — ignores Ctrl+C and answers Esc, and sat out the whole grace
    // into the hard kill. Esc first, then a pause long enough that the CLI
    // does not read it and the Ctrl+C after as one Alt+Ctrl+C.
    if s.input_tx.send(Input::Bytes(vec![0x1b])).is_ok() {
        std::thread::sleep(ESC_GAP);
    }
    // A turn in flight takes one Ctrl+C to interrupt before the next two ask
    // for and confirm the exit. One that lands while Claude Code removes its
    // worktree is only a key to it: the removal goes on (2.1.332).
    for _ in 0..3 {
        if exited() || removing(s) || s.input_tx.send(Input::Bytes(b"\x03".to_vec())).is_err() {
            break;
        }
        std::thread::sleep(CTRL_C_GAP);
    }
    // Claude Code in a worktree answers the quit with "Exiting worktree
    // session — keep or remove?" where the worktree has changes or commits,
    // which Ctrl+C does not dismiss: every deleted worktree chat sat out the
    // whole grace and then took the hard kill. Enter takes the focused
    // default, Keep — what the person gets by pressing Enter themselves. The
    // Ctrl+Cs have already cleared the prompt, so an Enter that finds no
    // dialog submits nothing. Again until the CLI is gone: the dialog comes
    // up only once Claude Code has looked the worktree over, its submodules
    // with up to 5 s of their own, and in a large repository one Enter could
    // come before it and leave it to the hard kill. A clean worktree is
    // removed with no dialog; once Claude Code says so, it is left to finish.
    let held = quit == Quit::Exit && s.provider == Provider::Claude;
    let mut git_seen: Option<std::time::Instant> = None;
    let mut entered = std::time::Instant::now();
    loop {
        let now = std::time::Instant::now();
        // Past the grace, in short steps: a git is looked for at each, not
        // only at each Enter, so one run between two Enters still holds.
        wait(if now < deadline { (now + EXIT_DIALOG_WAIT).min(deadline) } else { now + GIT_SAMPLE });
        if exited() || removing(s) {
            break;
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            let first = git_seen.is_none();
            if !held_off(held, began.elapsed(), git, &mut git_seen, now) {
                break;
            }
            if first {
                crate::log::info("pty", &format!("pid {:?} still runs git past its grace; not killed while it does", s.pid));
            }
            if now.duration_since(entered) < EXIT_DIALOG_WAIT {
                continue;
            }
        }
        let _ = s.input_tx.send(Input::Bytes(b"\r".to_vec()));
        entered = now;
    }
}

/// Past its grace, whether a CLI asked by its keys is held off the kill a
/// while longer: only a deleted chat's Claude Code (`held`), within
/// `REMOVAL_WAIT` of the keys (`elapsed`), and only while a git of its own
/// (`git`, asked now) was last seen within `GIT_QUIET` (`git_seen`, kept
/// between looks).
fn held_off(
    held: bool,
    elapsed: std::time::Duration,
    git: impl FnOnce() -> bool,
    git_seen: &mut Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    if !held || elapsed >= REMOVAL_WAIT {
        return false;
    }
    if git() {
        *git_seen = Some(now);
    }
    git_seen.is_some_and(|seen| now.duration_since(seen) < GIT_QUIET)
}

/// Lets Claude Code finish removing its worktree (`Left::Removing`) on a
/// thread of its own, then `then` with its exit code. Listed as removing
/// meanwhile, in the entry that has counted it since it left the map
/// (`counted`): the window shows the chat's worktree being removed, a core
/// leaving waits for it, an update's stop refuses.
///
/// Never killed. At `REMOVAL_WAIT`, past 2.1.332's own ten minutes for the
/// removal, it is said in the log and left to run, still listed: a core
/// leaving later waits for it again, up to `REMOVAL_WAIT` of its own
/// (coreproc.rs `see_removals_out`), and says so if it leaves it running.
/// Its terminal is held until it exits, or until the core goes, which closes
/// it (Claude Code takes that as SIGHUP). A chat's process is in no job tied
/// to the core (procs/), so nothing else ends it.
fn see_removal_out(id: &str, s: Session, counted: Outside, then: Box<dyn FnOnce(Option<u32>) + Send>) {
    see_removal_out_within(id, s, counted, then, REMOVAL_WAIT);
}

/// `see_removal_out`, said in the log as overdue past `within`.
fn see_removal_out_within(id: &str, s: Session, counted: Outside, then: Box<dyn FnOnce(Option<u32>) + Send>, within: std::time::Duration) {
    counted.removing();
    let who = crate::agents::label(id);
    crate::log::info("pty", &format!("{who}: pid {:?} is removing its worktree; let finish, waited for up to {within:?}", s.pid));
    std::thread::spawn(move || {
        let began = std::time::Instant::now();
        let code = |s: &Session| s.child.lock().unwrap_or_else(|e| e.into_inner()).try_wait().map(|status| status.map(|st| st.exit_code()));
        let gone = |s: &Session| !matches!(code(s), Ok(None));
        while !gone(&s) && began.elapsed() < within {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if !gone(&s) {
            crate::log::warn(
                "pty",
                &format!("{who}: pid {:?} still removing its worktree after {within:?}; left running, still waited for", s.pid),
            );
            while !gone(&s) {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
        let exit = code(&s).ok().flatten();
        crate::log::info("pty", &format!("{who}: through removing its worktree, code {exit:?}"));
        take_down(&s);
        // Its pseudoconsole closed, as `shut_down` returning closes it, so
        // the reader that `then` may wait for is through.
        drop(s);
        then(exit);
        drop(counted);
    });
}

/// What the tree kill cannot reach goes too: a process whose parent left
/// first is in the session's job but under nobody.
pub(super) fn end_leftovers(s: &Session) {
    let mut child = s.child.lock().unwrap_or_else(|e| e.into_inner());
    if !matches!(child.try_wait(), Ok(None)) {
        // A confirmed exit has already applied the chat's cleanup policy.
        // An uncertain exit gives us no reason to run another sweep.
        return;
    }
    if let Some(job) = child.job() {
        let ended = crate::procs::end_leftovers(&job, s.pid);
        if !ended.is_empty() {
            crate::log::info("pty", &format!("pid {:?}: ended what it left running: {}", s.pid, ended.join(", ")));
        }
    }
}

/// A session out of the map, counted (`PtyManager::outside`) from before it
/// left it until this is dropped: once its CLI is gone and what follows its
/// end has run. Made only with the map's lock held (`take_out`,
/// `take_out_of`), or for a session never put in it (`register`).
pub(super) struct Outside {
    generation: u64,
}

impl Outside {
    /// Counts a session that is in no map (a launch sealed off by an
    /// update's stop before it registered).
    fn of(id: &str, generation: u64) -> Self {
        let name = crate::agents::chat_name(id);
        let away = super::Away { id: id.to_string(), name, removing: false };
        manager().outside.lock().unwrap_or_else(|e| e.into_inner()).insert(generation, away);
        Outside { generation }
    }

    /// Its Claude Code is removing its worktree: listed as such from here,
    /// in the same entry, so it is counted throughout.
    fn removing(&self) {
        let pm = manager();
        if let Some(away) = pm.outside.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&self.generation) {
            away.removing = true;
        }
        pm.publish_removals();
    }
}

impl Drop for Outside {
    fn drop(&mut self) {
        let pm = manager();
        let away = pm.outside.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.generation);
        if away.is_some_and(|a| a.removing) {
            pm.publish_removals();
        }
    }
}

impl PtyManager {
    /// Takes the session of `id` out of the map, counted as out of it
    /// (`Outside`) under the same two locks, `outside`'s first, as
    /// `pending` reads them: there is no moment it is in neither.
    fn take_out(&self, id: &str) -> Option<(Session, Outside)> {
        let name = crate::agents::chat_name(id);
        let mut outside = self.outside.lock().unwrap_or_else(|e| e.into_inner());
        let s = self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(id)?;
        let generation = s.generation;
        outside.insert(generation, super::Away { id: id.to_string(), name, removing: false });
        Some((s, Outside { generation }))
    }

    /// `take_out` for every live session `of` picks.
    fn take_out_of(&self, of: &dyn Fn(&str) -> bool) -> Vec<(String, Session, Outside)> {
        let ids: Vec<String> = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            sessions.iter().filter(|(id, s)| of(id) && s.alive.load(Ordering::SeqCst)).map(|(id, _)| id.clone()).collect()
        };
        // Named before the locks: the agents' registry has its own.
        let names: Vec<(String, Option<String>)> = ids
            .into_iter()
            .map(|id| {
                let name = crate::agents::chat_name(&id);
                (id, name)
            })
            .collect();
        let mut outside = self.outside.lock().unwrap_or_else(|e| e.into_inner());
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let mut taken = Vec::new();
        for (id, name) in names {
            // One that ended or was taken since the look stays as it is.
            if !sessions.get(&id).is_some_and(|s| s.alive.load(Ordering::SeqCst)) {
                continue;
            }
            let Some(s) = sessions.remove(&id) else { continue };
            outside.insert(s.generation, super::Away { id: id.clone(), name, removing: false });
            let counted = Outside { generation: s.generation };
            taken.push((id, s, counted));
        }
        taken
    }
}

impl PtyManager {
    /// Takes the session out of the map first and shuts it down after: the
    /// shutdown waits on the process, and waiting under the map would put
    /// every other chat's keystrokes behind it. Then waits for its reader to
    /// have said it exited (`ReaderEnd`), says it where the reader did not,
    /// and runs `then`; `then` alone where no session runs. Called under the
    /// chat's spawn gate, held throughout: a spawn of the chat still in flight
    /// (a helper deleted the moment it was made) is waited out, as a session
    /// removed before that spawn put its process in the map would run on with
    /// no chat to reach it from; and a start after it waits until the old
    /// session's exit is said, which said after the start would name the new
    /// session. `quit`: what its CLI may do on its way out (`Quit`).
    ///
    /// Blocks for up to `GRACE` (longer while a deleted chat's Claude Code
    /// runs git, `ask_by_keys`) and `READER_WAIT`, except where Claude Code
    /// is removing its worktree: that is let finish on a thread of its own,
    /// the rest and `then` after it (`see_removal_out`), and this returns
    /// true at once.
    fn take_and_quit(&self, id: &str, quit: Quit, then: impl FnOnce() + Send + 'static) -> bool {
        // Counted out of the map from the moment it leaves it, whatever ends
        // it (`Outside`): a core leaving, or an update's stop, waits for it.
        let Some((s, counted)) = self.take_out(id) else {
            then();
            return false;
        };
        // Its exit is Luna's doing, not its CLI version's.
        crate::cli::session_stopped(id);
        let (end, child, generation) = (Arc::clone(&s.reader_end), Arc::clone(&s.child), s.generation);
        let ended = {
            let id = id.to_string();
            move || {
                if !end.wait(READER_WAIT) {
                    let who = crate::agents::label(&id);
                    crate::log::warn(
                        "pty",
                        &format!("{who}'s reader was not through {READER_WAIT:?} after its end; its exit is said for it"),
                    );
                }
                // One already saying it is through by the time this returns, and
                // none says it after: a delete's cleanup and a kill's start that
                // follows come after the exit. One not said yet is said here.
                let code = child.lock().unwrap_or_else(|e| e.into_inner()).try_wait().ok().flatten().map(|status| status.exit_code());
                manager().retire(&id, generation, code);
                then();
            }
        };
        match shut_down(s, GRACE, quit) {
            Left::Gone => {
                ended();
                drop(counted);
                false
            }
            Left::Removing(s) => {
                see_removal_out(id, *s, counted, Box::new(move |_| ended()));
                true
            }
        }
    }
}

/// Asks every session to quit, each stopped as Quit stops it (`Quit::Stop`:
/// Claude Code by a signal, its worktree kept), before an update: the
/// installer ends the process, and a CLI given its exit hooks leaves a whole
/// transcript where one killed mid-write would not. Refused while Claude Code
/// removes a chat's worktree, or a deleted chat's CLI is still asked to quit
/// (`update_stop`): the install would end it half done. A background helper's
/// turn is stopped too, and what helpers' turns left running is ended
/// (`background::stop_for_update`): a turn would count as a session and keep
/// the old core from being replaced, the parent chats having just been
/// stopped, and what was left would go only with that core. Returns how many it stopped. The chats' ties stay frozen, and the start gate
/// closed (`crate::starts`), until the update is called off
/// (`update_called_off`, a panic in the stop, `agents::window_came`) or the
/// updated window replaces this core (`agents::freeze_for_update`). `asker`:
/// the window process it was asked on (coreproc.rs `requests`). Refused once
/// the core is stopping (`agents::admit_shutdown`).
///
/// `confirmed`: the sessions the person agreed to stop, by id (the window's
/// update panel counted them off this core's board): none where it said the
/// sessions keep running or none runs. One started since, by a launch let in
/// before the gate closed or a helper's turn claimed by then, is not among
/// them, and the stop is refused with `UNCONFIRMED` before it stops anything
/// (`stopped_for_update`). `call_offs`: the update's call offs counted as
/// the request was read (`agents::freeze_for_update`): one read after
/// it but run first refuses it.
pub async fn stop_all_sessions(asker: Option<crate::agents::Window>, confirmed: Vec<String>, call_offs: u64) -> Result<usize, String> {
    crate::runtime::spawn_blocking(move || {
        // What a chat was doing is written down before quitting changes it.
        crate::background::save();
        let look = || {
            let helpers = crate::background::running_for_update();
            let mut ids = manager().live_ids();
            ids.extend(helpers.iter().map(|(id, _)| id.clone()));
            (ids, helpers)
        };
        let pending = || manager().pending();
        update_stop(asker, call_offs, LAUNCH_WAIT, &confirmed, &pending, look, |helpers| {
            manager().shut_down_all(GRACE) + crate::background::stop_for_update(&helpers)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `stopped_for_update`, between two looks at what is out of the map
/// (`pending`: `PtyManager::pending`; `pending_refusal`). Before it, while a chat's Claude Code removes its
/// worktree, or a session taken out is still being asked to quit (a delete,
/// whose Claude Code may yet begin a removal), the stop is refused before
/// anything is stopped or frozen. After it, where one is (a removal the
/// person began with `/exit` as the stop ran, let finish by it; a delete
/// begun meanwhile), the update is called off rather than install over it.
fn update_stop<S>(
    asker: Option<crate::agents::Window>,
    call_offs: u64,
    launch_wait: std::time::Duration,
    confirmed: &[String],
    pending: &dyn Fn() -> Vec<super::Pending>,
    look: impl FnOnce() -> (Vec<String>, S),
    stop: impl FnOnce(S) -> usize,
) -> Result<usize, String> {
    if let Some(why) = pending_refusal(pending()) {
        return Err(why("the sessions' stop is refused"));
    }
    let stopped = stopped_for_update(asker, call_offs, launch_wait, confirmed, look, stop)?;
    if let Some(why) = pending_refusal(pending()) {
        let why = why("called off after the sessions' stop");
        update_called_off();
        return Err(why);
    }
    Ok(stopped)
}

/// What an update's stop is refused with while anything is out of the map
/// and not through (`pending`, `PtyManager::pending`), naming the chats:
/// Claude Code removing a worktree, or a session still being asked to quit.
/// The window shows it, beside the notice of a removal; given what came of it,
/// it goes to the log too, there by the names the log may have (`agents::label`).
fn pending_refusal(pending: Vec<super::Pending>) -> Option<impl FnOnce(&str) -> String> {
    if pending.is_empty() {
        return None;
    }
    let refusal = |name: &dyn Fn(&super::Pending) -> String| {
        let names = |removing: bool| {
            let mut out: Vec<String> = pending.iter().filter(|p| p.removing == removing).map(name).collect();
            out.sort();
            out.dedup();
            out
        };
        let (removing, asked) = (names(true), names(false));
        let mut why = Vec::new();
        if !removing.is_empty() {
            why.push(format!("Claude Code to finish removing the worktree of {}", removing.join(", ")));
        }
        if !asked.is_empty() {
            why.push(format!("{} to finish quitting, which may remove a worktree", asked.join(", ")));
        }
        format!("the update waits for {}: install it once that is done", why.join(", and for "))
    };
    let logged = refusal(&|p| crate::agents::label(&p.id));
    let told =
        refusal(&|p| p.name.clone().or_else(|| crate::agents::chat_name(&p.id)).map_or_else(|| p.id.clone(), |n| format!("\"{n}\"")));
    Some(move |outcome: &str| {
        crate::log::warn("update", &format!("{outcome}: {logged}"));
        told
    })
}

/// What an update's stop is refused with where it would stop a session the
/// person did not agree to stop (`stop_all_sessions`): the window calls the
/// update off and draws its panel again, for what runs now.
pub const UNCONFIRMED: &str =
    "a session runs that the update's confirmation did not count among those it stops, so none is stopped: look again before installing";

/// How long an update's stop waits for the pane launches under way to
/// register (`starts::seal`): a launch takes a second or two, its CLI's start
/// not waited for.
const LAUNCH_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// `stop` run with the chats' ties frozen, and the start gate closed, for an
/// update, neither to lift until it has returned (`agents::freeze_for_update`).
/// Nothing is stopped where the freeze is refused: the core is leaving, or
/// the update was called off after the stop was asked (`call_offs`,
/// `agents::freeze_for_update`). With the gate closed, the pane
/// launches under way are waited for up to `launch_wait` and sealed off
/// (`starts::seal`); then `look` lists, by id, every session the stop can
/// end, a helper's turn claimed before the gate closed among them, with what
/// `stop` is held to (the helpers' turns by claim, `background::stop_for_update`).
/// Where a launch is still under way when the wait is up (its CLI started,
/// about to register as a session nobody was asked about), or a session
/// listed is not in `confirmed`, nothing is stopped: the update is called
/// off, the gate opened again and the freeze lifted as this returns, and the
/// stop is refused with `UNCONFIRMED`; the late launch registers as it would
/// have.
fn stopped_for_update<S>(
    asker: Option<crate::agents::Window>,
    call_offs: u64,
    launch_wait: std::time::Duration,
    confirmed: &[String],
    look: impl FnOnce() -> (Vec<String>, S),
    stop: impl FnOnce(S) -> usize,
) -> Result<usize, String> {
    let stopping = crate::agents::freeze_for_update(asker, call_offs)?;
    if let Err(late) = crate::starts::seal(launch_wait) {
        crate::log::warn("update", &format!("the sessions' stop is refused: {late} pane launch(es) not registered in time"));
        stopping.call_off();
        return Err(UNCONFIRMED.to_owned());
    }
    let (running, seen) = look();
    let unconfirmed: Vec<String> = running.into_iter().filter(|id| !confirmed.contains(id)).collect();
    if !unconfirmed.is_empty() {
        let who: Vec<String> = unconfirmed.iter().map(|id| crate::agents::label(id)).collect();
        crate::log::warn("update", &format!("the sessions' stop is refused: {} not confirmed for it", who.join(", ")));
        stopping.call_off();
        return Err(UNCONFIRMED.to_owned());
    }
    Ok(stop(seen))
}

/// The update the sessions were stopped for is not being installed (its
/// install failed): the core goes on, and the chats' ties are saved again,
/// at once or once the sessions are no longer being stopped for it
/// (`agents::call_off_update`).
pub fn update_called_off() {
    crate::agents::call_off_update();
}

impl GuestUi {
    /// Mark pending launches first. Registration checks the flag after
    /// insertion, so either the scan finds the login or its launcher
    /// ends it under the same spawn gate.
    pub(crate) fn disconnect(&self) {
        self.0.store(true, Ordering::Release);
        let state = manager();
        let ids = {
            let sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
            sessions.iter().filter(|(_, s)| s.login_owner.as_ref() == Some(self)).map(|(id, _)| id.clone()).collect::<Vec<_>>()
        };
        for id in ids {
            let gate = state.gate(&id);
            let _quitting = gate.lock().unwrap_or_else(|e| e.into_inner());
            state.end_login(&id, Some(self));
        }
    }
}

impl PtyManager {
    /// The caller holds the spawn gate. A different UI may already have
    /// started a fresh login for this same account.
    pub(super) fn end_login(&self, id: &str, owner: Option<&GuestUi>) {
        let ours = self.sessions.lock().unwrap_or_else(|e| e.into_inner()).get(id).is_some_and(|s| s.login_owner.as_ref() == owner);
        if ours {
            self.take_and_quit(id, Quit::Exit, || {});
        }
    }
}

/// Ends a session, under its spawn gate (`take_and_quit`), on a thread for
/// blocking work: the login window's, closed (accounts/login.rs). Its CLI
/// leaves on the keys as at the person's hand (`Quit::Exit`), the way a sign-in
/// just started is let finish its start: no chat, and no worktree, is behind it.
pub async fn kill_session(owner: Option<GuestUi>, id: String) -> Result<(), String> {
    crate::runtime::spawn_blocking(move || {
        let state = manager();
        let gate = state.gate(&id);
        let _quitting = gate.lock().unwrap_or_else(|e| e.into_inner());
        state.end_login(&id, owner.as_ref());
    })
    .await
    .map_err(|e| e.to_string())
}

/// What the orphan line's kill and adopt are refused with where the session
/// under the id is not the one the line showed: another start of it, by this
/// core or by one that replaced it (`Start`).
pub const NOT_THE_ORPHAN: &str = "that session is no longer the one shown";

/// The orphan line's kill (`orphan_sessions`): ends the session under `id`
/// only while it is the very start the line showed (`Start`: its generation
/// in this core, by this core's mark), checked under the spawn gate, which a
/// start of the id waits on, so no other process can take the id between the
/// check and the kill. One gone already is nothing to kill; another start of
/// the id, or a start another core gave, is left running and refused with
/// `NOT_THE_ORPHAN`. Not refused for a helper's id as `delete_session` is: it
/// ends that start's process alone and forgets no registry entry or token.
/// Nor its worktree: it is stopped (`Quit::Stop`), not deleted, and a chat
/// adopting its transcript later resumes in it.
pub async fn kill_orphan(id: String, start: super::Start) -> Result<(), String> {
    crate::runtime::spawn_blocking(move || {
        let state = manager();
        let gate = state.gate(&id);
        let _quitting = gate.lock().unwrap_or_else(|e| e.into_inner());
        let running = state.sessions.lock().unwrap_or_else(|e| e.into_inner()).get(&id).map(|s| s.generation);
        match running {
            None if start.core == super::core_nonce() => Ok(()),
            Some(g) if start.is(g) => {
                state.take_and_quit(&id, Quit::Stop, || {});
                Ok(())
            }
            _ => Err(NOT_THE_ORPHAN.to_owned()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Whether the session the orphan line showed (`id` at `start`) still runs:
/// asked before Adopt lists a chat for it, whose pane then attaches to that
/// start alone (`spawn`'s `expect`).
pub fn orphan_live(id: String, start: super::Start) -> bool {
    let sessions = manager().sessions.lock().unwrap_or_else(|e| e.into_inner());
    sessions.get(&id).is_some_and(|s| start.is(s.generation) && s.alive.load(Ordering::SeqCst))
}

fn refuse_a_helper(id: &str) -> Result<(), String> {
    if crate::background::has(id) {
        // The window shows this refusal in the delete dialog.
        return Err(format!(
            "{id} {}; it can be deleted once it has opened or is back with its agent",
            luna_window::dialogs::rows::HELD_AS_HELPER
        ));
    }
    Ok(())
}

/// What a chat's delete answers: whether its Claude Code is still removing
/// its worktree, the rest of the delete to follow (`PtyManager::delete`).
/// The window lets the dialog go either way, and shows the removal while it
/// runs (`REMOVING_EVENT`).
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Deleted {
    removing: bool,
}

/// Tears a chat down in one shot: kill its session and remove its attachments.
/// A worktree it ran in is its CLI's to keep or remove on its way out, as at
/// the person's own exit (`Quit::Exit`): Luna removes none.
// Async: the session quits in up to `GRACE`, longer while a deleted Claude
// Code still runs git past it (`ask_by_keys`, up to `REMOVAL_WAIT`), and on
// the main thread every keystroke in every other chat would wait behind it.
// A removal it begins does not hold the answer: that is let finish on a
// thread of its own (`see_removal_out`), the answer saying so.
pub async fn delete_session(id: String) -> Result<Deleted, String> {
    // A helper's id, still the core's to hand over or give back: deleting it as
    // a chat would forget its registry entry and token and leave the helper
    // (a window whose row of an opening showed before its first list of
    // helpers came). The person deletes a helper as a helper.
    refuse_a_helper(&id)?;
    // On a thread for blocking work: the delete holds the chat's gate while
    // the session quits (`delete`).
    let removing = crate::runtime::spawn_blocking(move || manager().delete(&id)).await.map_err(|e| e.to_string())?;
    Ok(Deleted { removing })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrphanSession {
    /// The chat id the session was spawned under. Re-creating a chat row with
    /// this exact id is what reattaches it, scrollback included.
    pub id: String,
    /// Which start of the id it is (`Start`): what the line's kill and adopt
    /// are held to (`kill_orphan`, `orphan_live`, the adopted pane's ensure).
    pub start: super::Start,
    pub provider: Provider,
    pub pid: Option<u32>,
    /// Where it runs: its CLI's own word where it has one, a worktree the
    /// CLI made for it included; else the folder it was started in.
    pub cwd: String,
    pub account_path: String,
    pub title: Option<String>,
    pub status: Option<String>,
    /// The CLI's own session, for the adopted chat to resume should its
    /// process exit.
    pub session_id: Option<String>,
    /// What it was started with, where the agents' registry knows it.
    pub modes: Option<OrphanModes>,
}

/// What an orphan was started with, in its CLI's words, None for a setting
/// nobody named (the registry's settings, agents/registry.rs `Known::settings`), and whether it
/// was given Luna's tools: what an adopted chat keeps, should its CLI start
/// again.
#[derive(Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanModes {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    pub approval: Option<String>,
    pub approvals_reviewer: Option<String>,
    pub sandbox: Option<String>,
    pub network_enabled: bool,
    pub read_only: bool,
    pub agent: Option<String>,
    pub tools: bool,
}

fn modes_of(id: &str) -> Option<OrphanModes> {
    if !crate::agents::is_known(id) {
        return None;
    }
    let s = crate::agents::settings_of(id);
    let text = |key: &str| s.get(key).and_then(serde_json::Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned);
    Some(OrphanModes {
        model: text("model"),
        effort: text("effort"),
        permission_mode: text("permissionMode"),
        approval: text("approval"),
        approvals_reviewer: text("approvalsReviewer"),
        sandbox: text("sandbox"),
        network_enabled: s.get("networkEnabled").and_then(serde_json::Value::as_bool).unwrap_or(false),
        read_only: s.get("readOnly").and_then(serde_json::Value::as_bool).unwrap_or(false),
        agent: text("agent"),
        tools: crate::agents::has_tools(id),
    })
}

/// An orphan as the line is told of it: the session's probe and start, with
/// what its CLI left on disk (`meta`), read in the folder it runs in now.
fn orphan_of(p: Probe, generation: u64, meta: Option<super::SessionMeta>, modes: Option<OrphanModes>) -> OrphanSession {
    let cwd = meta.as_ref().and_then(|m| m.cwd.clone()).filter(|c| !c.is_empty()).unwrap_or(p.cwd);
    OrphanSession {
        id: p.id,
        start: super::Start { generation, core: super::core_nonce().to_owned() },
        provider: p.provider,
        pid: p.pid,
        cwd,
        account_path: p.account_path,
        title: meta.as_ref().and_then(|m| m.title.clone().or_else(|| m.first_prompt.clone()).or_else(|| m.name.clone())),
        status: meta.as_ref().and_then(|m| m.status.clone()),
        session_id: meta.and_then(|m| m.session_id),
        modes,
    }
}

/// Sessions this app is still running that no chat claims any more.
///
/// A chat row can go missing while its session keeps working — dropped by a
/// half-written state restore, say — and there is then no
/// way to reach the session from the UI at all: it holds an account's tokens
/// and answers to nobody. The frontend passes the chat ids it knows, and
/// anything alive outside that set comes back here.
///
/// Only this app's own ptys are considered. Claude Code registers its
/// subagents and shells in the same account registry, so walking that instead
/// would report every busy chat's children as orphans. A sign-in, which runs
/// in the account folder itself (`same_dir`, as its start tells one), is the
/// accounts window's and no chat's: it is left out, so no chat adopts it and
/// no Kill all ends it.
pub async fn orphan_sessions(known: Vec<String>) -> Result<Vec<OrphanSession>, String> {
    let state = manager();
    let candidates: Vec<(Probe, u64)> = {
        let sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions
            .iter()
            .filter(|(id, s)| !known.contains(id) && s.alive.load(Ordering::SeqCst) && !super::same_dir(&s.cwd, &s.account_path))
            .map(|(id, s)| (probe_of(id, s), s.generation))
            .collect()
    };
    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    // Naming one means reading the head of its transcript, so do it on a
    // thread for blocking work.
    crate::runtime::spawn_blocking(move || {
        candidates
            .into_iter()
            .map(|(p, generation)| {
                let (meta, modes) = (meta_from_disk(&p), modes_of(&p.id));
                orphan_of(p, generation, meta, modes)
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

impl PtyManager {
    /// When a person last typed into the session, 0 if never: to tell whether
    /// any key has come since.
    pub fn typed_at_ms(&self, id: &str) -> u64 {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.get(id).map_or(0, |s| s.typed_ms.load(Ordering::Relaxed))
    }

    /// How long ago a person last typed into the session, None if never.
    pub fn typed_ago_ms(&self, id: &str) -> Option<u64> {
        let at = self.typed_at_ms(id);
        (at > 0).then(|| now_ms().saturating_sub(at))
    }

    /// Keeps a person's keys back from the session until the hold is
    /// dropped, then sends them on in the order they came: Luna is typing
    /// around their draft, and a key landing in between would go out with
    /// Luna's text or into the stash. None if the session is not there.
    pub fn hold_keys(&self, id: &str) -> Option<KeyHold> {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let s = sessions.get(id)?;
        s.held_keys.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Vec::new);
        Some(KeyHold { id: id.to_string() })
    }

    /// Queues bytes for the session's writer thread: Luna's own text, which
    /// is activity, and which a power-off being decided or an update's stop
    /// refuses. The stamp first, then the gate (`crate::starts`): a write
    /// either moves the stamp before the decision reads it, or finds the gate
    /// shut.
    pub fn write(&self, id: &str, data: &[u8]) -> Result<(), String> {
        crate::activity::touch();
        crate::starts::open_or_refuse(id)?;
        self.write_through(id, data)
    }

    /// `write` as a part of a typing a power-off let in (`power::typing`),
    /// which the decision counts as work and waits on or is canceled by: its
    /// later parts are not refused by a gate closed since, which would leave
    /// text pasted and unsent.
    pub fn write_in(&self, id: &str, data: &[u8], _typing: &crate::power::Entered) -> Result<(), String> {
        crate::activity::touch();
        self.write_through(id, data)
    }

    fn write_through(&self, id: &str, data: &[u8]) -> Result<(), String> {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let s = sessions.get(id).ok_or("no such session")?;
        s.input_tx.send(Input::Bytes(data.to_vec()))
    }

    /// Types text the way a terminal pastes it: between bracketed-paste
    /// markers once the CLI has asked for them. Thrown in bare, a few
    /// thousand characters reached Claude Code as only their last couple of
    /// hundred — a notice lost its head, the tag that says what it is with
    /// it. Codex on Windows takes its text as key events (see `as_key_events`),
    /// which carry every character already and would take the markers for
    /// typing.
    ///
    /// Part of a typing a power-off let in (`write_in`): Luna's text is never
    /// pasted outside one.
    pub fn paste_in(&self, id: &str, text: &str, typing: &crate::power::Entered) -> Result<(), String> {
        let put = |data: &[u8]| self.write_in(id, data, typing);
        let bracketed = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let s = sessions.get(id).ok_or("no such session")?;
            !takes_keys(s.provider) && s.modes.lock().unwrap_or_else(|e| e.into_inner()).on.get(&2004) == Some(&true)
        };
        if bracketed {
            put(format!("\x1b[200~{text}\x1b[201~").as_bytes())
        } else {
            put(text.as_bytes())
        }
    }

    /// Whether text typed into the session goes in as key events, one per
    /// character (`paste_in`), which the CLI takes in at its own pace.
    pub fn types_keys(&self, id: &str) -> bool {
        self.provider(id).is_some_and(takes_keys)
    }

    /// Tears a chat's session down: quit the process, drop attachments and the
    /// hooks file. Blocks while the session quits (`take_and_quit`): callers
    /// run it off the main thread. Whether Claude Code is removing its
    /// worktree, let finish on a thread of its own with the rest of the
    /// delete after it (`see_removal_out`).
    ///
    /// The one end that is the CLI's own exit (`Quit::Exit`): a deleted
    /// Claude Code chat started with `--worktree` removes its worktree where
    /// git sees it clean and it was not named, and keeps it otherwise, as on
    /// the person's own Ctrl+C; every other end keeps it (`Quit::Stop`). Only
    /// a running chat has an exit: one not running is deleted with its
    /// worktree left where it is, as no CLI is started only to leave it.
    ///
    /// Under the chat's spawn gate from before the session is taken until
    /// the last of it is gone. The cleanup below goes by the chat's id alone:
    /// with the gate let go once the session was out of the map, a spawn of
    /// the same id while the old process quit (a pane still asking for it, a
    /// helper's id taken again) ran its start, and the cleanup then forgot
    /// the new session's registry entry and token, removed the hooks file it
    /// had just been given and let go of its rollout. Such a spawn now waits,
    /// and starts on what the delete left. A delete whose removal is let
    /// finish lets go of the gate as it returns, its cleanup still to come:
    /// a spawn then is refused all the same, the id deleted (below).
    ///
    /// A chat deleted is not started again, whatever asks (`spawn`): a pane
    /// that has not let go yet waits out the delete on the gate and is then
    /// refused, where it would have brought back a session the delete had just
    /// cleared away. The window never gives a chat id out twice.
    pub fn delete(&self, id: &str) -> bool {
        let gate = self.gate(id);
        let _deleting = gate.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut deleted = self.deleted.lock().unwrap_or_else(|e| e.into_inner());
            // Bounded: forgotten all at once past it, the oldest ids long gone.
            if deleted.len() >= DELETED_KEPT {
                deleted.clear();
            }
            deleted.insert(id.to_string());
        }
        let id = id.to_string();
        self.take_and_quit(&id.clone(), Quit::Exit, move || {
            // Everything else that kept count of it, so nothing keeps the chat
            // on after it is gone: the agent registry (luna_session_list, the
            // helper limit, its token), the turn counters, a waiting cleared on
            // it, the Codex rollout it held. After the process, its removal
            // let finish included: its exit hooks still post with its token.
            crate::log::info("delete", &format!("chat {}", crate::agents::label(&id)));
            crate::agents::forget(&id);
            crate::activity::forget(&id);
            crate::codex::session::forget(&id);

            let _ = crate::media::clear_media(id.clone());
            #[cfg(target_os = "linux")]
            crate::guest_attachment::delete_chat(&id);
            for sub in ["hooks", "mcp"] {
                let _ = std::fs::remove_file(crate::paths::data_dir().join(sub).join(format!("{}.json", crate::paths::id_file_name(&id))));
            }
            let _ = claude_instructions_dir(&id, None);
            crate::library::drop_plugins(&id);
        })
    }

    /// Puts a session just launched in the map under its launch's ticket
    /// (`starts::Launching::register`), unless an update's stop sealed the
    /// launches off without it, having waited for it as long as it would:
    /// then it is asked to quit as the stop asked the rest, and its launch is
    /// refused.
    pub(super) fn register(&self, id: &str, launching: &crate::starts::Launching, s: Session) -> Result<(), String> {
        let put = |s| {
            self.sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), s);
        };
        let Err(s) = launching.register(s, put) else { return Ok(()) };
        crate::log::warn("pty", &format!("{id} started after an update's stop had taken its snapshot; asking it to quit"));
        crate::cli::session_stopped(id);
        let counted = Outside::of(id, s.generation);
        if let Left::Removing(s) = shut_down(s, GRACE, Quit::Stop) {
            see_removal_out(id, *s, counted, Box::new(|_| {}));
        }
        Err(crate::starts::updating())
    }

    /// Asks every live session to quit, each with `grace` to do it on its
    /// own, and returns how many there were. Blocks; for the shutdown path:
    /// Quit, an update, a core's restart, the PC going down. Each is stopped
    /// (`Quit::Stop`), its worktree kept for its chat to resume in.
    pub fn shut_down_all(&self, grace: std::time::Duration) -> usize {
        self.shut_down_of(&|_| true, grace)
    }

    /// `shut_down_all` for the sessions `of` picks.
    fn shut_down_of(&self, of: &dyn Fn(&str) -> bool, grace: std::time::Duration) -> usize {
        let taken = self.take_out_of(of);
        // Their exits are Luna's doing, not their CLI versions'.
        for (id, _, _) in &taken {
            crate::cli::session_stopped(id);
        }
        let n = taken.len();
        // One whose Claude Code is removing its worktree is let finish
        // (`see_removal_out`): what waits for it is the caller's to say
        // (coreproc.rs `wind_down`, `stop_all_sessions`).
        let handles: Vec<_> = taken
            .into_iter()
            .map(|(id, s, counted)| {
                std::thread::spawn(move || {
                    if let Left::Removing(s) = shut_down(s, grace, Quit::Stop) {
                        see_removal_out(&id, *s, counted, Box::new(|_| {}));
                    }
                })
            })
            .collect();
        for h in handles {
            let _ = h.join();
        }
        n
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::spawn::{capture, exit_word, reader_exited, said, spawn, Attached, ChatExit, Launch, ADOPTED_GONE};
    use super::super::{InputTx, ReaderEnd};
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use std::sync::Mutex;
    use std::time::Duration;

    /// A row a window shows of an opening before its first list of helpers
    /// came is not deleted as a chat while the core still holds the helper:
    /// its registry and token would go and the helper stay.
    #[test]
    fn a_helpers_id_is_not_deleted_as_a_chat() {
        let id = "ds-held-helper";
        crate::background::idle_for_test(id, Provider::Codex, 1, false);
        crate::background::promoting_for_test(id, true);
        assert!(crate::runtime::block_on(delete_session(id.into())).unwrap_err().contains("still a helper"));
        crate::background::gone_for_test(id);
        assert!(refuse_a_helper(id).is_ok(), "the person's once the core has let go");
    }

    /// A CLI a test stands in for, gone once `quit` is set: by the test, or
    /// by the kill that ends a shutdown.
    #[derive(Debug)]
    struct FakeChild {
        quit: Arc<AtomicBool>,
    }

    impl portable_pty::ChildKiller for FakeChild {
        fn kill(&mut self) -> std::io::Result<()> {
            self.quit.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn clone_killer(&self) -> Box<dyn portable_pty::ChildKiller + Send + Sync> {
            Box::new(FakeChild { quit: Arc::clone(&self.quit) })
        }
    }

    impl portable_pty::Child for FakeChild {
        fn try_wait(&mut self) -> std::io::Result<Option<portable_pty::ExitStatus>> {
            Ok(self.quit.load(Ordering::SeqCst).then(|| portable_pty::ExitStatus::with_exit_code(0)))
        }
        fn wait(&mut self) -> std::io::Result<portable_pty::ExitStatus> {
            while !self.quit.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(portable_pty::ExitStatus::with_exit_code(0))
        }
        fn process_id(&self) -> Option<u32> {
            None
        }
        #[cfg(windows)]
        fn as_raw_handle(&self) -> Option<std::os::windows::io::RawHandle> {
            None
        }
    }

    /// How a test's session takes input and goes.
    #[derive(Clone, Copy)]
    struct Fake {
        /// Its writer takes what it is sent; else nothing is ever written.
        drains: bool,
        /// How long its reader takes, once the process is gone, to say so.
        reader_lag: Duration,
    }

    const PROMPT: Fake = Fake { drains: true, reader_lag: Duration::ZERO };

    /// A session of the test's in the map as `id`, running in `cwd` until
    /// the flag returned is set, with a reader thread that then says it
    /// exited as the real one does (`reader_exited`), `reader_lag` later.
    fn fake_session(id: &str, cwd: &str, how: Fake) -> Arc<AtomicBool> {
        fake_session_ending(
            id,
            cwd,
            how.drains,
            Box::new(move |id, generation, end| {
                std::thread::sleep(how.reader_lag);
                reader_exited(id, generation, Some(0), end);
            }),
        )
    }

    /// A reader the test lets through a step at a time: it says it is at
    /// its end (`at_end`), waits for `go` and says when it is through.
    struct HeldReader {
        at_end: std::sync::mpsc::Receiver<()>,
        go: std::sync::mpsc::Sender<()>,
        through: std::sync::mpsc::Receiver<()>,
    }

    /// A session of the test's whose reader waits for the test at its end:
    /// before it begins to say the exit, or with `saying`, once it has
    /// begun (`ReaderEnd::finish`) and before the word itself.
    fn held_session(id: &str, cwd: &str, saying: bool) -> (Arc<AtomicBool>, HeldReader) {
        use std::sync::mpsc::channel;
        let ((at_end_tx, at_end), (go, go_rx), (through_tx, through)) = (channel(), channel(), channel());
        let hold = move || {
            let _ = at_end_tx.send(());
            let _ = go_rx.recv();
        };
        let quit = fake_session_ending(
            id,
            cwd,
            true,
            Box::new(move |id, generation, end| {
                if saying {
                    end.finish(|| {
                        hold();
                        exit_word(id, generation, Some(0));
                    });
                } else {
                    hold();
                    reader_exited(id, generation, Some(0), end);
                }
                let _ = through_tx.send(());
            }),
        );
        (quit, HeldReader { at_end, go, through })
    }

    /// How a test's reader says its session exited, once its process is gone.
    type Ending = Box<dyn FnOnce(&str, u64, &ReaderEnd) + Send>;

    fn fake_session_ending(id: &str, cwd: &str, drains: bool, ending: Ending) -> Arc<AtomicBool> {
        let (session, quit) = fake_session_built(id, cwd, drains, None, ending);
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), session);
        quit
    }

    /// A session of the test's as a launch has it before it registers. One
    /// given `asked` goes on a Ctrl+C, as a CLI asked to quit does, and sets
    /// it then; the hard kill sets only the flag returned.
    fn fake_session_built(id: &str, cwd: &str, drains: bool, asked: Option<Arc<AtomicBool>>, ending: Ending) -> (Session, Arc<AtomicBool>) {
        let quit = Arc::new(AtomicBool::new(false));
        let child: Box<dyn portable_pty::Child + Send + Sync> = Box::new(FakeChild { quit: Arc::clone(&quit) });
        let (input_tx, input_rx, written) = InputTx::new(id);
        let quits = Arc::clone(&quit);
        std::thread::spawn(move || {
            let mut never_written = Vec::new();
            for input in input_rx {
                let ctrl_c = matches!(&input, Input::Bytes(b) if b.as_slice() == b"\x03");
                if let Some(asked) = asked.as_ref().filter(|_| ctrl_c) {
                    asked.store(true, Ordering::SeqCst);
                    quits.store(true, Ordering::SeqCst);
                }
                if drains {
                    written.release(input.len());
                } else {
                    never_written.push(input);
                }
            }
        });
        let alive = Arc::new(AtomicBool::new(true));
        let reader_end = Arc::new(ReaderEnd::default());
        let generation = manager().next_generation(id);
        {
            let (id, quit, alive, end) = (id.to_string(), Arc::clone(&quit), Arc::clone(&alive), Arc::clone(&reader_end));
            std::thread::spawn(move || {
                while !quit.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                alive.store(false, Ordering::SeqCst);
                ending(&id, generation, &end);
            });
        }
        let session = Session {
            login_owner: None,
            provider: Provider::Claude,
            generation,
            skills_unhidden: 0,
            reader_end,
            input_tx: Arc::new(input_tx),
            child: Arc::new(Mutex::new(ChatExit::new(child, id, None, false))),
            scrollback: Arc::new(Mutex::new(super::super::screen::Scrollback::with_capacity(0))),
            drawn: Arc::new(Mutex::new(super::super::screen::Drawn::default())),
            modes: Arc::new(Mutex::new(super::super::screen::Modes::default())),
            sent: Arc::default(),
            alive,
            pid: None,
            cwd: cwd.to_string(),
            spawned_at_ms: now_ms() as u128,
            codex_compaction: None,
            resume: None,
            claude_thread: None,
            pending_claude_id: None,
            // The account the tests' starts ask for (`start`).
            account_path: "acc".into(),
            account_dir: None,
            size: Arc::new(Mutex::new((30, 100))),
            typed_ms: Arc::new(AtomicU64::new(0)),
            draft: Arc::new(AtomicU64::new(0)),
            held_keys: Arc::new(Mutex::new(None)),
            stashing: Arc::new(AtomicBool::new(false)),
            editing: Arc::default(),
            ctrl_x: Arc::default(),
            aways: Arc::default(),
            removing: Arc::new(AtomicBool::new(false)),
        };
        (session, quit)
    }

    pub(crate) struct NoticeTerminal<'a> {
        id: &'a str,
        quit: Arc<AtomicBool>,
        pub(crate) input: std::sync::mpsc::Receiver<String>,
    }

    impl NoticeTerminal<'_> {
        pub(crate) fn show_output(&self, output: &str) {
            let sessions = manager().sessions.lock().unwrap();
            let mut scrollback = sessions[self.id].scrollback.lock().unwrap();
            scrollback.bytes.extend(output.as_bytes());
            scrollback.written += output.len() as u64;
        }

        /// As a chat gone on from `session` in `cwd`, on the account at `account`.
        pub(crate) fn resumed(&self, session: &str, cwd: &str, account: &str) {
            let mut sessions = manager().sessions.lock().unwrap();
            let s = sessions.get_mut(self.id).unwrap();
            (s.resume, s.cwd, s.account_path) = (Some(session.into()), cwd.into(), account.into());
        }

        pub(crate) fn typed_at(&self, at: u64) {
            let sessions = manager().sessions.lock().unwrap();
            let s = &sessions[self.id];
            s.typed_ms.store(at, Ordering::Relaxed);
            // The key that opens an editor is as old as the last key.
            if s.editing.load(Ordering::Relaxed) > 0 {
                s.editing.store(at, Ordering::Relaxed);
            }
        }
    }

    impl Drop for NoticeTerminal<'_> {
        fn drop(&mut self) {
            manager().sessions.lock().unwrap().remove(self.id);
            self.quit.store(true, Ordering::SeqCst);
        }
    }

    pub(crate) fn notice_terminal(id: &str, provider: Provider, draft: bool) -> NoticeTerminal<'_> {
        let (mut session, quit) = fake_session_built(id, ".", true, None, Box::new(|_, _, _| {}));
        session.provider = provider;
        session.spawned_at_ms = now_ms().saturating_sub(120_000) as u128;
        session.draft.store(u64::from(draft), Ordering::SeqCst);
        let screen = Arc::clone(&session.scrollback);
        let paint = move |text: &str| {
            let mut screen = screen.lock().unwrap();
            screen.bytes.extend(text.as_bytes());
            screen.written += text.len() as u64;
        };
        paint("Ready\r\n");
        if provider == Provider::Codex {
            paint(if draft { "› x" } else { "› " });
        }
        let (writer, reader, pending) = InputTx::new(id);
        session.input_tx = Arc::new(writer);
        let (tx, input) = std::sync::mpsc::channel();
        let chat = id.to_string();
        std::thread::spawn(move || {
            for input in reader {
                pending.release(input.len());
                if let Input::Bytes(bytes) = input {
                    let submitted = bytes == b"\r";
                    // Windows waits for Codex to show the paste before Enter.
                    if takes_keys(provider) {
                        if submitted {
                            paint("\r\x1b[K› ");
                        } else if !bytes.iter().any(u8::is_ascii_control) {
                            paint("text");
                        }
                    }
                    let _ = tx.send(String::from_utf8_lossy(&bytes).into_owned());
                    if submitted {
                        let count = crate::activity::turn_state(&chat).unwrap().turns_ended;
                        crate::activity::count_at_least(&chat, count + 1);
                    }
                }
            }
        });
        manager().sessions.lock().unwrap().insert(id.to_string(), session);
        crate::activity::between_turns_for_test(id);
        crate::activity::count_at_least(id, 1);
        NoticeTerminal { id, quit, input }
    }

    /// Until the delete or kill has taken `id`'s session out of the map.
    fn taken(id: &str) {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).contains_key(id) {
            assert!(std::time::Instant::now() < until, "{id} was never taken");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("luna-delete-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn chat_context(provider: Provider, id: &str, account: &str, resume: &str) -> (serde_json::Value, serde_json::Value) {
        let pty = manager();
        let (mut session, quit) = fake_session_built(id, account, true, None, Box::new(|_, _, _| {}));
        session.provider = provider;
        session.resume = Some(resume.to_string());
        session.account_path = account.to_string();
        if provider == Provider::Codex {
            session.codex_compaction = crate::codex::compact::at_launch(id, account, account);
            assert!(session.codex_compaction.is_some());
        }
        let alive = Arc::clone(&session.alive);
        pty.sessions.lock().unwrap().insert(id.to_string(), session);
        crate::agents::register(id, provider, account, account, None, false, serde_json::json!({}));

        let get = || crate::agents::session_get(id, id, false, &["diagnostics".into()]).unwrap()["context"].clone();
        let context = get();
        let pane = serde_json::to_value(super::super::probe::session_meta(id, account.to_string())).unwrap();
        let copied = pane["sessionId"].as_str().unwrap();
        assert_eq!(copied, resume);
        assert_eq!(crate::agents::resolve_session(id, copied, None, crate::agents::SessionTarget::Metadata).unwrap(), id);
        alive.store(false, Ordering::SeqCst);
        assert!(pty.compaction_launch(id, None).is_none());
        assert_eq!(get()["basis"], "model");

        quit.store(true, Ordering::SeqCst);
        pty.sessions.lock().unwrap().remove(id);
        crate::agents::forget(id);
        (context, pane)
    }

    #[test]
    fn a_claude_chat_keeps_its_compaction_basis_without_post_tokens() {
        let dir = scratch("claude-context");
        let account = dir.to_str().unwrap();
        let thread = "25ad8249-cd24-4855-b0aa-d3f0ef2776eb";
        let path = crate::claude::session::transcript_file(account, account, thread);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"autoCompactWindow":195000}"#).unwrap();
        let registry = dir.join("sessions");
        std::fs::create_dir(&registry).unwrap();
        let pid = std::process::id();
        let entry = serde_json::json!({ "cwd": account, "sessionId": thread, "entrypoint": "cli", "pid": pid });
        std::fs::write(registry.join(format!("{pid}.json")), entry.to_string()).unwrap();
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"assistant","message":{"model":"claude-sonnet-4-5","usage":{"input_tokens":150000}}}"#,
                "\n",
                r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"preTokens":150000}}"#,
                "\n",
            ),
        )
        .unwrap();

        let (context, pane) = chat_context(Provider::Claude, "chat-claude-context", account, thread);
        assert_eq!(context, serde_json::json!({ "pct": 93, "tokens": 150_000, "window": 162_000, "basis": "autoCompact" }));
        assert_eq!(pane["context"], 150_000.0 / 162_000.0);
        assert_eq!(pane["contextAutoCompact"], true);
        assert!(pane["contextToCompact"].is_null(), "the boundary has no current count");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_claude_chat_has_no_cli_id_until_the_registry_confirms_a_resume() {
        use crate::agents::{observe_claude_switch, resolve_session, SessionTarget};
        let dir = scratch("claude-cli-id");
        let account = dir.to_str().unwrap();
        let id = "claude-cli-id";
        let old = "936d201e-3c84-4db4-b655-533bde7df711";
        let new = "b0516ac8-a23a-41a5-99cc-147c37d66acf";
        let pid = std::process::id();
        let registry = dir.join("sessions");
        std::fs::create_dir(&registry).unwrap();
        let publish = |thread: &str, name: &str| {
            let entry = serde_json::json!({ "cwd": account, "sessionId": thread, "entrypoint": "cli", "pid": pid, "name": name });
            std::fs::write(registry.join(format!("{pid}.json")), entry.to_string()).unwrap();
        };
        publish(old, "old");
        let (mut session, quit) = fake_session_built(id, account, true, None, Box::new(|_, _, _| {}));
        session.pid = Some(pid);
        session.account_path = account.into();
        manager().sessions.lock().unwrap().insert(id.into(), session);
        crate::agents::register(id, Provider::Claude, account, account, None, false, serde_json::json!({}));
        let resolve = |thread| resolve_session(id, thread, None, SessionTarget::Metadata);
        assert_eq!(resolve(old).unwrap(), id);
        observe_claude_switch(id, new);
        for thread in [old, new] {
            assert!(resolve(thread).unwrap_err().contains("unknown session"));
        }
        publish(new, "resumed");
        assert_eq!(resolve(new).unwrap(), id);
        assert!(resolve(old).is_err());
        quit.store(true, Ordering::SeqCst);
        manager().sessions.lock().unwrap().remove(id);
        crate::agents::forget(id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_codex_chat_has_no_cli_id_while_its_new_rollout_is_pending() {
        use crate::agents::{resolve_session, SessionTarget};
        use crate::codex::session::{cli_rollout_for_test, rollout_for, Live};
        let dir = scratch("codex-cli-id");
        let account = dir.to_str().unwrap();
        let id = "codex-cli-id";
        let old = "019bcffa-40be-7211-aca7-c86310ddaf42";
        let new = "019bcffa-41be-7211-aca7-c86310ddaf43";
        let kid = "019bcffa-42be-7211-aca7-c86310ddaf44";
        let now = now_ms();
        let old_path = cli_rollout_for_test(&dir, now, old);
        let (mut session, quit) = fake_session_built(id, account, true, None, Box::new(|_, _, _| {}));
        session.provider = Provider::Codex;
        session.account_path = account.into();
        let modes = Arc::clone(&session.modes);
        let title = |thread: &str| modes.lock().unwrap().feed(format!("\x1b]0;{thread}\x07").as_bytes());
        title(old);
        manager().sessions.lock().unwrap().insert(id.into(), session);
        crate::agents::register(id, Provider::Codex, account, account, None, false, serde_json::json!({}));
        let resolve = |thread| resolve_session(id, thread, None, SessionTarget::Metadata);
        assert_eq!(resolve(old).unwrap(), id);
        let path = cli_rollout_for_test(&dir, now, kid);
        let source = serde_json::json!({ "subagent": { "thread_spawn": { "parent_thread_id": new } } });
        std::fs::write(path, serde_json::json!({ "type": "session_meta", "payload": { "source": source } }).to_string()).unwrap();
        // The title passes through the new thread without a lookup before
        // showing its subagent. The retained rollout belongs to neither.
        title(new);
        title(kid);
        for thread in [old, new, kid] {
            assert!(resolve(thread).unwrap_err().contains("unknown session"));
        }
        title(new);
        let live = Live { chat_id: id, cwd: account, spawned_at_ms: now.into(), resume: None, account_path: account };
        assert_eq!(rollout_for(&live), Some(old_path));
        for thread in [old, new] {
            assert!(resolve(thread).unwrap_err().contains("unknown session"));
        }
        cli_rollout_for_test(&dir, now, new);
        assert_eq!(resolve(new).unwrap(), id);
        assert!(resolve(old).is_err());
        title(kid);
        assert_eq!(resolve(new).unwrap(), id);
        assert!(resolve(kid).is_err());
        quit.store(true, Ordering::SeqCst);
        manager().sessions.lock().unwrap().remove(id);
        crate::agents::forget(id);
        crate::codex::session::release(id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_codex_chat_keeps_its_compaction_basis_when_usage_is_recomputed() {
        crate::codex::config::use_empty_machine_layers_for_test();
        let dir = scratch("codex-context");
        let account = dir.to_str().unwrap();
        let thread = "0192a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
        let day = dir.join("sessions/2026/09/17");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(dir.join("config.toml"), "model_auto_compact_token_limit = 100000\n").unwrap();
        let path = day.join(format!("rollout-2026-09-17T14-03-22-{thread}.jsonl"));
        std::fs::write(&path, concat!(
            r#"{"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":80000},"last_token_usage":{"total_tokens":80000},"model_context_window":200000}}}"#, "\n",
            r#"{"type":"turn_context","payload":{"model":"gpt-0-unanswered"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":80000},"last_token_usage":{"total_tokens":18000},"model_context_window":200000}}}"#, "\n",
        )).unwrap();

        let (context, pane) = chat_context(Provider::Codex, "chat-codex-context", account, thread);
        assert_eq!(context, serde_json::json!({ "pct": 18, "tokens": 18_000, "window": 100_000, "basis": "autoCompact" }));
        assert_eq!(pane["context"], 0.18);
        assert_eq!(pane["contextAutoCompact"], true);
        assert_eq!(pane["contextToCompact"], 82_000);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A start of `id` in `cwd` on another thread, captured: what it would
    /// run is built, and nothing runs.
    fn start(id: &'static str, cwd: String) -> std::thread::JoinHandle<Result<String, String>> {
        capture::expect(id);
        std::thread::spawn(move || {
            crate::runtime::block_on(spawn(None, id.into(), "acc", None, None, move || {
                Ok(Launch {
                    account_sign_in: false,
                    codex_trust_key: None,
                    provider: Provider::Claude,
                    cwd,
                    account_path: "acc".into(),
                    args: Vec::new(),
                    envs: Vec::new(),
                    resume: None,
                    describe: String::new(),
                    applied: Vec::new(),
                    skills_unhidden: 0,
                    reserved: None,
                })
            }))
            .map(|a: Attached| a.backlog)
        })
    }

    /// A start of an id whose live session runs on another account folder
    /// is refused, not attached to: a login's id names its account, not the
    /// folder, which may since be another. On the same folder it attaches,
    /// and neither builds a launch.
    #[test]
    fn a_live_session_on_another_account_folder_is_not_attached_to() {
        let id = "attach-other-account";
        let dir = scratch("attach-other");
        let quit = fake_session(id, &dir.to_string_lossy(), PROMPT);
        {
            let mut sessions = manager().sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions.get_mut(id).unwrap();
            session.provider = Provider::Codex;
            session.skills_unhidden = 12;
        }
        let ensure = |account: &'static str, account_id: Option<&str>| {
            capture::expect(id);
            crate::runtime::block_on(spawn(None, id.into(), account, account_id, None, || Err("a launch was built".into())))
                .map(|attached| attached.skills_unhidden)
        };
        let refused = ensure("elsewhere", None).unwrap_err();
        assert!(refused.contains("another account folder"), "{refused}");
        assert_eq!(ensure("acc", None), Ok(12));
        // A start bound to a folder's identity is held to the session's own,
        // whatever the paths say: the root may lead elsewhere since.
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).get_mut(id).unwrap().account_dir = Some("dir-1".into());
        assert!(ensure("acc", Some("dir-2")).unwrap_err().contains("another account folder"));
        assert_eq!(ensure("acc", Some("dir-1")), Ok(12));
        quit.store(true, Ordering::SeqCst);

        // A session whose folder could not be read as it started: a start
        // naming an identity reads it again, once, and keeps what it read.
        let folder = dir.join("account");
        std::fs::create_dir_all(&folder).unwrap();
        let folder_s = folder.to_string_lossy().into_owned();
        let read = crate::accounts::folder_identity(&folder_s).expect("a folder of the test's");
        let quit = fake_session(id, &dir.to_string_lossy(), PROMPT);
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).get_mut(id).unwrap().account_path = folder_s.clone();
        capture::expect(id);
        let again = crate::runtime::block_on(spawn(None, id.into(), &folder_s, Some(&read), None, || Err("a launch was built".into())));
        assert!(again.is_ok(), "{:?}", again.map(|_| ()));
        let kept = manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).get(id).and_then(|s| s.account_dir.clone());
        assert_eq!(kept.as_deref(), Some(read.as_str()));
        quit.store(true, Ordering::SeqCst);
        let _ = capture::take(id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An adopted orphan's first start that names the account folder's
    /// identity too: both hold. Another start of the id is refused as gone,
    /// by the map alone, before any folder is read; the start adopted on
    /// another identity is refused as on another folder; the start adopted on
    /// its own identity attaches, launching nothing.
    #[test]
    fn an_adopt_start_and_an_account_identity_both_hold() {
        let id = "adopt-and-account";
        let dir = scratch("adopt-account");
        let quit = fake_session(id, &dir.to_string_lossy(), PROMPT);
        let generation = {
            let mut sessions = manager().sessions.lock().unwrap_or_else(|e| e.into_inner());
            let s = sessions.get_mut(id).unwrap();
            s.account_dir = Some("dir-1".into());
            s.generation
        };
        let start = super::super::Start { generation, core: super::super::core_nonce().to_owned() };
        let other = super::super::Start { generation: generation + 1, ..start.clone() };
        let ensure = |expect: super::super::Start, account_id: Option<&str>| {
            capture::expect(id);
            crate::runtime::block_on(spawn(None, id.into(), "acc", account_id, Some(expect), || Err("a launch was built".into())))
        };
        assert_eq!(ensure(other, Some("dir-1")).map(|_| ()), Err(ADOPTED_GONE.to_owned()));
        let refused = ensure(start.clone(), Some("dir-2")).map(|_| ()).unwrap_err();
        assert!(refused.contains("another account folder"), "{refused}");
        assert_eq!(ensure(start, Some("dir-1")).map(|a| a.generation), Ok(generation));
        assert!(capture::take(id).is_none(), "nothing was launched");
        quit.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A start naming the account folder's identity is held to the session's
    /// own, whatever the paths say; one naming none attaches on the same path,
    /// or on another path to a folder of the same identity.
    #[test]
    fn a_session_is_on_the_account_folder_its_identity_says() {
        use super::super::spawn::same_account;
        assert!(same_account("C:/a/x", Some("d1"), "C:/a/x", Some("d1"), None));
        assert!(!same_account("C:/a/x", Some("d1"), "C:/a/x", Some("d2"), Some("d1")), "the id named rules");
        assert!(!same_account("C:/a/x", None, "C:/a/x", Some("d1"), None), "a session of no known folder is none");
        assert!(same_account("C:/a/x", Some("d1"), "D:/b/x", None, Some("d1")), "another link to the same folder");
        assert!(!same_account("C:/a/x", Some("d1"), "D:/b/x", None, Some("d2")), "another path, another folder");
        assert!(same_account("C:/a/x", Some("d1"), "C:/a/x", None, Some("d2")), "the same path, as before");
        assert!(same_account("C:/a/x", None, "C:/a/x/", None, Some("d1")), "no identity of its own: the paths");
        assert!(!same_account("C:/a/x", Some("d1"), "C:/a/y", None, None), "none known now: the paths");
    }

    /// A live session its CLI has left nothing on disk for answers what its
    /// record says (`probe::session_meta`), not nothing, which the window
    /// shows as resting; with no record either it answers nothing.
    #[test]
    fn a_live_session_with_nothing_on_disk_answers_its_records_status() {
        let id = "sm-no-disk";
        let dir = scratch("sm-no-disk");
        let quit = fake_session(id, &dir.to_string_lossy(), PROMPT);
        // An account folder with nothing in it: no registry entry to read.
        let account = dir.join("account").to_string_lossy().into_owned();
        let look = || super::super::probe::session_meta(id, account.clone());
        assert!(look().is_none(), "no record and nothing on disk");
        crate::activity::not_known_for_test(id);
        let m = look().expect("the record's meta");
        assert_eq!((m.status.as_deref(), m.title.as_deref(), m.session_id.as_deref()), (Some("busy"), None, None), "not known yet");
        crate::activity::between_turns_for_test(id);
        assert_eq!(look().and_then(|m| m.status).as_deref(), Some("idle"), "a turn over with nothing beside it");
        quit.store(true, Ordering::SeqCst);
        crate::activity::forget(id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A start of a chat while it is deleted waits for the delete, the old
    /// session's exit said by then, and is refused: the chat is gone, and a
    /// session started for it would run on with its registry entry, token and
    /// files cleared.
    #[test]
    fn a_start_while_the_chat_is_deleted_waits_and_is_refused() {
        let id = "dl-respawn";
        let dir = scratch("respawn");
        let cwd = dir.to_string_lossy().into_owned();
        let quit = fake_session(id, &cwd, Fake { reader_lag: Duration::from_millis(200), ..PROMPT });
        let deleting = std::thread::spawn(move || manager().delete(id));
        taken(id);
        let respawn = start(id, cwd);
        // Let through, the start would be done by now.
        std::thread::sleep(Duration::from_millis(300));
        quit.store(true, Ordering::SeqCst);
        deleting.join().unwrap();
        let refused = respawn.join().unwrap().unwrap_err();
        assert!(refused.contains("deleted"), "{refused}");
        assert!(capture::take(id).is_none(), "nothing of a start was built");
        assert!(said::at(&format!("exit {id}")).is_some(), "the old session's exit was said");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Where its Codex rollout stood at the spawn is let go with the chat.
    #[test]
    fn a_deleted_chats_noted_spawn_goes_with_it() {
        let id = "dl-noted";
        let dir = scratch("noted");
        let quit = fake_session(id, &dir.to_string_lossy(), PROMPT);
        crate::codex::session::note_spawn_for_test(id);
        quit.store(true, Ordering::SeqCst);
        manager().delete(id);
        assert!(!crate::codex::session::spawn_noted_for_test(id));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A person's keys are activity as they come, before they land: an Enter
    /// after a power-off's fresh read moves the stamp that decides it.
    #[test]
    fn a_persons_enter_moves_the_stamp() {
        let id = "keys-enter";
        let dir = scratch("keys-enter");
        let quit = fake_session(id, &dir.to_string_lossy(), PROMPT);
        let before = std::time::Instant::now();
        write_session(id.into(), "\r".into(), None).unwrap();
        assert!(crate::activity::last_activity() >= before, "the Enter moved the stamp");
        quit.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn guest_ui_disconnect_ends_only_its_logins_and_refuses_a_late_start() {
        let first = GuestUi::default();
        let other = GuestUi::default();
        let install = |id: &str, owner: Option<GuestUi>, provider| {
            let quit = fake_session(id, ".", PROMPT);
            let mut sessions = manager().sessions.lock().unwrap();
            let session = sessions.get_mut(id).unwrap();
            session.login_owner = owner;
            session.provider = provider;
            quit
        };
        let id = "login:codex:lost-reader";
        let codex = install(id, Some(first.clone()), Provider::Codex);
        let claude = install("login:claude:lost-reader", Some(first.clone()), Provider::Claude);
        let second = install("login:codex:other-reader", Some(other.clone()), Provider::Codex);
        let chat = install("surviving-guest-chat", None, Provider::Claude);
        crate::runtime::block_on(kill_session(Some(other.clone()), id.into())).unwrap();
        assert!(!codex.load(Ordering::SeqCst));
        first.disconnect();
        assert!(codex.load(Ordering::SeqCst) && claude.load(Ordering::SeqCst));
        assert!(!second.load(Ordering::SeqCst) && !chat.load(Ordering::SeqCst));
        capture::expect(id);
        let late = crate::runtime::block_on(spawn(Some(first.clone()), id.into(), "acc", None, None, || panic!("late launch")));
        assert!(late.err().unwrap().contains("disconnected"));
        let _ = capture::take(id);
        let next = install(id, Some(other.clone()), Provider::Codex);
        crate::runtime::block_on(kill_session(Some(first), id.into())).unwrap();
        assert!(!next.load(Ordering::SeqCst));
        other.disconnect();
        assert!(next.load(Ordering::SeqCst) && second.load(Ordering::SeqCst));
        chat.store(true, Ordering::SeqCst);
    }

    /// A start after a kill waits for the old session's reader to have said
    /// it exited: said after, the exit would name the new session.
    #[test]
    fn a_start_after_a_kill_comes_after_the_old_sessions_exit() {
        let id = "dl-killed";
        let dir = scratch("killed");
        let cwd = dir.to_string_lossy().into_owned();
        let quit = fake_session(id, &cwd, Fake { reader_lag: Duration::from_millis(300), ..PROMPT });
        let killing = std::thread::spawn(move || crate::runtime::block_on(kill_session(None, id.into())));
        taken(id);
        let respawn = start(id, cwd);
        quit.store(true, Ordering::SeqCst);
        killing.join().unwrap().unwrap();
        assert_eq!(respawn.join().unwrap(), Ok(String::new()));
        assert!(capture::take(id).is_some(), "the start ran");
        let (exit, launch) = (said::at(&format!("exit {id}")), said::at(&format!("launch {id}")));
        assert!(exit.is_some() && exit < launch, "the old exit was said before the start: {exit:?}, {launch:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An orphan is listed, with its start and what the registry knows it was
    /// started with, until a chat has its id; the adopted pane's first start
    /// attaches to that start alone, launching nothing; and the orphan line's
    /// check and kill hold to that start, in this core. No process is
    /// signaled: the session's is the test's own stand-in, with no pid.
    #[test]
    fn an_orphan_is_adopted_by_attaching_and_killed_only_as_the_session_shown() {
        let id = "or-adopted";
        let dir = scratch("orphan");
        let cwd = dir.to_string_lossy().into_owned();
        let quit = fake_session(id, &cwd, PROMPT);
        crate::agents::register(
            id,
            Provider::Claude,
            &cwd,
            "acc",
            None,
            true,
            serde_json::json!({ "permissionMode": "plan", "readOnly": true }),
        );
        let scan = |known: Vec<String>| crate::runtime::block_on(orphan_sessions(known)).unwrap();
        let found = scan(Vec::new());
        let orphan = found.iter().find(|o| o.id == id).expect("listed while no chat has it");
        let start = orphan.start.clone();
        assert_eq!(start.core, super::super::core_nonce());
        assert_eq!((orphan.pid, orphan.cwd.as_str()), (None, cwd.as_str()));
        let modes = orphan.modes.as_ref().expect("the registry knows it");
        assert_eq!((modes.permission_mode.as_deref(), modes.read_only, modes.tools), (Some("plan"), true, true));
        assert!(scan(vec![id.into()]).iter().all(|o| o.id != id), "a chat's session is no orphan");
        // A sign-in runs in the account folder itself, and is no chat's.
        let login = "login:claude:or-acct";
        let signing_in = fake_session(login, &cwd, PROMPT);
        manager().sessions.lock().unwrap().get_mut(login).unwrap().account_path = cwd.clone();
        assert!(scan(Vec::new()).iter().all(|o| o.id != login), "a sign-in is no orphan");
        signing_in.store(true, Ordering::SeqCst);

        // Another start of the id, or the same number from another core, is
        // not the one shown.
        let other = super::super::Start { generation: start.generation + 1, ..start.clone() };
        let elsewhere = super::super::Start { core: "another-core".into(), ..start.clone() };
        assert!(orphan_live(id.into(), start.clone()));
        assert!(!orphan_live(id.into(), other.clone()) && !orphan_live(id.into(), elsewhere.clone()));
        assert!(!orphan_live("or-nobody".into(), start.clone()));

        // The adopted pane's first start: an attach to that start alone.
        capture::expect(id);
        let attach =
            |expect: super::super::Start| crate::runtime::block_on(spawn(None, id.into(), "acc", None, Some(expect), || unreachable!()));
        assert_eq!(attach(other.clone()).unwrap_err(), ADOPTED_GONE, "another start: nothing attached, nothing launched");
        assert_eq!(attach(start.clone()).map(|a| a.generation), Ok(start.generation));
        assert!(capture::take(id).is_none(), "nothing was launched");
        assert_eq!(said::at(&format!("launch {id}")), None);

        // Another start, or another core's: left running.
        for not_it in [other, elsewhere] {
            assert_eq!(crate::runtime::block_on(kill_orphan(id.into(), not_it)).unwrap_err(), NOT_THE_ORPHAN);
        }
        assert!(manager().sessions.lock().unwrap().contains_key(id) && !quit.load(Ordering::SeqCst));

        // The one shown is ended; asked again, there is nothing to kill, and
        // the adopted pane's first start finds nothing to attach to and
        // starts nothing.
        let shown = start.clone();
        let killing = std::thread::spawn(move || crate::runtime::block_on(kill_orphan(id.into(), shown)));
        taken(id);
        quit.store(true, Ordering::SeqCst);
        killing.join().unwrap().unwrap();
        assert!(!orphan_live(id.into(), start.clone()));
        assert_eq!(crate::runtime::block_on(kill_orphan(id.into(), start.clone())), Ok(()));
        capture::expect(id);
        assert_eq!(attach(start).unwrap_err(), ADOPTED_GONE);
        assert!(capture::take(id).is_none(), "nothing was launched");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An orphan's folder is where its CLI says it runs, a worktree it made
    /// for it included, of either CLI; with nothing said, where it started.
    #[test]
    fn an_orphan_runs_where_its_cli_says() {
        let probe = |provider| Probe {
            id: "or-wt".into(),
            provider,
            pid: None,
            cwd: "/repo".into(),
            spawned_at_ms: 0,
            codex_compaction: None,
            resume: None,
            account_path: "/acc".into(),
        };
        let meta = |cwd: &str| Some(super::super::SessionMeta { cwd: Some(cwd.into()), ..Default::default() });
        let claude = orphan_of(probe(Provider::Claude), 1, meta("/repo/.claude/worktrees/fix-1"), None);
        assert_eq!(claude.cwd, "/repo/.claude/worktrees/fix-1");
        let codex = orphan_of(probe(Provider::Codex), 2, meta("/acc/worktrees/1a2b/repo"), None);
        assert_eq!(codex.cwd, "/acc/worktrees/1a2b/repo");
        assert_eq!(orphan_of(probe(Provider::Codex), 3, None, None).cwd, "/repo");
        assert_eq!(orphan_of(probe(Provider::Claude), 4, meta(""), None).cwd, "/repo");
    }

    /// A CLI that took itself off and was reaped is past signaling: its pid
    /// may be another process's by then, so neither the tree walk nor the
    /// killer is sent to it.
    #[test]
    fn a_reaped_cli_is_not_signaled_by_its_pid() {
        #[derive(Debug)]
        struct Reaped {
            signaled: Arc<AtomicBool>,
        }
        impl portable_pty::ChildKiller for Reaped {
            fn kill(&mut self) -> std::io::Result<()> {
                self.signaled.store(true, Ordering::SeqCst);
                Ok(())
            }
            fn clone_killer(&self) -> Box<dyn portable_pty::ChildKiller + Send + Sync> {
                Box::new(Reaped { signaled: Arc::clone(&self.signaled) })
            }
        }
        impl portable_pty::Child for Reaped {
            fn try_wait(&mut self) -> std::io::Result<Option<portable_pty::ExitStatus>> {
                Ok(Some(portable_pty::ExitStatus::with_exit_code(0)))
            }
            fn wait(&mut self) -> std::io::Result<portable_pty::ExitStatus> {
                Ok(portable_pty::ExitStatus::with_exit_code(0))
            }
            fn process_id(&self) -> Option<u32> {
                None
            }
            #[cfg(windows)]
            fn as_raw_handle(&self) -> Option<std::os::windows::io::RawHandle> {
                None
            }
        }
        let dir = scratch("reaped");
        let (mut session, quit) = fake_session_built("or-reaped", &dir.to_string_lossy(), true, None, Box::new(|_, _, _| {}));
        let signaled = Arc::new(AtomicBool::new(false));
        let child = Reaped { signaled: Arc::clone(&signaled) };
        session.child = Arc::new(Mutex::new(ChatExit::new(Box::new(child), "or-reaped", None, false)));
        assert!(matches!(shut_down(session, Duration::from_millis(50), Quit::Exit), Left::Gone));
        assert!(!signaled.load(Ordering::SeqCst));
        quit.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A start that fails leaves nothing under its id, wherever it fails.
    #[test]
    fn a_failed_start_gives_its_number_back() {
        let numbered = |id: &str| manager().generations.lock().unwrap().contains_key(id);
        capture::expect("or-unbuilt");
        let refused = crate::runtime::block_on(spawn(None, "or-unbuilt".into(), "acc", None, None, || Err("no launch".into())));
        assert_eq!(refused.err().as_deref(), Some("no launch"));
        assert!(!numbered("or-unbuilt"));
        // A start of the same id since keeps its own.
        let first = manager().next_generation("or-renumbered");
        let second = manager().next_generation("or-renumbered");
        manager().unnumber("or-renumbered", first);
        assert!(numbered("or-renumbered"));
        manager().unnumber("or-renumbered", second);
        assert!(!numbered("or-renumbered"));
    }

    /// Who is asked how (issue #137): Claude Code stopped by Luna (Quit, an
    /// update, a core's restart, an orphan's kill) gets a signal, which keeps
    /// its worktree; a deleted chat's gets the keys, its own exit, which
    /// removes a clean unnamed worktree as the person's Ctrl+C would. Codex
    /// removes none on exit and gets the keys either way.
    #[test]
    fn a_stopped_claude_code_is_signaled_and_a_deleted_one_given_the_keys() {
        assert_eq!(asked_by(Provider::Claude, Quit::Stop), Asked::Signal);
        assert_eq!(asked_by(Provider::Claude, Quit::Exit), Asked::Keys);
        assert_eq!(asked_by(Provider::Codex, Quit::Stop), Asked::Keys);
        assert_eq!(asked_by(Provider::Codex, Quit::Exit), Asked::Keys);
    }

    /// What `shut_down` writes into a session of `provider` ended for `quit`,
    /// its process going only by the hard kill at `grace`.
    fn sent_on_quit(id: &str, provider: Provider, quit: Quit, grace: Duration) -> Vec<u8> {
        let ending: Ending = Box::new(|_, _, _| {});
        let (mut session, _) = fake_session_built(id, "/nowhere", true, None, ending);
        session.provider = provider;
        let (tx, rx, written) = InputTx::new(id);
        session.input_tx = Arc::new(tx);
        let seen = std::thread::spawn(move || {
            let mut out = Vec::new();
            for input in rx {
                written.release(input.len());
                if let Input::Bytes(b) = input {
                    out.extend(b);
                }
            }
            out
        });
        assert!(matches!(shut_down(session, grace, quit), Left::Gone));
        seen.join().unwrap()
    }

    fn holds(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    /// A stopped Claude Code is sent no Ctrl+C and no Enter, the keys its
    /// worktree's removal comes with: on Windows the Ctrl+Break key event
    /// alone, elsewhere nothing (SIGTERM goes to its pid). A deleted one, and
    /// Codex either way, get Esc and the Ctrl+Cs.
    #[test]
    fn a_stop_sends_claude_code_no_quit_keys() {
        let grace = Duration::from_millis(100);
        let stopped = sent_on_quit("q-claude-stop", Provider::Claude, Quit::Stop, grace);
        assert!(!stopped.contains(&0x03) && !stopped.contains(&b'\r'), "{stopped:?}");
        #[cfg(windows)]
        assert_eq!(stopped, CTRL_BREAK);
        #[cfg(not(windows))]
        assert!(stopped.is_empty(), "{stopped:?}");
        let keyed = [
            ("q-claude-exit", Provider::Claude, Quit::Exit),
            ("q-codex-stop", Provider::Codex, Quit::Stop),
            ("q-codex-exit", Provider::Codex, Quit::Exit),
        ];
        for (id, provider, quit) in keyed {
            let sent = sent_on_quit(id, provider, quit, grace);
            assert!(sent.starts_with(b"\x1b") && holds(&sent, b"\x03\x03\x03"), "{id}: {sent:?}");
        }
    }

    /// A fake session of `provider` whose CLI says it is removing its
    /// worktree `said` after it is built (`Session::removing`, as the reader
    /// latches it), or never; and its flag of having quit, which the kill
    /// sets too.
    fn removing_session(id: &str, provider: Provider, said: Option<Duration>) -> (Session, Arc<AtomicBool>) {
        let ending: Ending = Box::new(|_, _, _| {});
        let (mut session, quit) = fake_session_built(id, "/nowhere", true, None, ending);
        session.provider = provider;
        if said.is_some_and(|after| after.is_zero()) {
            session.removing.store(true, Ordering::SeqCst);
        } else if let Some(after) = said {
            let removing = Arc::clone(&session.removing);
            std::thread::spawn(move || {
                std::thread::sleep(after);
                removing.store(true, Ordering::SeqCst);
            });
        }
        (session, quit)
    }

    /// Claude Code that says it is removing its worktree while it is asked
    /// to go is spared the kill at the grace and handed on to be let finish,
    /// by its keys or its signal alike. One that says nothing is killed at
    /// the grace, as before, and so is Codex whatever is latched: the line is
    /// Claude Code's alone.
    #[test]
    fn a_removal_said_is_spared_the_kill() {
        let grace = Duration::from_millis(400);
        // Off Windows the signal goes to a pid, which a fake has none of.
        let quits: &[Quit] = if cfg!(windows) { &[Quit::Exit, Quit::Stop] } else { &[Quit::Exit] };
        for &quit in quits {
            let (s, gone) = removing_session("q-rm-said", Provider::Claude, Some(Duration::from_millis(100)));
            let Left::Removing(s) = shut_down(s, grace, quit) else { panic!("{quit:?}: killed mid-removal") };
            assert!(!gone.load(Ordering::SeqCst), "{quit:?}: killed mid-removal");
            drop(s);
        }
        let (s, gone) = removing_session("q-rm-none", Provider::Claude, None);
        assert!(matches!(shut_down(s, grace, Quit::Exit), Left::Gone));
        assert!(gone.load(Ordering::SeqCst), "nothing said of a removal: killed at the grace");
        let (s, gone) = removing_session("q-rm-codex", Provider::Codex, Some(Duration::ZERO));
        assert!(matches!(shut_down(s, grace, Quit::Exit), Left::Gone));
        assert!(gone.load(Ordering::SeqCst), "Codex removes no worktree: killed at the grace");
    }

    /// A Claude Code already removing its worktree when Luna ends it (the
    /// person's own `/exit` just before Quit, or before a delete) is sent
    /// nothing: Ctrl+Break, like SIGTERM, stops 2.1.332 waiting for the
    /// removal, and Luna's keys would only be keys to it. It is let finish.
    #[test]
    fn a_removal_under_way_is_not_signaled() {
        for quit in [Quit::Stop, Quit::Exit] {
            let ending: Ending = Box::new(|_, _, _| {});
            let (mut session, gone) = fake_session_built("q-rm-before", "/nowhere", true, None, ending);
            session.removing.store(true, Ordering::SeqCst);
            let (tx, rx, written) = InputTx::new("q-rm-before");
            session.input_tx = Arc::new(tx);
            let seen = std::thread::spawn(move || {
                let mut out = Vec::new();
                for input in rx {
                    written.release(input.len());
                    if let Input::Bytes(b) = input {
                        out.extend(b);
                    }
                }
                out
            });
            let left = shut_down(session, Duration::from_millis(100), quit);
            assert!(matches!(left, Left::Removing(_)), "{quit:?}");
            assert!(!gone.load(Ordering::SeqCst), "{quit:?}: killed mid-removal");
            drop(left);
            assert_eq!(seen.join().unwrap(), b"", "{quit:?}: nothing sent");
        }
    }

    /// A removal let finish is listed (the window's notice, a core leaving
    /// and an update's stop go by it) until its CLI is gone and what follows
    /// has run; nothing ends it meanwhile.
    #[test]
    fn a_removal_let_finish_is_listed_until_its_cli_is_gone() {
        let id = "q-rm-out";
        let (s, quit) = removing_session(id, Provider::Claude, Some(Duration::ZERO));
        let (tx, rx) = std::sync::mpsc::channel();
        let counted = Outside::of(id, s.generation);
        see_removal_out(id, s, counted, Box::new(move |code| tx.send(code).unwrap()));
        let listed = || manager().removals_under_way().iter().any(|(r, _)| r == id);
        assert!(listed());
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err(), "nothing follows while it removes");
        assert!(!quit.load(Ordering::SeqCst), "not killed");
        assert!(counted_out(id), "a core leaving waits for it");
        quit.store(true, Ordering::SeqCst);
        // What a core leaving waits on; another test's session may be
        // counted too, which ends within its grace.
        manager().wait_for_removals(Duration::from_secs(20));
        assert!(!listed(), "still listed after its CLI was gone");
        rx.recv_timeout(Duration::ZERO).expect("what follows ran before it was unlisted");
    }

    /// Whether `id` is among what a core leaving waits for, and an update's
    /// stop refuses on (`PtyManager::pending`).
    fn counted_out(id: &str) -> bool {
        manager().pending().iter().any(|p| p.id == id)
    }

    fn in_the_map(id: &str) -> bool {
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).contains_key(id)
    }

    /// Waits up to ten seconds for `id` to be counted no longer.
    fn through(id: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while counted_out(id) {
            assert!(std::time::Instant::now() < deadline, "{id} still counted");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A Claude Code chat's session whose reader says its exit as it quits:
    /// one that says it removes its worktree 50 ms on (`removes`), and quits
    /// only when its flag is set; or one that quits 300 ms after the first
    /// thing it is sent, keys or Ctrl+Break alike, and at the kill.
    fn session_taken_out(id: &str, removes: bool) -> (Session, Arc<AtomicBool>) {
        let ending: Ending = Box::new(|id, generation, end| reader_exited(id, generation, Some(0), end));
        let (mut s, quit) = fake_session_built(id, "/nowhere", true, None, ending);
        s.provider = Provider::Claude;
        if removes {
            let removing = Arc::clone(&s.removing);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                removing.store(true, Ordering::SeqCst);
            });
        } else {
            let (tx, rx, written) = InputTx::new(id);
            s.input_tx = Arc::new(tx);
            let quits = Arc::clone(&quit);
            std::thread::spawn(move || {
                let mut asked = false;
                for input in rx {
                    written.release(input.len());
                    if !std::mem::replace(&mut asked, true) {
                        let quits = Arc::clone(&quits);
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(300));
                            quits.store(true, Ordering::SeqCst);
                        });
                    }
                }
            });
        }
        (s, quit)
    }

    /// Review item: a core leaving counted no removal in two moments, the
    /// session out of the map and not yet listed, and the list read before
    /// the delete's count fell; and the orphan line's Kill was never counted.
    /// Now a session is counted from before it leaves the map, under the
    /// same locks, until it is through, whatever ends it: a delete whose
    /// Claude Code is let finish removing its worktree, and a stop, as the
    /// orphan line's Kill makes. Looked at all the while from another thread
    /// as a core leaving looks (`PtyManager::pending`, under both locks): out
    /// of the map, it is counted at every look until what follows its end has
    /// run.
    #[test]
    fn a_session_taken_out_is_counted_at_every_moment_until_it_is_through() {
        for (quit, id) in [(Quit::Exit, "q-count-delete"), (Quit::Stop, "q-count-kill")] {
            let (s, gone) = session_taken_out(id, quit == Quit::Exit);
            manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), s);
            let done = Arc::new(AtomicBool::new(false));
            let stop = AtomicBool::new(false);
            std::thread::scope(|scope| {
                let looks = scope.spawn(|| {
                    let mut out = 0u64;
                    while !stop.load(Ordering::SeqCst) {
                        // In this order: out of the map it never comes back,
                        // and its `then` runs before it is counted no longer.
                        let in_map = in_the_map(id);
                        let counted = counted_out(id);
                        let through = done.load(Ordering::SeqCst);
                        if !in_map {
                            out += 1;
                            assert!(counted || through, "{quit:?}: out of the map, not counted, not through");
                        }
                    }
                    out
                });
                let then = Arc::clone(&done);
                let handed_on = manager().take_and_quit(id, quit, move || then.store(true, Ordering::SeqCst));
                if quit == Quit::Exit {
                    assert!(handed_on, "its removal let finish");
                    assert!(manager().removals_under_way().iter().any(|(r, _)| r == id), "listed as removing");
                    std::thread::sleep(Duration::from_millis(200));
                    assert!(counted_out(id), "counted while it removes");
                    gone.store(true, Ordering::SeqCst);
                } else {
                    assert!(!handed_on, "a stop that quits is gone");
                }
                through(id);
                stop.store(true, Ordering::SeqCst);
                let out = looks.join().unwrap();
                assert!(out > 0, "{quit:?}: looked at while out of the map");
            });
            assert!(done.load(Ordering::SeqCst), "{quit:?}: what follows its end ran");
        }
    }

    /// Review item: a removal still running at `REMOVAL_WAIT` was left
    /// running and unlisted, so a core leaving later closed its terminal
    /// mid-removal. It is said in the log and stays listed: a later core
    /// leaving waits for it again (`see_removals_out`), and so does the
    /// notice and an update's stop. Never killed.
    #[test]
    fn a_removal_past_its_wait_stays_listed_until_its_cli_is_gone() {
        let id = "q-rm-late";
        let (s, quit) = removing_session(id, Provider::Claude, Some(Duration::ZERO));
        let counted = Outside::of(id, s.generation);
        let (tx, rx) = std::sync::mpsc::channel();
        see_removal_out_within(id, s, counted, Box::new(move |code| tx.send(code).unwrap()), Duration::from_millis(100));
        std::thread::sleep(Duration::from_millis(500));
        assert!(manager().removals_under_way().iter().any(|(r, _)| r == id), "still listed past its wait");
        assert!(counted_out(id), "a core leaving waits for it again");
        assert!(!quit.load(Ordering::SeqCst), "not killed");
        assert!(rx.try_recv().is_err(), "nothing follows while it runs");
        quit.store(true, Ordering::SeqCst);
        through(id);
        rx.recv_timeout(Duration::ZERO).expect("what follows ran once it was gone");
    }

    /// Review item: past its grace, a deleted Claude Code was held off the
    /// kill only while a git was seen at the Enters, 1.5 s apart: one run
    /// between two of them was missed, and the hold let go with git still at
    /// work. Git is looked for every `GIT_SAMPLE` while it holds. Here git
    /// runs through the keys and the first look past the grace, then 300 ms
    /// at 2.5 s and at 4.5 s, between the Enters: held throughout, and let
    /// go `GIT_QUIET` after the last.
    #[test]
    fn past_its_grace_a_git_between_two_enters_still_holds_the_kill_off() {
        let ending: Ending = Box::new(|_, _, _| {});
        let (mut s, quit) = fake_session_built("q-git-pulses", "/nowhere", true, None, ending);
        s.provider = Provider::Claude;
        let began = std::time::Instant::now();
        let deadline = began + Duration::from_millis(100);
        let exited = || quit.load(Ordering::SeqCst);
        let wait = |until: std::time::Instant| {
            while !exited() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let git = || {
            let at = began.elapsed().as_millis();
            at < 1200 || (2500..2800).contains(&at) || (4500..4800).contains(&at)
        };
        ask_by_keys(&s, Quit::Exit, began, deadline, &exited, &wait, &git);
        let held = began.elapsed();
        assert!(held >= Duration::from_millis(4500), "let go at {held:?}, before git's last run");
        assert!(held < Duration::from_millis(4800) + GIT_QUIET + Duration::from_secs(1), "held at {held:?}, long after the last git");
    }

    /// Past its grace a deleted chat's Claude Code is held off the kill only
    /// while a git of its own runs, a moment between two of them allowed,
    /// and never past `REMOVAL_WAIT`.
    #[test]
    fn past_its_grace_a_deleted_claude_code_is_held_off_only_while_its_git_runs() {
        let t0 = std::time::Instant::now();
        let mut seen = None;
        assert!(!held_off(false, Duration::ZERO, || true, &mut seen, t0), "not a deleted Claude Code");
        assert!(!held_off(true, Duration::ZERO, || false, &mut seen, t0), "no git");
        assert!(held_off(true, Duration::ZERO, || true, &mut seen, t0));
        assert!(held_off(true, Duration::ZERO, || false, &mut seen, t0 + GIT_QUIET / 2), "between two of its commands");
        assert!(!held_off(true, Duration::ZERO, || false, &mut seen, t0 + GIT_QUIET), "quiet since");
        assert!(!held_off(true, REMOVAL_WAIT, || true, &mut seen, t0 + GIT_QUIET), "past the removal's own wait");
        for git in ["git", "git.exe", "GIT.EXE", r"C:\Program Files\Git\mingw64\bin\git.exe", "/usr/bin/git"] {
            assert!(is_git(git), "{git}");
        }
        for other in ["gitk.exe", "digit", "git-lfs.exe", "claude.exe"] {
            assert!(!is_git(other), "{other}");
        }
    }

    /// A reader that is not through in time says nothing at all: whatever it
    /// would say is about a session that has been taken.
    #[test]
    fn a_reader_not_through_in_time_says_nothing() {
        let end = ReaderEnd::default();
        assert!(!end.wait(Duration::from_millis(20)));
        let generation = manager().next_generation("dl-late");
        reader_exited("dl-late", generation, Some(1), &end);
        assert_eq!(said::at("exit dl-late"), None);
        assert!(end.wait(Duration::ZERO), "through all the same");
    }

    #[test]
    fn a_codex_overlay_preserves_the_count_until_the_composer_is_visible() {
        let id = "dr-codex-unreadable";
        let terminal = notice_terminal(id, Provider::Codex, true);
        terminal.show_output("\x1b[?1049h\x1b[?25l\x1b[H› ");
        assert_eq!(manager().has_draft_at(id, 30_000), Some(true));
        terminal.show_output("\x1b[?25h");
        assert_eq!(manager().has_draft_at(id, 90_000), Some(true));
        assert_eq!(manager().draft_count(id), 1);
        assert!(!manager().at_prompt(id));
        terminal.show_output("\x1b[?1049l\x1b[2;1H\x1b[K› ");
        assert!(manager().can_type(id));
        assert_eq!(manager().draft_count(id), 0);
    }

    #[test]
    fn a_scrolled_codex_draft_keeps_its_count_when_only_blank_lines_show() {
        let id = "dr-codex-scrolled";
        let terminal = notice_terminal(id, Provider::Codex, true);
        let rule = "─".repeat(100);
        for mark in ["»", "›"] {
            for (row, arrow) in [(4, "↑"), (6, "↓")] {
                terminal.show_output(&format!(
                    "\x1b[2J\x1b[3;1H{rule}\x1b[4;1H\x1b[1m{mark}\x1b[m\x1b[{row};100H\x1b[2m{arrow}\x1b[m\x1b[7;1H{rule}\x1b[4;3H"
                ));
                assert_eq!(manager().composer(id), None);
                assert!(!manager().can_type(id));
                assert_eq!(manager().draft_count(id), 1);
            }
        }
    }

    #[test]
    fn a_blank_ultra_mark_never_clears_the_draft_count() {
        let id = "dr-codex-ultra";
        let terminal = notice_terminal(id, Provider::Codex, true);
        terminal.show_output("\x1b[2J\x1b[4;1H\x1b[1m» \x1b[m\x1b[4;3H");
        assert_eq!(manager().has_draft_at(id, 90_000), Some(true));
        assert!(!manager().can_type(id));
        assert_eq!(manager().draft_count(id), 1);
        terminal.show_output("\x1b[2mAsk Codex to do anything\x1b[m\x1b[4;3H");
        assert!(manager().can_type(id));
        assert_eq!(manager().draft_count(id), 0);
    }

    #[test]
    fn a_readable_draft_still_holds_at_the_recheck() {
        let id = "dr-codex-typed";
        let terminal = notice_terminal(id, Provider::Codex, false);
        write_session(id.into(), "draft".into(), None).unwrap();
        terminal.input.recv().unwrap();
        terminal.typed_at(1_000);
        assert_eq!(manager().has_draft_at(id, 1_000), Some(true));
        terminal.show_output("\x1b[5;1H──────\x1b[6;1H› draft\x1b[7;1H──────\x1b[6;8H");
        assert_eq!(manager().has_draft_at(id, 3_000), Some(true));
        terminal.show_output("\x1b[?25l\x1b[6;1H\x1b[K› ");
        assert_eq!(manager().has_draft_at(id, 90_000), Some(true));
        assert_eq!(manager().draft_count(id), 5);
        write_session(id.into(), "\x17".into(), None).unwrap();
        terminal.typed_at(91_000);
        assert_eq!(manager().draft_count(id), 5, "Ctrl+W deletes a word the keys cannot count");
        terminal.show_output("\x1b[?20");
        assert!(!manager().can_type(id));
        terminal.show_output("26h\x1b[?25h\x1b[6;1H\x1b[K› \x1b[2mAsk Codex to do anything\x1b[0m\x1b[6;3H");
        assert_eq!(manager().has_draft_at(id, 93_000), Some(true));
        assert!(!manager().at_prompt(id));
        terminal.show_output("\x1b[?2026l");
        assert_eq!(manager().has_draft_at(id, 94_000), Some(false));
        assert_eq!(manager().draft_count(id), 0);
    }

    /// The prompt of `provider` between its rules, `text` in it, as a CLI
    /// that has the terminal draws it. `focused`: with its cursor, which
    /// Claude Code hides in a pane without the focus.
    fn prompt_on_screen(provider: Provider, text: &str, focused: bool) -> String {
        let rule = "─".repeat(100);
        let (mark, shown) = match provider {
            Provider::Claude => ("❯", text),
            Provider::Codex if text.is_empty() => ("›", "\x1b[2mAsk Codex to do anything\x1b[m"),
            Provider::Codex => ("›", text),
        };
        let cursor = if focused { format!("\x1b[?25h\x1b[4;{}H", 3 + text.len()) } else { "\x1b[?25l".into() };
        format!("\x1b[?2004h\x1b[2J\x1b[3;1H{rule}\x1b[4;1H{mark} {shown}\x1b[5;1H{rule}{cursor}")
    }

    /// The line each CLI draws while the editor has the prompt, where it does.
    fn editor_line(provider: Provider) -> &'static str {
        match provider {
            Provider::Codex => "\x1b[8;3H\x1b[1mSave and close external editor to continue.\x1b[m\x1b[4;3H",
            Provider::Claude => "\x1b[4;1H\x1b[K    Save and close the editor to continue…\x1b[?25l",
        }
    }

    /// While the prompt is open in the person's editor nothing is typed over
    /// it: Codex loses what comes, Claude Code sends it along with the prompt.
    /// What comes back from the editor is a draft no key was typed for.
    #[test]
    fn a_prompt_open_in_the_editor_holds_and_what_comes_back_is_a_draft() {
        for (provider, id) in [(Provider::Codex, "dr-codex-editor"), (Provider::Claude, "dr-claude-editor")] {
            let terminal = notice_terminal(id, provider, false);
            terminal.show_output(&prompt_on_screen(provider, "", true));
            assert!(manager().can_type(id), "{id}");
            write_session(id.into(), "\x07".into(), None).unwrap();
            terminal.typed_at(1_000);
            // Slow to draw: its prompt still stands there, empty.
            for now in [1_100, 1_000 + 9_000] {
                assert_eq!(manager().has_draft_at(id, now), Some(true), "{id}: before the CLI has drawn anything");
            }
            // The line alone, as from a CLI that kept the terminal.
            terminal.show_output(editor_line(provider));
            for now in [1_100, 60_000] {
                assert_eq!(manager().has_draft_at(id, now), Some(true), "{id}");
            }
            // As both go on: off the terminal, Claude Code with a blank screen
            // left to the editor, the cursor on.
            terminal.show_output("\x1b[?2004l");
            if provider == Provider::Claude {
                terminal.show_output("\x1b[m\x1b[?25h\x1b[2J\x1b[H");
            }
            assert_eq!(manager().has_draft_at(id, 80_000), Some(true), "{id}: a blank screen");
            // An editor in the terminal takes pastes of its own.
            terminal.show_output("\x1b[?2004h\x1b[2J\x1b[H~\r\n~\r\n");
            assert_eq!(manager().has_draft_at(id, 85_000), Some(true), "{id}: the editor's screen");
            assert!(!manager().can_type(id) && !manager().at_prompt(id), "{id}");
            terminal.show_output(&prompt_on_screen(provider, "from the editor", true));
            assert_eq!(manager().has_draft_at(id, 90_000), Some(true), "{id}");
            assert_eq!(manager().draft_count(id), 15, "{id}");
            terminal.show_output(&prompt_on_screen(provider, "", true));
            assert_eq!(manager().has_draft_at(id, 120_000), Some(false), "{id}: sent or cleared");
        }
    }

    /// Bound to another key by the person, the editor is no key of Luna's
    /// list: the CLI letting go of the terminal tells, also to the first look
    /// after the editor is gone again.
    #[test]
    fn a_prompt_opened_in_the_editor_by_a_key_of_ones_own_holds_too() {
        for (provider, id) in [(Provider::Codex, "dr-codex-rebound"), (Provider::Claude, "dr-claude-rebound")] {
            let terminal = notice_terminal(id, provider, false);
            terminal.show_output(&prompt_on_screen(provider, "", true));
            assert!(manager().can_type(id), "{id}");
            write_session(id.into(), "\x0f".into(), None).unwrap();
            terminal.typed_at(1_000);
            // Its old prompt still on the screen, and no line said.
            terminal.show_output("\x1b[?2004l");
            for now in [1_100, 600_000] {
                assert_eq!(manager().has_draft_at(id, now), Some(true), "{id}");
            }
            assert!(!manager().can_type(id) && !manager().at_prompt(id), "{id}");
            terminal.show_output(&prompt_on_screen(provider, "", true));
            assert!(manager().can_type(id), "{id}: closed with nothing in it, at once");
            // Come and gone between two looks.
            terminal.show_output("\x1b[?2004l");
            terminal.show_output(&prompt_on_screen(provider, "from the editor", true));
            assert!(!manager().can_type(id), "{id}");
            assert_eq!(manager().draft_count(id), 15, "{id}");
        }
    }

    /// A key that opened nothing holds for a while, not until the person
    /// comes back to the pane.
    #[test]
    fn a_hold_for_an_editor_ends_without_the_panes_focus() {
        let id = "dr-claude-stale";
        let terminal = notice_terminal(id, Provider::Claude, false);
        terminal.show_output(&prompt_on_screen(Provider::Claude, "", false));
        write_session(id.into(), "\x07".into(), None).unwrap();
        terminal.typed_at(1_000);
        assert_eq!(manager().has_draft_at(id, 5_000), Some(true));
        assert_eq!(manager().composer(id), None, "nothing to read by the cursor");
        assert_eq!(manager().has_draft_at(id, 12_000), Some(false));
        // One that opened, sent since, with the pane never looked at again.
        write_session(id.into(), "\x07".into(), None).unwrap();
        terminal.typed_at(20_000);
        terminal.show_output("\x1b[?2004l\x1b[2J");
        assert_eq!(manager().has_draft_at(id, 90_000), Some(true));
        terminal.show_output(&prompt_on_screen(Provider::Claude, "from the editor", false));
        assert_eq!(manager().has_draft_at(id, 95_000), Some(true), "still there");
        terminal.show_output(&prompt_on_screen(Provider::Claude, "", false));
        assert_eq!(manager().has_draft_at(id, 99_000), Some(false));
        assert_eq!(manager().has_draft_at(id, 99_100), Some(false), "and stays over");
    }

    /// Pressed on a question the CLI asks, the key opens nothing, and the
    /// prompt that would say so is covered for as long as the question
    /// stands: an answer to it must not wait for that.
    #[test]
    fn a_key_for_the_editor_pressed_in_a_dialog_does_not_hold_its_answer() {
        for (provider, id) in [(Provider::Codex, "dr-codex-dialog"), (Provider::Claude, "dr-claude-dialog")] {
            let terminal = notice_terminal(id, provider, false);
            terminal.show_output(&prompt_on_screen(provider, "", true));
            let dialog = "\x1b[2J\x1b[3;1HWhich one?\x1b[4;1H❯ 1. This\x1b[5;1H  2. That\x1b[?25l";
            terminal.show_output(dialog);
            write_session(id.into(), "\x07".into(), None).unwrap();
            terminal.typed_at(1_000);
            assert_eq!(manager().has_draft_at(id, 10_500), Some(true), "{id}: it may yet open");
            for now in [11_000, 11_100, 600_000] {
                assert_ne!(manager().has_draft_at(id, now), Some(true), "{id}");
            }
            assert!(!manager().has_draft(id) && !manager().may_be_in_editor(id), "{id}");
            // Opened late all the same: the CLI's own word still counts.
            terminal.show_output("\x1b[?2004l");
            assert_eq!(manager().has_draft_at(id, 700_000), Some(true), "{id}");
            assert!(manager().may_be_in_editor(id), "{id}");
        }
    }

    /// The line in a reply, or in what is typed, is not the CLI's own.
    #[test]
    fn a_reply_that_quotes_the_editors_line_holds_nothing() {
        for (provider, id) in [(Provider::Codex, "dr-codex-quote"), (Provider::Claude, "dr-claude-quote")] {
            let terminal = notice_terminal(id, provider, false);
            let says = match provider {
                Provider::Codex => "Save and close external editor to continue.",
                Provider::Claude => "Save and close the editor to continue…",
            };
            let prompt = prompt_on_screen(provider, "", true);
            terminal.show_output(&prompt);
            for at in [1, 2, 7] {
                // Under the prompt only the CLI's bold one counts.
                terminal.show_output(&format!("\x1b7\x1b[{at};1H  {says}\x1b8"));
            }
            terminal.show_output("\x1b7\x1b[2;1H\x1b[1m  Save and close external editor to continue.\x1b[m\x1b8");
            assert!(manager().can_type(id), "{id}");
            assert_eq!(manager().composer(id).map(|c| c.text), Some(String::new()), "{id}");
        }
    }

    #[test]
    fn esc_esc_clears_a_claude_draft_between_the_rules() {
        let id = "dr-claude-esc";
        let terminal = notice_terminal(id, Provider::Claude, false);
        write_session(id.into(), "draft191".into(), None).unwrap();
        terminal.typed_at(1_000);
        terminal.show_output("\x1b[27;1H──────\x1b[28;1H❯ draft191\x1b[29;1H──────\x1b[28;11H");
        write_session(id.into(), "\x1b".into(), None).unwrap();
        terminal.show_output("\x1b[26;81Hesc again to clear\x1b[28;11H");
        assert_eq!(manager().has_draft_at(id, 3_000), Some(true));
        write_session(id.into(), "\x1b".into(), None).unwrap();
        assert_eq!(manager().draft_count(id), 8);
        terminal.show_output("\x1b[26;1H\x1b[K\x1b[28;1H\x1b[K❯ \x1b[2mTry \"how does <filepath> work?\"\x1b[m\x1b[28;3H");
        assert_eq!(manager().has_draft_at(id, 4_000), Some(false));
        assert_eq!(manager().draft_count(id), 0);
    }

    /// A Codex composer holding a line recalled from history (Up, Ctrl+R) is a
    /// draft though no key was typed in it; an empty one, its placeholder
    /// dim, is none. Claude Code's is asked only on the keys' word.
    #[test]
    fn a_draft_recalled_into_codex_s_composer_is_found_by_the_screen_with_no_typing() {
        let id = "dr-codex-recall";
        let quit = fake_session(id, "/nowhere", PROMPT);
        let show = |provider: Provider, composer: &str| {
            let mut sessions = manager().sessions.lock().unwrap_or_else(|e| e.into_inner());
            let s = sessions.get_mut(id).unwrap();
            s.provider = provider;
            // The screen as the Codex TUI draws it: the conversation, the
            // composer on its `›` row, the status line under it.
            let rule = "─".repeat(100);
            let screen = format!(
                "\x1b[2J\x1b[2;1H\x1b[2m› \x1b[22mReply with just OK.\x1b[5;1H{rule}\x1b[6;1H› {composer}\
                 \x1b[7;1H{rule}\x1b[8;1H  GPT-6.1-Sol low · C:\\src\x1b[6;3H"
            );
            let mut scrollback = s.scrollback.lock().unwrap_or_else(|e| e.into_inner());
            scrollback.bytes.extend(screen.as_bytes());
            scrollback.written += screen.len() as u64;
        };
        // Nothing typed, an empty composer with its placeholder.
        show(Provider::Codex, "\x1b[2mAsk Codex to do anything\x1b[22m");
        assert!(!manager().has_draft(id));
        // Nothing typed, a recalled line in it: held for.
        show(Provider::Codex, "fix the build");
        assert!(manager().has_draft(id), "the screen says there is one");
        assert!(manager().draft_count(id) > 0, "and the count follows it");
        // Claude Code, count zero: the screen is not asked.
        manager().set_draft(id, 0);
        show(Provider::Claude, "fix the build");
        assert!(!manager().has_draft(id));
        quit.store(true, Ordering::SeqCst);
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    #[test]
    fn a_session_running_after_a_stop_leaves_the_chats_frozen_until_it_is_called_off() {
        let _alone = crate::agents::stops_for_test();
        stop_with(|| 0).unwrap();
        let quit = fake_session("fz-escaped", "/nowhere", PROMPT);
        assert!(manager().live_count() > 0);
        assert!(crate::agents::chats_frozen(), "frozen with a session running");
        update_called_off();
        assert!(!crate::agents::chats_frozen(), "lifted with the update called off");
        quit.store(true, Ordering::SeqCst);
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).remove("fz-escaped");
    }

    /// An update's stop as `stop_all_sessions` runs it, over the test's
    /// pane only and with a short grace, the pane confirmed for it.
    fn update_stop_of(id: &'static str, launch_wait: Duration) -> usize {
        update_stop_confirmed(id, launch_wait, &[id.to_owned()]).unwrap()
    }

    /// `update_stop_of`, with what the person confirmed stopping.
    fn update_stop_confirmed(id: &'static str, launch_wait: Duration, confirmed: &[String]) -> Result<usize, String> {
        let look = || (manager().live_ids().into_iter().filter(|i| i == id).collect(), ());
        let since = crate::agents::update_call_offs();
        stopped_for_update(None, since, launch_wait, confirmed, look, |()| manager().shut_down_of(&|i| i == id, Duration::from_millis(500)))
    }

    /// An update's stop of nothing listed, asked now, running `stop`.
    fn stop_with(stop: impl FnOnce() -> usize) -> Result<usize, String> {
        stopped_for_update(None, crate::agents::update_call_offs(), Duration::ZERO, &[], || (Vec::new(), ()), |()| stop())
    }

    /// A pane as a launch has it before it registers, and the flag its
    /// CLI sets when asked to quit (not by the hard kill). A Codex pane: the
    /// keys ask it on every platform, where a stopped Claude Code is
    /// signaled instead (`asked_by`), by its pid off Windows.
    fn a_pane(id: &str) -> (Session, Arc<AtomicBool>) {
        let asked = Arc::new(AtomicBool::new(false));
        let ending: Ending = Box::new(|id, generation, end| reader_exited(id, generation, Some(0), end));
        let (mut session, _) = fake_session_built(id, "/nowhere", true, Some(Arc::clone(&asked)), ending);
        session.provider = Provider::Codex;
        (session, asked)
    }

    /// A pane's launch under way as an update's stop begins (let in by the
    /// gate, not registered yet): the stop waits for it before its snapshot
    /// and stops it with the rest. A launch asked for once the stop has
    /// begun is refused before anything of it is built, both CLIs' alike
    /// (`spawn`). The gate stays closed past the stop, for the install.
    #[test]
    fn a_pane_launch_racing_the_update_stop_is_stopped_with_the_rest() {
        let _alone = crate::agents::stops_for_test();
        let (id, later) = ("sg-race", "sg-race-later");
        crate::starts::under_update_for_test(id);
        crate::starts::under_update_for_test(later);
        let launching = crate::starts::launching(id).expect("open");
        let (session, asked) = a_pane(id);
        std::thread::scope(|s| {
            let stop = s.spawn(|| update_stop_of(id, Duration::from_secs(30)));
            while crate::starts::open(id) {
                std::thread::yield_now();
            }
            capture::expect(later);
            let refused =
                crate::runtime::block_on(spawn(None, later.into(), "acc", None, None, || panic!("nothing of a refused launch is built")));
            assert!(refused.err().unwrap().starts_with(crate::starts::UPDATING));
            assert!(capture::take(later).is_none(), "no launch was built");
            std::thread::sleep(Duration::from_millis(50));
            assert!(!stop.is_finished(), "the stop waits for the launch under way");
            assert_eq!(manager().register(id, &launching, session), Ok(()));
            drop(launching);
            assert_eq!(stop.join().unwrap(), 1, "the late pane was in the snapshot");
        });
        assert!(asked.load(Ordering::SeqCst), "and was asked to quit, not killed");
        assert!(!manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).contains_key(id));
        assert!(!crate::starts::open(id), "closed until the install or a call-off");
        update_called_off();
        assert!(crate::starts::open(id), "a call-off opens it");
    }

    /// A launch that outlasts the stop's wait is a CLI started that would
    /// register as a session nobody was asked about, whose id the stop
    /// cannot know yet: the stop is refused, whatever was confirmed, the
    /// update called off and the gate open again, and the pane registers
    /// and runs on as it would have, not asked to quit.
    #[test]
    fn a_pane_launch_that_outlasts_the_update_stops_wait_refuses_the_stop() {
        let _alone = crate::agents::stops_for_test();
        let id = "sg-outlasts";
        crate::starts::under_update_for_test(id);
        let launching = crate::starts::launching(id).expect("open");
        let (session, asked) = a_pane(id);
        assert_eq!(update_stop_confirmed(id, Duration::from_millis(10), &[id.to_owned()]), Err(UNCONFIRMED.to_owned()));
        assert!(luna_window::panels::refusal(UNCONFIRMED), "the window knows it by its words");
        assert!(crate::starts::open(id), "the gate is open again");
        assert!(!crate::agents::chats_frozen() && !crate::agents::stopped_for_update(), "the update is off");
        assert_eq!(manager().register(id, &launching, session), Ok(()));
        drop(launching);
        assert!(!asked.load(Ordering::SeqCst), "not asked to quit");
        assert!(manager().alive(id), "it runs on");
        manager().shut_down_of(&|i| i == id, Duration::from_millis(500));
    }

    /// The panel said nothing stops (none ran, or the sessions keep
    /// running), and a pane's launch let in before the gate closed registers
    /// as the stop seals the launches: the stop sees it and refuses, having
    /// stopped nothing, and the update is called off, the gate open again.
    /// Confirmed, the same pane is stopped (`a_pane_launch_racing_...`).
    #[test]
    fn a_stop_refuses_a_session_its_confirmation_did_not_count() {
        let _alone = crate::agents::stops_for_test();
        let id = "sg-unconfirmed";
        crate::starts::under_update_for_test(id);
        let launching = crate::starts::launching(id).expect("open");
        let (session, asked) = a_pane(id);
        std::thread::scope(|s| {
            let stop = s.spawn(|| update_stop_confirmed(id, Duration::from_secs(30), &["sg-other".to_owned()]));
            while crate::starts::open(id) {
                std::thread::yield_now();
            }
            std::thread::sleep(Duration::from_millis(50));
            assert!(!stop.is_finished(), "the stop waits for the launch under way");
            assert_eq!(manager().register(id, &launching, session), Ok(()));
            drop(launching);
            assert_eq!(stop.join().unwrap(), Err(UNCONFIRMED.to_owned()));
        });
        assert!(!asked.load(Ordering::SeqCst), "nothing was stopped");
        assert!(manager().alive(id), "the pane runs on");
        assert!(crate::starts::open(id), "the gate is open again");
        assert!(!crate::agents::chats_frozen() && !crate::agents::stopped_for_update(), "the update is off");
        manager().shut_down_of(&|i| i == id, Duration::from_millis(500));
    }

    /// A stop that panics opens the gate and lifts the freeze at once: no
    /// update follows a stop that failed, and nothing would start until a
    /// window of this build came again.
    #[test]
    fn a_stop_that_panics_opens_the_gate_again() {
        let _alone = crate::agents::stops_for_test();
        let id = "sg-panics";
        crate::starts::under_update_for_test(id);
        let failed = std::panic::catch_unwind(|| {
            stop_with(|| {
                assert!(!crate::starts::open(id), "closed while it stops");
                panic!("the stop failed")
            })
        });
        assert!(failed.is_err());
        assert!(crate::starts::open(id));
        assert!(crate::starts::launching(id).is_ok());
        assert!(!crate::agents::chats_frozen());
        assert!(!crate::agents::stopped_for_update());
    }

    /// What is pending of this test's own, out of every test's.
    fn pending_of(prefix: &'static str) -> impl Fn() -> Vec<super::super::Pending> {
        move || manager().pending().into_iter().filter(|p| p.id.starts_with(prefix)).collect()
    }

    /// An update's stop of nothing, asked now, refusing on what `pending`
    /// gives.
    fn update_stop_of_nothing(pending: &dyn Fn() -> Vec<super::super::Pending>) -> Result<usize, String> {
        update_stop(None, crate::agents::update_call_offs(), Duration::ZERO, &[], pending, || (Vec::new(), ()), |()| 0)
    }

    /// Review item: both of an update's looks went by the removals under way
    /// alone, so a delete whose Claude Code was still being asked to quit,
    /// about to begin a removal, let the installer go ahead. An update asked
    /// while one is is refused before anything is stopped or frozen, naming
    /// it; so is one while Claude Code removes a worktree; and once neither
    /// is, it goes ahead.
    #[test]
    fn an_update_is_refused_while_a_delete_is_asked_or_a_removal_runs() {
        let _alone = crate::agents::stops_for_test();
        let pending = pending_of("q-up-asked");
        let id = "q-up-asked";
        let asked = Outside::of(id, manager().next_generation(id));
        let why = update_stop_of_nothing(&pending).expect_err("refused while a delete is asked");
        assert!(why.contains("q-up-asked to finish quitting"), "{why}");
        assert!(!crate::agents::chats_frozen(), "nothing frozen");
        assert!(!crate::agents::stopped_for_update(), "nothing stopped");
        asked.removing();
        let why = update_stop_of_nothing(&pending).expect_err("refused while it removes");
        assert!(why.contains("Claude Code to finish removing the worktree of q-up-asked"), "{why}");
        assert!(!crate::agents::chats_frozen() && !crate::agents::stopped_for_update());
        drop(asked);
        assert_eq!(update_stop_of_nothing(&pending), Ok(0), "nothing pending: the stop goes ahead");
        update_called_off();
    }

    /// Review item: an update's second look, after the sessions' stop, had a
    /// test only for a removal listed before it began. Here Claude Code says
    /// it removes its worktree once the first look has passed (the person's
    /// `/exit`, landing as the stop begins): the stop sends it nothing and
    /// lets it finish, and the update is called off, naming it, the chats'
    /// ties thawed and the start gate open again.
    #[test]
    fn a_removal_begun_as_the_update_stops_the_sessions_calls_the_update_off() {
        let _alone = crate::agents::stops_for_test();
        let id = "q-up-begun";
        crate::starts::under_update_for_test(id);
        let pending = pending_of(id);
        let ending: Ending = Box::new(|id, generation, end| reader_exited(id, generation, Some(0), end));
        let (mut s, gone) = fake_session_built(id, "/nowhere", true, None, ending);
        s.provider = Provider::Claude;
        let latch = Arc::clone(&s.removing);
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), s);
        let look = || {
            assert!(pending().is_empty(), "the first look found nothing");
            latch.store(true, Ordering::SeqCst);
            (vec![id.to_string()], ())
        };
        let stopped = update_stop(None, crate::agents::update_call_offs(), Duration::ZERO, &[id.to_string()], &pending, look, |()| {
            manager().shut_down_of(&|i| i == id, Duration::from_millis(500))
        });
        let why = stopped.expect_err("called off");
        assert!(why.contains("Claude Code to finish removing the worktree of q-up-begun"), "{why}");
        assert!(!gone.load(Ordering::SeqCst), "its removal is not cut");
        assert!(!crate::agents::chats_frozen(), "the update is called off");
        assert!(crate::starts::open(id), "and the start gate open again");
        gone.store(true, Ordering::SeqCst);
        through(id);
    }

    /// The window's word that the update is off, said while the sessions
    /// are still being stopped for it (by a page script, say: the window's
    /// install starts only once the stop has returned), leaves the chats'
    /// ties frozen until the stop returns, and lifts the freeze then.
    #[test]
    fn an_update_called_off_while_its_sessions_are_stopped_waits_for_the_stop() {
        let _alone = crate::agents::stops_for_test();
        let stopped = stop_with(|| {
            update_called_off();
            assert!(crate::agents::chats_frozen(), "the freeze holds while they are stopped");
            3
        });
        assert_eq!(stopped, Ok(3));
        assert!(!crate::agents::chats_frozen(), "lifted as the stop returned");
    }

    /// An exit said for a session whose chat has a start under way since, or
    /// was taken and let go, is not said: the registry's exit and the pane's
    /// event would land on the session after it. The current one's is, with
    /// its spawn number.
    #[test]
    fn an_exit_said_late_lands_on_no_later_session() {
        let id = "dl-gen";
        let old = manager().next_generation(id);
        // A start of the chat has begun; its session is not in the map yet.
        let new = manager().next_generation(id);
        reader_exited(id, old, Some(3), &ReaderEnd::default());
        assert_eq!(said::at(&format!("exit {id}")), None, "the old session's exit was not said");
        let told = || crate::emit::sent_for_test("pty://exit").into_iter().filter(|e| e["id"] == id).collect::<Vec<_>>();
        assert!(told().is_empty());
        reader_exited(id, new, Some(0), &ReaderEnd::default());
        assert_eq!(told(), [serde_json::json!({ "id": id, "code": 0, "generation": new })]);
        // Taken and let go (a kill's wait over): said already, it is not said
        // again, by the taker or after.
        manager().retire(id, new, Some(0));
        reader_exited(id, new, Some(0), &ReaderEnd::default());
        assert_eq!(told().len(), 1);
    }

    /// A kill of a session whose reader, held, has its word that the
    /// session exited said or not by the kill's end, and is let through
    /// after it, if it was held: what the window was told of `id`'s exit as
    /// the kill returned, with a reader still held by then held all along,
    /// and once the reader is through; and the session's spawn number.
    fn kill_with_a_held_reader(
        id: &'static str,
        saying: bool,
        through_first: bool,
    ) -> (Vec<serde_json::Value>, Vec<serde_json::Value>, u64) {
        let dir = scratch(id);
        let (quit, reader) = held_session(id, &dir.to_string_lossy(), saying);
        let generation = manager().sessions.lock().unwrap_or_else(|e| e.into_inner())[id].generation;
        let told = || crate::emit::sent_for_test("pty://exit").into_iter().filter(|e| e["id"] == id).collect::<Vec<_>>();
        let killing = std::thread::spawn(move || crate::runtime::block_on(kill_session(None, id.into())));
        taken(id);
        quit.store(true, Ordering::SeqCst);
        reader.at_end.recv().unwrap();
        if through_first {
            reader.go.send(()).unwrap();
            reader.through.recv().unwrap();
        }
        killing.join().unwrap().unwrap();
        let at_the_kills_end = told();
        if !through_first {
            reader.go.send(()).unwrap();
            reader.through.recv().unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
        (at_the_kills_end, told(), generation)
    }

    /// A kill whose session's reader has not begun to say the exit by the
    /// end of its wait says it itself: the pane, or the login window, learns
    /// the session is gone, from the kill, the reader still held; and the
    /// reader coming through after says nothing.
    #[test]
    fn a_kill_past_its_wait_says_the_exit_for_a_reader_not_begun() {
        let (by_the_kill, told, generation) = kill_with_a_held_reader("dl-reader-stuck", false, false);
        let exit = serde_json::json!({ "id": "dl-reader-stuck", "code": 0, "generation": generation });
        assert_eq!(by_the_kill, std::slice::from_ref(&exit), "said by the kill");
        assert_eq!(told, [exit], "and by nobody after");
    }

    /// A reader in the middle of saying the exit as the kill's wait ends,
    /// and its word coming after the kill's: said once, by the kill.
    #[test]
    fn a_reader_saying_the_exit_after_the_kill_said_it_says_nothing() {
        let (by_the_kill, told, generation) = kill_with_a_held_reader("dl-reader-late", true, false);
        let exit = serde_json::json!({ "id": "dl-reader-late", "code": 0, "generation": generation });
        assert_eq!(by_the_kill, std::slice::from_ref(&exit), "said by the kill");
        assert_eq!(told, [exit], "and by nobody after");
    }

    /// A reader that said the exit before the kill came to say it: said
    /// once, by the reader.
    #[test]
    fn a_kill_after_the_reader_said_the_exit_says_nothing() {
        let (by_then, told, generation) = kill_with_a_held_reader("dl-reader-first", true, true);
        let exit = serde_json::json!({ "id": "dl-reader-first", "code": 0, "generation": generation });
        assert_eq!((by_then, told), (vec![exit.clone()], vec![exit]));
    }

    /// Keys a session does not take, sent as the window sends them (a send
    /// through `corecmd::dispatch` whose answer nobody reads), are refused,
    /// and the window hears so once; the core's answer to a cursor query
    /// still goes in.
    #[test]
    fn keys_a_session_does_not_take_reach_the_window_as_an_event() {
        let id = "dl-stuck";
        let quit = fake_session(id, "/nowhere", Fake { drains: false, ..PROMPT });
        let chunk = "k".repeat(1024 * 1024);
        let sent: Vec<bool> =
            (0..10).map(|_| crate::corecmd::dispatch("write_session", serde_json::json!({ "id": id, "data": chunk })).is_ok()).collect();
        assert!(sent.iter().take(8).all(|ok| *ok) && !sent[8] && !sent[9], "{sent:?}");
        let told: Vec<_> = crate::emit::sent_for_test("pty://input-refused").into_iter().filter(|e| e["id"] == id).collect();
        assert_eq!(told.len(), 1, "once a stretch: {told:?}");
        assert_eq!(told[0]["waitingKb"], 8 * 1024);
        let sessions = manager().sessions.lock().unwrap_or_else(|e| e.into_inner());
        assert!(sessions[id].input_tx.reply(b"\x1b[1;1R".to_vec()).is_ok(), "a cursor answer goes whatever waits");
        drop(sessions);
        quit.store(true, Ordering::SeqCst);
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    /// The native window's terminal answers the program's queries itself and
    /// says so (`reply`): an OSC color or a size report is not a person
    /// typing, and starts no draft; the same bytes as keys would.
    #[test]
    fn a_reply_from_the_windows_terminal_is_not_typing() {
        let id = "dl-reply";
        let quit = fake_session(id, "/nowhere", PROMPT);
        let counts = || {
            let sessions = manager().sessions.lock().unwrap_or_else(|e| e.into_inner());
            let s = &sessions[id];
            (s.typed_ms.load(Ordering::Relaxed), s.draft.load(Ordering::Relaxed))
        };
        for data in ["\x1b]11;rgb:ffff/ffff/ffff\x1b\\", "\x1b[8;30;100t", "\x1b[?62;22c", "\x1b[?997;1n"] {
            let sent = crate::corecmd::dispatch("write_session", serde_json::json!({ "id": id, "data": data, "reply": true }));
            assert!(sent.is_ok(), "{data:?}: {sent:?}");
            assert_eq!(counts(), (0, 0), "{data:?}");
        }
        // Without it, as the page sends everything: the color's digits count
        // as a draft, the size report as typing.
        for data in ["\x1b]11;rgb:ffff/ffff/ffff\x1b\\", "\x1b[8;30;100t"] {
            crate::corecmd::dispatch("write_session", serde_json::json!({ "id": id, "data": data })).unwrap();
        }
        let (typed, draft) = counts();
        assert!(typed > 0 && draft > 0, "{:?}", counts());
        quit.store(true, Ordering::SeqCst);
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    /// What alacritty_terminal answers, and the focus reports, are taken
    /// for answers; keys, a paste, a query, an answer with more after it or
    /// cut short, another OSC, and anything past the bound are not.
    #[test]
    fn only_a_terminal_answer_whole_is_taken_for_one() {
        let long = format!("\x1b[{}t", "1;".repeat(40));
        for yes in [
            "\x1b[?6c",
            "\x1b[>0;2600;1c",
            "\x1b[0n",
            "\x1b[?997;1n",
            "\x1b[?997;2n",
            "\x1b[12;40R",
            "\x1b[?2004;1$y",
            "\x1b[4;2$y",
            "\x1b[?0u",
            "\x1b[4;600;800t",
            "\x1b[8;30;100t",
            "\x1b]11;rgb:ffff/ffff/ffff\x1b\\",
            "\x1b]4;1;rgb:cdcd/0000/0000\x07",
            "\x1b[I",
            "\x1b[O",
            "\x1bP1$r0m\x1b\\",
        ] {
            assert!(terminal_reply(yes), "{yes:?}");
        }
        for no in [
            "",
            "hello",
            "\x1b",
            "\x1b[A",
            "\x1b[1;5D",
            "\x1b[15~",
            "\x1b[200~x\x1b[201~",
            "\x1b[<0;3;4M",
            "\x1b[13u",
            "\x1b[c",
            "\x1b[$y",
            "\x1b[?6cx",
            "x\x1b[?6c",
            "\x1b[?6c\x1b[?6c",
            "\x1b[\u{e9}",
            "\x1b]11;rgb:ffff/ffff/ffff",
            "\x1b]11;rgb:ff ff\x07",
            "\x1b]0;title\x07",
            "\x1b]52;c;aGk=\x07",
            "\x1bPq#0;2;0;0;0\x1b\\",
            long.as_str(),
        ] {
            assert!(!terminal_reply(no), "{no:?}");
        }
    }

    /// Input labeled a reply that is no terminal answer takes the keys'
    /// path: held while Luna holds the keys, and counted as typing and a
    /// draft once let through; a real answer still goes past the hold,
    /// counted as nothing.
    #[test]
    fn input_labeled_a_reply_is_held_and_counted_as_keys() {
        let id = "dl-not-a-reply";
        let quit = fake_session(id, "/nowhere", PROMPT);
        let write = |data: &str| crate::corecmd::dispatch("write_session", serde_json::json!({ "id": id, "data": data, "reply": true }));
        let counts = || {
            let sessions = manager().sessions.lock().unwrap_or_else(|e| e.into_inner());
            let s = &sessions[id];
            (s.typed_ms.load(Ordering::Relaxed), s.draft.load(Ordering::Relaxed))
        };
        let held = || manager().sessions.lock().unwrap_or_else(|e| e.into_inner())[id].held_keys.lock().unwrap().clone();
        let hold = manager().hold_keys(id).expect("a hold");
        write("abc").unwrap();
        write("\x1b[?6c").unwrap();
        assert_eq!(held(), Some(vec![PendingKeys { data: "abc".into(), undo: false }]), "the answer went past the hold, the text did not");
        assert_eq!(counts(), (0, 0));
        drop(hold);
        assert_eq!(held(), None);
        let (typed, draft) = counts();
        assert!(typed > 0 && draft > 0, "{:?}", counts());
        quit.store(true, Ordering::SeqCst);
        manager().sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    #[test]
    fn diagnostics_keys_held_during_start_reach_the_writer_untraced() {
        let id = "dl-diagnostics-held";
        let (mut session, quit) = fake_session_built(id, ".", true, None, Box::new(|_, _, _| {}));
        let (writer, reader, _) = InputTx::new(id);
        session.input_tx = Arc::new(writer);
        manager().sessions.lock().unwrap().insert(id.into(), session);
        let hold = manager().hold_keys(id).unwrap();
        crate::diagnostics::keys::dispatch(123, || write_session(id.into(), "k".into(), None).unwrap());
        assert!(reader.try_recv().is_err());
        drop(hold);
        assert!(matches!(reader.try_recv().unwrap(), Input::Bytes(bytes) if bytes == b"k"));
        quit.store(true, Ordering::SeqCst);
        manager().sessions.lock().unwrap().remove(id);
    }
}
