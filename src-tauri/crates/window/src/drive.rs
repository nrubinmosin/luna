//! The test build's driver (`LUNA_TEST_DRIVE`, src/native.rs): a file a smoke
//! script appends lines to, which the window reads every 200 ms and acts on,
//! through gpui's own dispatch, as if the keys had been pressed in it. Keys
//! with modifiers cannot be sent to a window by message (gpui reads the
//! modifiers off the keyboard's state), and global input is off limits, so a
//! smoke run types this way. Compiled into the test build alone (`luna_test`);
//! the polling runs only while a file is named. A line runs once it is whole,
//! its newline written: one read while it is being appended waits for it.
//!
//! - `keys ctrl-c enter shift-pageup`: keystrokes, in gpui's notation, each
//!   key pressed and let go of.
//! - `text some words`: each character typed.
//! - `links`: the UI links and current board target in the log.
//! - `board-target this-pc` or `board-target work`: focus that target on the board.
//! - `focus 2`: the keyboard into the terminal of the board's second pane.
//! - `row 3`: a click on the third chat of the list (the numbers Ctrl+digit
//!   counts by), as on its row.
//! - `put 2 3`: the list's third chat into pane 2, as a pane's menu does;
//!   `swap 1 2`, `unseat 1` likewise; `toboard`: the peek's To board.
//! - `send 2 3`: the list's third chat to pane 2, as its row's menu does, and
//!   `add-pane 3`, that menu's "+".
//! - `carry 3 2`: the third chat's row pressed, the mouse's own events then
//!   given to the window over pane 2, and let go there; `carry 3 2 esc`: Esc
//!   before the release (carry.rs). The pane marked on the way goes to the log.
//! - `dump`: the board's state into Luna's log, for the script to read, with
//!   what has the keyboard (the peek's frame, a terminal, the window), what each
//!   row shows, and its question's words.
//! - `clear-question 2`: Clear question, as in the second chat's menu.
//! - `close`: the window closes, as its close button would.
//! - `quit`: the app is asked to quit, as the host's `Request::Quit` asks
//!   (workspace.rs `quit`), without the tray's stop of the core.
//! - `theme`: the title bar's theme button pressed.
//! - `notices`: the notices above the board, each key with its text, into
//!   Luna's log.
//! - `notice save retry`: a notice's button pressed (`retry`, `ok`, or
//!   `quit` for Quit anyway, or a choice of its own: `notice gsync
//!   turn-off`).
//! - `core-restart`: the banner's Restart the core, which may ask first:
//!   `restart-answer yes` or `no` (dialogs/mod.rs `drive`).
//! - `settings-unread`: what the banner says of settings that do not read, into
//!   Luna's log; `settings-unread open`, `retry` and `defaults`: its buttons.
//! - `status`: the status bar's state into Luna's log (counts, accounts and
//!   their windows, the update, the power rule, the orphans), for the script
//!   to read; `awake on` / `awake off`: the keep-awake switch; `arm 1800`:
//!   the shutdown rule armed with that quiet time (the test build only ever
//!   dry-runs it); `disarm`: the rule off, and a countdown with it; `waiting`:
//!   the status bar's waiting-chat count; `background`: its working helper pill.
//! - `orphans show`, `orphans kill-all`, `orphans kill`, `orphans keep`: the
//!   orphan line's button of that name pressed (status/orphan.rs `press`),
//!   only once a frame has drawn it and while the line still would: Kill and
//!   Keep after Kill all has asked and its question is on screen;
//!   `orphans adopt 2`, `orphans kill 2`, then `orphans kill-yes 2` or
//!   `orphans kill-keep`: the second row's, once Show has listed them. A
//!   script waits for a frame between a press and the next it brings.
//! - `terms`: each terminal open, its session, where it stands and what its
//!   strip says (waiting for the core or for its CLI's download, or, for the few
//!   seconds it is up, what a copy came to), into Luna's log.
//! - `panels`: what panel is up, and the sign-in window's session, into
//!   Luna's log.
//! - `dialogs`: what dialog is up, and the new-chat one's state, into
//!   Luna's log.
//! - the dialogs' own (dialogs/mod.rs `drive`): `dialog new-chat`, `newchat
//!   folder <path>`, `newchat create`, `dialog quick`, `dialog delete 2`,
//!   `deletechat yes`, `dialog helpers`, ...
//! - the panels' own (panels/mod.rs `drive`): `panel library`, `select skill
//!   review`, `save`, `setting sound off`, `cli-check claude`,
//!   `library-says` (the page of the hook that is up, into Luna's log), ...

use crate::root::LunaWindow;
use gpui::{AnyWindowHandle, App, AsyncApp, Entity, Keystroke, Modifiers, OperatingSystem};
use std::path::PathBuf;
use std::time::Duration;

/// How often the file is read.
const EVERY: Duration = Duration::from_millis(200);

/// The keystrokes' notation is this platform's.
const OS: OperatingSystem = if cfg!(target_os = "macos") {
    OperatingSystem::Mac
} else if cfg!(windows) {
    OperatingSystem::Windows
} else {
    OperatingSystem::Linux
};

pub fn start(path: PathBuf, window: AnyWindowHandle, view: Entity<LunaWindow>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut done = 0;
        loop {
            cx.background_executor().timer(EVERY).await;
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let whole = text.rfind('\n').map_or("", |end| &text[..end + 1]);
            let lines: Vec<String> = whole.lines().map(str::to_owned).collect();
            for line in lines.iter().skip(done) {
                if !run(line, window, &view, cx) {
                    return;
                }
            }
            done = lines.len();
        }
    })
    .detach();
}

/// One line; false once the window is gone.
fn run(line: &str, window: AnyWindowHandle, view: &Entity<LunaWindow>, cx: &mut AsyncApp) -> bool {
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    let keys: Vec<Keystroke> = match verb {
        "keys" => rest
            .split_whitespace()
            .filter_map(|k| match Keystroke::parse_with_os(k, OS) {
                Ok(k) => Some(k),
                Err(e) => {
                    log::warn!("drive: {k}: {e}");
                    None
                }
            })
            .collect(),
        "text" => rest
            .chars()
            .map(|c| {
                let key = if c == ' ' { "space".to_owned() } else { c.to_string() };
                Keystroke { modifiers: Modifiers::default(), key, key_char: Some(c.to_string()) }
            })
            .collect(),
        _ => Vec::new(),
    };
    let view = view.clone();
    window
        .update(cx, |_, window, cx| match verb {
            "diagnostics-freeze" if background_fixture() => {
                let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::TestFreeze);
                std::thread::sleep(Duration::from_millis(1400));
            }
            "diagnostics-hold-parser" if background_fixture() => {
                if let Some(pane) = view.read(cx).board.read(cx).terminal_in(0, cx) {
                    pane.read(cx).hold_parser_for_test();
                }
            }
            "diagnostics-drop-link" if background_fixture() => {
                view.read(cx).models().host.test_drop_link();
            }
            "diagnostics-error" if background_fixture() => {
                log::warn!("drive: diagnostic fixture error: {rest}");
            }
            "probe-login" => {
                let state = probe_login(rest, window, cx).unwrap_or("waiting");
                log::warn!("drive: probe-login {state}");
            }
            "board-target" => {
                let name = if rest == "this-pc" { "This PC" } else { rest };
                if let Some((_, models)) = cx.global::<crate::Targets>().0.iter().find(|(n, _)| n == name).cloned() {
                    crate::focus_target(models, None, window, cx);
                }
            }
            "links" => {
                let states = cx
                    .global::<crate::Targets>()
                    .0
                    .iter()
                    .map(|(name, m)| format!("{name} {:?}", m.core.read(cx).link().state))
                    .collect::<Vec<_>>();
                log::warn!("drive: links {} board {:?}",states.join(", "), view.read(cx).target());
            }
            "focus" => {
                let n = rest.trim().parse::<usize>().unwrap_or(1).saturating_sub(1);
                let board = view.read(cx).board.clone();
                if let Some(pane) = board.read(cx).terminal_in(n, cx) {
                    pane.update(cx, |p, cx| p.focus(window, cx));
                }
            }
            "carry" => {
                let mut words = rest.split_whitespace();
                let mut number = || words.next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0).wrapping_sub(1);
                let (row, pane) = (number(), number());
                let esc = words.next() == Some("esc");
                let (ws, carry, target) = {
                    let v = view.read(cx);
                    (v.models().workspace.clone(), v.carry.clone(), v.target())
                };
                let (chat, on) = {
                    let board = &crate::workspace::preferences(&ws, cx).read(cx).state;
                    (ws.read(cx).state.numbered(board.board).get(row).cloned(), (board.board, board.layout()))
                };
                let (Some(chat), Some(at)) = (chat, carry.read(cx).middle_of(pane)) else {
                    log::warn!("drive: {line}: no such chat or pane");
                    return;
                };
                let keyboard = window.focused(cx);
                carry.update(cx, |c, _| c.press(&crate::state::Place::new(&target, &chat), None, on, gpui::Point::default(), keyboard));
                let modifiers = Modifiers::default();
                let moved = gpui::MouseMoveEvent { position: at, pressed_button: Some(gpui::MouseButton::Left), modifiers };
                window.dispatch_event(gpui::PlatformInput::MouseMove(moved), cx);
                log::warn!("drive: carry over pane {:?}", carry.read(cx).over().map(|i| i + 1));
                if esc && let Ok(key) = Keystroke::parse_with_os("escape", OS) {
                    window.dispatch_keystroke(key, cx);
                    log::warn!("drive: carry after esc over pane {:?}", carry.read(cx).over().map(|i| i + 1));
                }
                let up = gpui::MouseUpEvent { button: gpui::MouseButton::Left, position: at, modifiers, click_count: 1 };
                window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
            }
            "row" | "clear-question" | "put" | "send" | "add-pane" | "swap" | "unseat" | "toboard" | "dump" => {
                let ws = view.read(cx).models().workspace.clone();
                let board = view.read(cx).board.read(cx);
                let keyboard = if board.peek_focus.is_focused(window) {
                    "peek"
                } else if board.terminal_has_keyboard(window, cx) {
                    "terminal"
                } else {
                    "window"
                };
                let nums: Vec<usize> = rest.split_whitespace().filter_map(|n| n.parse().ok()).collect();
                let owner = crate::workspace::preferences(&ws, cx);
                let catalog = ws.read(cx);
                let listed = catalog.state.numbered(owner.read(cx).state.board);
                let listed = |n: usize| listed.get(n.wrapping_sub(1)).cloned();
                let target = view.read(cx).target();
                let chats = catalog.state.chats().count();
                let folders = catalog.state.folders.len();
                let statuses = catalog.state.chats().map(|c| c.status.word()).collect::<Vec<_>>();
                let rows: Vec<_> = catalog
                    .state
                    .chats()
                    .map(|c| (catalog.shown_status(c, cx).word(), catalog.live(&c.id).question_tip().unwrap_or_default()))
                    .collect();
                let editing = if verb == "row" || verb == "clear-question" { ws } else { owner };
                editing.update(cx, |w, cx| match (verb, nums.as_slice()) {
                    ("row", [n]) => {
                        if let Some(id) = listed(*n) {
                            w.show_chat(&id, cx);
                        }
                    }
                    ("clear-question", [n]) => {
                        if let Some(id) = listed(*n) {
                            w.clear_question(&id, cx);
                        }
                    }
                    ("put", [pane, n]) => {
                        if let Some(id) = listed(*n) {
                            w.put(pane.wrapping_sub(1), crate::state::Place::new(&target, &id), cx);
                        }
                    }
                    ("send", [pane, n]) => {
                        if let Some(id) = listed(*n) {
                            w.send(pane.wrapping_sub(1), crate::state::Place::new(&target, &id), cx);
                        }
                    }
                    ("add-pane", [n]) => {
                        if let Some(id) = listed(*n) {
                            w.add_pane(crate::state::Place::new(&target, &id), cx);
                        }
                    }
                    ("swap", [a, b]) => w.swap(a.wrapping_sub(1), b.wrapping_sub(1), cx),
                    ("unseat", [pane]) => w.unseat(pane.wrapping_sub(1), cx),
                    ("toboard", []) => {
                        if let Some(id) = w.state.peeked_chat().cloned() {
                            w.to_board(&id, cx);
                        }
                    }
                    ("dump", []) => {
                        let s = &w.state;
                        let seats: Vec<Option<&str>> = (0..s.layout()).map(|i| s.seat(i).map(|p| p.id())).collect();
                        // A target's empty sheet has no chat, but takes the
                        // keyboard from the panes as any peek does.
                        let peek = match &s.peek {
                            Some(crate::state::Peek::Vacant(target)) => format!("Vacant({target:?})"),
                            _ => format!("{:?}", s.peeked_chat().map(|p| p.id())),
                        };
                        log::warn!(
                            "drive: board {} layout {} seats {:?} peek {peek} keyboard {keyboard} active pane {} chats {} folders {} statuses {:?} rows {rows:?}",
                            s.board + 1,
                            s.layout(),
                            seats,
                            s.active_pane + 1,
                            chats,
                            folders,
                            statuses
                        );
                    }
                    _ => log::warn!("drive: {line}: not understood"),
                });
            }
            // The status bar's working helper pill.
            "background" => {
                let ws = view.read(cx).models().workspace.clone();
                match ws.read(cx).seams.helpers.clone() {
                    Some(seam) => seam(window, cx),
                    None => log::warn!("drive: {verb}: nothing is plugged in"),
                }
            }
            "status" | "awake" | "arm" | "disarm" | "waiting" => {
                let models = view.read(cx).models().clone();
                if verb == "waiting" {
                    models.workspace.update(cx, |w, cx| w.next_waiting(cx));
                    return;
                }
                models.status.update(cx, |v, cx| match (verb, rest.trim()) {
                    ("status", _) => log::warn!("drive: status {}", v.summary()),
                    ("awake", "on") => v.set_keep_awake(true, cx),
                    ("awake", "off") => v.set_keep_awake(false, cx),
                    ("arm", secs) => {
                        let quiet_s = secs.parse().unwrap_or(1800);
                        v.set_arm(crate::status::Arm { action: crate::status::dto::PowerAction::Shutdown, quiet_s, drain: false }, cx);
                        v.arm_power_off(cx);
                    }
                    ("disarm", _) => v.disarm_power_off(cx),
                    _ => log::warn!("drive: {line}: not understood"),
                });
            }
            "orphans" => {
                let orphans = view.read(cx).orphans.clone();
                if !crate::status::press_orphan_button(&orphans, rest.trim(), cx) {
                    log::warn!("drive: {line}: the orphan line has drawn no such button");
                }
            }
            "terms" => {
                let panes: Vec<_> = view.read(cx).models().panes.borrow().iter().filter_map(|p| p.upgrade()).collect();
                let said: Vec<String> = panes
                    .iter()
                    .map(|p| {
                        let p = p.read(cx);
                        let input = if p.takes_input() { "takes input" } else { "takes none" };
                        format!("{} {:?} {:?} {:?} {input} {:?}", p.id(), p.phase(), p.waiting(cx), p.cli_wait(cx), p.copy_said())
                    })
                    .collect();
                log::warn!("drive: terms {said:?}");
            }
            #[cfg(luna_test)]
            "term-marker" | "term-visible" => {
                if !rest.is_empty() && rest.len() <= 96 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-')) {
                    let board = view.read(cx).board.read(cx);
                    let found = (0..4).any(|i| board.terminal_in(i, cx).is_some_and(|p| p.read(cx).fixture_contains(rest, verb == "term-marker")));
                    log::warn!("drive: {verb} {rest} present {found}");
                }
            }
            "theme" => view.read(cx).models().clone().cycle_theme(cx),
            "close" => window.remove_window(),
            "panels" => log::warn!("drive: {}", crate::panels::describe(cx)),
            "dialogs" => log::warn!("drive: {}", crate::dialogs::describe(cx)),
            "notices" => {
                let ws = view.read(cx).models().workspace.clone();
                let notices: Vec<(&str, String)> = ws.read(cx).notices().into_iter().map(|n| (n.key, n.text)).collect();
                log::warn!("drive: notices {notices:?}");
            }
            "quit" => crate::workspace::quit(cx),
            #[cfg(luna_test)]
            "tray-quit" => view.read(cx).models().host.test_tray_quit(),
            "core-restart" => {
                let banner = view.read(cx).banner.clone();
                banner.update(cx, |b, cx| b.restart(window, cx));
            }
            "settings-unread" => {
                let banner = view.read(cx).banner.clone();
                banner.update(cx, |b, cx| match rest {
                    "" => log::warn!("drive: settings-unread {:?}", b.unread_text(cx)),
                    "open" => b.open_settings(cx),
                    "retry" => b.retry_settings(cx),
                    "defaults" => b.start_with_defaults(cx),
                    _ => log::warn!("drive: {line}: not understood"),
                });
            }
            "notice" => {
                let ws = view.read(cx).models().workspace.clone();
                match rest.split_whitespace().collect::<Vec<_>>().as_slice() {
                    [key, "retry"] => ws.update(cx, |w, cx| w.retry(key, cx)),
                    [key, "ok"] => ws.update(cx, |w, cx| w.dismiss(key, cx)),
                    [_, "quit"] => ws.update(cx, |w, cx| w.quit_anyway(cx)),
                    [key, choice] => ws.update(cx, |w, cx| w.choose(key, choice, cx)),
                    _ => log::warn!("drive: {line}: not understood"),
                }
            }
            "keys" => {
                for k in keys {
                    crate::dialogs::strike(k, window, cx);
                }
            }
            "text" => {
                for k in keys {
                    window.dispatch_keystroke(k, cx);
                }
            }
            _ => {
                if !crate::panels::drive(verb, rest.trim(), window, cx) && !crate::dialogs::drive(verb, rest.trim(), window, cx) {
                    log::warn!("drive: {line}: nothing does that");
                }
            }
        })
        .is_ok()
}

fn background_fixture() -> bool {
    std::env::var("LUNA_TEST_WINDOW").as_deref() == Ok("background") && std::env::var_os("LUNA_TEST_DIAGNOSTICS").is_some()
}

/// Only the newly provisioned guest of this run. No pane contents, paths or
/// operator replies pass through drive.txt or the log.
fn probe_login(rest: &str, window: &gpui::Window, cx: &mut App) -> Option<&'static str> {
    use crate::identity::{EnvironmentId, Target};
    let (id, what) = rest.split_once(' ')?;
    let target = Target::Docker(EnvironmentId::try_from(id.to_owned()).ok()?);
    let name = std::env::var("LUNA_TEST_PROVIDER_PROBE").ok()?;
    if crate::target_name(&target, cx)? != name || std::env::var("LUNA_TEST_WINDOW").ok()? != "background" {
        return None;
    }
    let models = crate::target_models(&target, cx)?;
    let session = match what {
        "claude" | "submit" => "login:claude:acceptance-claude",
        "codex" | "publish" => "login:codex:acceptance-codex",
        _ => return None,
    };
    let panes = models.panes_of(session, cx);
    let [pane] = panes.as_slice() else { return None };
    pane.update(cx, |p, cx| p.probe_login(what, window, cx))
}
