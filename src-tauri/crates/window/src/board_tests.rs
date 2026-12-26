//! The chats, the sidebar, the boards, the peek and the keys over a fake
//! host, on GPUI's test platform: the state comes from the host or the
//! import, goes back to it as the page's throttled storage wrote it, and
//! every surface's controls do what they say.

use crate::demo::{self, FakeHost};
use crate::dto::{CoreState, LinkState, ThemePref};
use crate::host::{Mailbox, cmd, event, mailbox};
use crate::models::Models;
use crate::panels::{Prefs, cmd as panels_cmd};
use crate::root::LunaWindow;
use crate::state::{Peek, Status, WindowState};
use crate::workspace::{self, Workspace};
use gpui::{AppContext, Context, Entity, Focusable, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

struct W<'a> {
    host: Arc<FakeHost>,
    mailbox: Mailbox,
    models: Models,
    view: Entity<LunaWindow>,
    cx: &'a mut VisualTestContext,
}

fn up() -> Value {
    serde_json::to_value(CoreState { state: LinkState::Up, core: Some(demo::core()), error: None, revision: 1, ..Default::default() })
        .unwrap()
}

/// The window over a host whose `window_state` answers `kept`, the core up,
/// no session running.
fn open(cx: &mut TestAppContext, kept: Value) -> W<'_> {
    open_with(cx, kept, up(), json!([]))
}

fn open_with(cx: &mut TestAppContext, kept: Value, core: Value, looks: Value) -> W<'_> {
    open_as(cx, kept, core, looks, |_| {})
}

/// As `open_with`, the host also answering as `setup` has it.
fn open_as(cx: &mut TestAppContext, kept: Value, core: Value, looks: Value, setup: impl FnOnce(&FakeHost)) -> W<'_> {
    open_window_as(cx, kept, core, looks, setup, false)
}

fn open_window_as(cx: &mut TestAppContext, kept: Value, core: Value, looks: Value, setup: impl FnOnce(&FakeHost), wrap: bool) -> W<'_> {
    cx.executor().allow_parking();
    let host = FakeHost::new();
    host.answer(cmd::CORE_STATE, core);
    host.answer(cmd::WINDOW_STATE, kept);
    host.answer(cmd::LIST_ACCOUNTS, demo::accounts());
    host.answer(cmd::SESSIONS_META, looks);
    host.answer(cmd::SAVED_TITLE, json!({ "title": "Saved title", "renamed": false }));
    host.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 1));
    host.answer(cmd::ENSURE_CODEX_SESSION, demo::attached("", 1));
    setup(&host);
    let (mailbox, inbox) = mailbox();
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let window_models = models.clone();
    let (view, cx) = if wrap {
        let mut view = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let luna = cx.new(|cx| LunaWindow::new(window_models, window, cx));
            view = Some(luna.clone());
            gpui_component::Root::new(luna, window, cx)
        });
        (view.unwrap(), cx)
    } else {
        cx.add_window_view(move |window, cx| LunaWindow::new(window_models, window, cx))
    };
    cx.run_until_parked();
    W { host, mailbox, models, view, cx }
}

#[gpui::test]
fn terminal_tab_reaches_the_pty_with_the_component_root(cx: &mut TestAppContext) {
    let mut w = open_window_as(cx, demo::kept(&demo::chats_state(2, true)), up(), json!([]), |_| {}, true);
    for id in ["c-parser", "c-codex"] {
        w.focus(id);
        assert_eq!(w.focused_terminal().as_deref(), Some(id));
        w.keys("tab shift-tab ctrl-c");
        assert_eq!(w.typed(id).concat(), "\t\x1b[Z\x03", "{id}");
        assert_eq!(w.focused_terminal().as_deref(), Some(id));
    }
    for (key, bytes) in [("tab", "\t"), ("shift-tab", "\x1b[Z")] {
        w.ws(|ws, cx| ws.show_chat("c-notes", cx));
        assert!(w.peek_frame_focused());
        let before = w.typed("c-notes").len();
        w.keys(key);
        assert_eq!(w.typed("c-notes")[before..].concat(), bytes);
        assert_eq!(w.focused_terminal().as_deref(), Some("c-notes"));
        w.keys("shift-escape");
    }

    let (guest, host) = attach_catalog(&mut w, &demo::chats_state(2, true), up());
    for id in ["c-parser", "c-codex"] {
        guest.workspace.update(w.cx, |ws, cx| ws.open_chat(id, cx));
        w.cx.run_until_parked();
        let place = crate::state::Place::new(&guest.host.binding().target, id);
        let board = w.view.read_with(w.cx, |v, _| v.board.clone());
        w.cx.update(|window, cx| board.update(cx, |board, cx| board.focus_chat(&place, window, cx)));
        w.cx.run_until_parked();
        assert_eq!(w.focused_terminal().as_deref(), Some(id));
        w.keys("tab shift-tab ctrl-c");
        let typed: String =
            host.sends_of(cmd::WRITE_SESSION).iter().filter(|a| a["id"] == id).map(|a| a["data"].as_str().unwrap()).collect();
        assert_eq!(typed, "\t\x1b[Z\x03", "environment {id}");
        assert_eq!(w.focused_terminal().as_deref(), Some(id));
    }
}

#[gpui::test]
fn tab_moves_focus_outside_the_terminal_with_the_component_root(cx: &mut TestAppContext) {
    let mut w = open_window_as(cx, demo::kept(&demo::chats_state(2, true)), up(), json!([]), |_| {}, true);
    let check = |w: &mut W<'_>, at| {
        let before = w.cx.update(|window, cx| window.focused(cx)).expect(at);
        w.keys("tab");
        let after = w.cx.update(|window, cx| window.focused(cx)).expect(at);
        assert_ne!(before, after, "{at}");
        assert!(w.focused_terminal().is_none(), "{at}");
        w.keys("shift-tab");
        assert_eq!(w.cx.update(|window, cx| window.focused(cx)), Some(before), "{at}");
    };

    w.focus("c-parser");
    w.keys("shift-f6");
    check(&mut w, "pane controls");
    w.ws(|ws, cx| ws.show_chat("c-notes", cx));
    assert!(w.peek_frame_focused());
    w.keys("shift-f6");
    assert!(!w.peek_frame_focused());
    let board = w.view.read_with(w.cx, |v, _| v.board.clone());
    assert!(w.cx.update(|window, cx| board.read(cx).peek_focus.contains_focused(window, cx)));
    check(&mut w, "peek controls");
    assert!(w.typed("c-notes").is_empty());
    w.keys("shift-escape");
    w.focus("c-parser");
    w.keys("f6 tab");
    check(&mut w, "chat list");
    sidebar_keys(&mut w, "shift-f10 tab tab tab enter");
    assert_eq!(*w.host.desktop.written.lock().unwrap(), ["0d6f1c2e-0000-4000-8000-000000000001"]);
    w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "settings", window, cx)));
    w.cx.run_until_parked();
    w.keys("tab");
    check(&mut w, "Settings");
    w.keys("escape");
    w.cx.update(|window, cx| assert!(crate::dialogs::drive("dialog", "new-chat", window, cx)));
    w.cx.run_until_parked();
    w.keys("tab");
    check(&mut w, "New chat");
    assert!(w.typed("c-parser").is_empty());
}

#[gpui::test]
fn redraw_counts_with_four_panes(cx: &mut TestAppContext) {
    redraw_counts(cx, 4);
}

#[gpui::test]
fn redraw_counts_with_one_pane(cx: &mut TestAppContext) {
    redraw_counts(cx, 1);
}

fn redraw_counts(cx: &mut TestAppContext, panes: usize) {
    let mut w = open_window_as(cx, demo::kept(&demo::chats_state(panes, true)), up(), json!([]), |_| {}, true);
    w.focus("c-parser");
    // Measure after the first key transfers focus styling from mouse to keyboard.
    w.keys("x");
    let terminals: Vec<_> = w.cx.update(|_, cx| {
        let board = w.view.read(cx).board.read(cx);
        (0..panes).map(|n| board.terminal_in(n, cx).unwrap()).collect()
    });
    let counts = |w: &mut W<'_>| {
        w.view.read_with(w.cx, |v, cx| {
            let mut draws = vec![
                v.title_bar.read(cx).controls.painted.get(),
                v.title_bar.read(cx).renders,
                v.banner.read(cx).renders,
                v.sidebar.read(cx).renders,
                v.board.read(cx).renders,
                v.status_bar.read(cx).renders,
            ];
            draws.extend(terminals.iter().map(|term| term.read(cx).renders));
            draws
        })
    };
    let measure = |w: &mut W<'_>, guest| {
        for (working, typing) in [(false, false), (true, false), (false, true), (true, true)] {
            let rows = if working { json!([{ "id": "c-parser", "meta": { "status": "busy" } }]) } else { json!([]) };
            w.host.answer(cmd::SESSIONS_META, rows);
            w.tick();
            assert_eq!(w.state().find("c-parser").unwrap().status == Status::Working, working);
            w.keys("x");
            let before = counts(w);
            let mut requests = 0;
            let mut keys = 0;
            for frame in 0..165 {
                if typing && frame % 16 == 0 {
                    let before_key = counts(w)[0];
                    w.keys("x");
                    keys += counts(w)[0] - before_key;
                    assert!(w.host.output("c-parser", b"x"));
                    terminals[0].read_with(w.cx, |p, _| p.parser().settle());
                    w.cx.run_until_parked();
                }
                requests += w.cx.update(|window, cx| window.simulate_next_frame(cx));
                w.cx.run_until_parked();
            }
            let after = counts(w);
            let draws: Vec<_> = after.iter().zip(before).map(|(after, before)| after - before).collect();
            eprintln!(
                "panes={panes} guest={guest} working={working} typing={typing} requests={requests} key_frames={keys} draws={draws:?}"
            );
            assert_eq!(requests, 0, "a stable scene should never ask for the next refresh");
            assert_eq!(keys, 0, "a key with no local change should draw nothing");
            assert_eq!(draws[0], if typing { 11 } else { 0 }, "one draw per PTY echo");
            assert_eq!((draws[1], draws[3], draws[5]), (0, 0, 0), "title, sidebar and status stay cached");
            assert_eq!(draws[6], draws[0], "the active terminal draws its echo");
        }
    };
    for guest in [false, true] {
        if guest {
            let _ = attach_catalog(&mut w, &demo::chats_state(1, true), up());
            w.focus("c-parser");
        }
        if panes == 1 && !guest {
            crate::motion::with_motion(|| {
                w.cx.update(|_, cx| assert!(!crate::motion::still(cx)));
                measure(&mut w, guest);
            });
        } else {
            measure(&mut w, guest);
        }
    }
}

/// The fixture's chats kept, on board I in `layout`.
fn chats(cx: &mut TestAppContext, layout: usize) -> W<'_> {
    open(cx, demo::kept(&demo::chats_state(layout, true)))
}

fn sidebar_keys(w: &mut W<'_>, keys: &str) {
    use gpui::{KeyDownEvent, KeyUpEvent, Keystroke};
    let os = w.cx.update(|_, cx| cx.platform_info().os);
    for key in keys.split_whitespace() {
        let keystroke = Keystroke::parse_with_os(key, os).unwrap();
        w.cx.simulate_event(KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
        w.cx.simulate_event(KeyUpEvent { keystroke });
        w.cx.run_until_parked();
    }
}

impl W<'_> {
    fn state(&mut self) -> WindowState {
        self.models.workspace.read_with(self.cx, |w, _| w.state.clone())
    }

    fn ws<R>(&mut self, f: impl FnOnce(&mut Workspace, &mut Context<Workspace>) -> R) -> R {
        let r = self.models.workspace.update(self.cx, f);
        self.cx.run_until_parked();
        r
    }

    fn saves(&self) -> Vec<WindowState> {
        self.host
            .sends_of(cmd::SAVE_WINDOW_STATE)
            .iter()
            .map(|a| WindowState::read(&serde_json::from_str(a["text"].as_str().unwrap()).unwrap()).unwrap().0)
            .collect()
    }

    fn notices(&mut self) -> Vec<workspace::StateNotice> {
        self.models.workspace.read_with(self.cx, |w, _| w.notices())
    }

    fn notice_of(&mut self, key: &str) -> Option<String> {
        self.notices().into_iter().find(|n| n.key == key).map(|n| n.text)
    }

    fn tick(&mut self) {
        self.cx.executor().advance_clock(workspace::EVERY);
        self.cx.run_until_parked();
    }

    fn event(&mut self, name: &str, payload: Value) {
        assert!(self.mailbox.event(name, payload));
        self.cx.run_until_parked();
    }

    fn core(&mut self, link: Value) {
        self.event(event::CORE_STATE, link);
    }

    fn focused_terminal(&mut self) -> Option<String> {
        let board = self.view.read_with(self.cx, |v, _| v.board.clone());
        self.cx.update(|window, cx| {
            let b = board.read(cx);
            b.terms_for_tests().into_iter().find(|(_, t)| t.read(cx).focus_handle(cx).is_focused(window)).map(|(id, _)| id)
        })
    }

    fn peek_frame_focused(&mut self) -> bool {
        let board = self.view.read_with(self.cx, |v, _| v.board.clone());
        self.cx.update(|window, cx| board.read(cx).peek_focus.is_focused(window))
    }

    fn typed(&self, id: &str) -> Vec<String> {
        self.host.sends_of(cmd::WRITE_SESSION).iter().filter(|a| a["id"] == id).map(|a| a["data"].as_str().unwrap().to_owned()).collect()
    }
}

#[gpui::test]
fn environments_keep_identical_ids_in_separate_workspaces(cx: &mut TestAppContext) {
    let state = demo::kept(&demo::chats_state(1, true));
    let mut w = open(cx, state.clone());
    let host = FakeHost::new();
    host.session_paths_as(crate::SessionPaths::GuestLinux(1));
    host.answer(cmd::CORE_STATE, up());
    host.answer(cmd::WINDOW_STATE, state);
    host.answer(cmd::LIST_ACCOUNTS, json!([]));
    let shell = w.models.shell.clone();
    let guest = w.cx.update(|_, cx| {
        let guest = Models::with_shell(host, shell, w.models.home.clone(), cx);
        crate::begin(&guest, cx);
        guest
    });
    w.cx.run_until_parked();
    let pc = w.state();
    let guest_state = guest.workspace.read_with(w.cx, |v, _| v.state.clone());
    assert_eq!(pc.chats().map(|c| &c.id).collect::<Vec<_>>(), guest_state.chats().map(|c| &c.id).collect::<Vec<_>>());
    guest.workspace.update(w.cx, |v, cx| v.rename("c-parser", "Guest rename", cx));
    assert_eq!(w.state().find("c-parser").unwrap().name, pc.find("c-parser").unwrap().name);
    assert_eq!(guest.workspace.read_with(w.cx, |v, _| v.state.find("c-parser").unwrap().name.clone()), "Guest rename");
}

#[cfg(debug_assertions)]
#[gpui::test]
fn both_guest_providers_copy_the_cwd_reported_by_the_cli(cx: &mut TestAppContext) {
    let mut state = demo::chats_state(2, true);
    for (i, folder) in state.folders.iter_mut().enumerate() {
        folder.path = format!("/home/agent/projects/launch-{i}");
    }
    let saved = ["c-parser", "c-codex"].map(|id| state.folder_of(id).unwrap().path.clone());
    let cwd = "/home/agent/projects/current";
    let looks = json!([
        {"id":"c-parser","meta":{"cwd":cwd,"status":"working"}},
        {"id":"c-codex","meta":{"cwd":cwd,"status":"working"}},
    ]);
    let mut w = open_as(cx, demo::kept(&state), up(), looks, |host| {
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        *host.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    });
    w.cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(840.)));
    w.cx.run_until_parked();
    let copy_folder = |w: &mut W<'_>, pane, expected| {
        for selector in [pane, "menu-copy-folder"] {
            let at = w.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).center();
            w.cx.simulate_click(at, gpui::Modifiers::none());
            w.cx.run_until_parked();
        }
        assert_eq!(w.host.desktop.written.lock().unwrap().last().map(String::as_str), Some(expected));
    };
    let panes = ["pane-1-menu", "pane-2-menu"];
    for pane in panes {
        copy_folder(&mut w, pane, cwd);
    }
    w.host.answer(
        cmd::SESSIONS_META,
        json!([
            {"id":"c-parser","meta":{"cwd":"/home/agent/projects/a\nname","status":"working"}},
            {"id":"c-codex","meta":{"cwd":"/home/agent/projects/b\u{001b}name","status":"working"}},
        ]),
    );
    w.cx.executor().advance_clock(workspace::EVERY);
    w.cx.run_until_parked();
    for ((id, pane), saved) in ["c-parser", "c-codex"].into_iter().zip(panes).zip(saved.iter()) {
        assert!(w.models.workspace.read_with(w.cx, |ws, _| ws.live(id).cwd.is_none()));
        copy_folder(&mut w, pane, saved);
    }
}

#[gpui::test]
fn a_new_coordinator_does_not_restart_the_healthy_guest_pane(cx: &mut TestAppContext) {
    use crate::Host;
    let guest = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    let w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        *host.target.lock().unwrap() = guest.clone();
        *host.coordinator.lock().unwrap() = Some(("a".repeat(32), 1));
    });
    let calls = || w.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).len() + w.host.calls_of(cmd::ENSURE_CODEX_SESSION).len();
    let before = calls();
    assert!(before > 0);
    let blocked = crate::status::cmd::AGENT_BLOCKED_ACCOUNTS;
    let polls = w.host.calls_of(blocked).len();
    assert!(polls > 0);
    let stale = w.host.binding();
    *w.host.coordinator.lock().unwrap() = Some(("b".repeat(32), 1));
    assert_ne!(w.host.binding(), stale);
    w.mailbox.local(guest, event::CORE_STATE, up());
    w.cx.run_until_parked();
    assert_eq!(calls(), before);
    assert!(w.host.calls_of(blocked).len() > polls);
    w.models.status.update(w.cx, |s, cx| s.retry_cli(crate::term::paste::Provider::Claude, cx));
    w.cx.run_until_parked();
    assert_eq!(w.host.calls_of(crate::status::cmd::CLI_UPDATE_NOW).len(), 1);
}

fn guest_board(cx: &mut TestAppContext, defer: bool) -> W<'_> {
    open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        *host.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
        *host.coordinator.lock().unwrap() = Some(("a".repeat(32), 1));
        if defer {
            host.defer(cmd::ENSURE_CLAUDE_SESSION);
        }
    })
}

#[gpui::test]
fn an_environments_link_is_never_asked_about_environment_work(cx: &mut TestAppContext) {
    use crate::panels::cmd::{ENVIRONMENT_LIST, ENVIRONMENT_WORK};
    let w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
        host.answer(ENVIRONMENT_LIST, json!({"revision":1,"available":true,"canCreate":true,"environments":[]}));
        host.answer(ENVIRONMENT_WORK, json!([]));
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        *host.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    });
    w.cx.executor().advance_clock(Duration::from_secs(5));
    w.cx.run_until_parked();
    assert!(w.host.calls_of(ENVIRONMENT_WORK).is_empty(), "it refuses, and each refusal is a warning in the log");
}

#[gpui::test]
fn this_pcs_link_is_asked_about_environment_work(cx: &mut TestAppContext) {
    use crate::panels::cmd::{ENVIRONMENT_LIST, ENVIRONMENT_WORK};
    let w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
        host.answer(ENVIRONMENT_LIST, json!({"revision":1,"available":true,"canCreate":true,"environments":[]}));
        host.answer(ENVIRONMENT_WORK, json!([]));
    });
    w.cx.executor().advance_clock(Duration::from_secs(5));
    w.cx.run_until_parked();
    assert!(w.host.calls_of(ENVIRONMENT_WORK).len() > 1);
}

#[gpui::test]
fn guest_accounts_retry_immediately_when_connection_races_the_reply(cx: &mut TestAppContext) {
    use crate::{Host, identity::GUEST_NOT_CONNECTED};
    let w = open_as(cx, demo::kept(&demo::chats_state(1, true)), down(1), json!([]), |host| {
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        *host.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
        host.defer(cmd::LIST_ACCOUNTS);
    });
    assert_eq!(w.host.calls_of(cmd::LIST_ACCOUNTS).len(), 1);
    let mut connected = up();
    connected["revision"] = json!(2);
    w.mailbox.local(w.host.binding().target, event::CORE_STATE, connected);
    w.cx.run_until_parked();
    assert!(w.host.resolve(cmd::LIST_ACCOUNTS, Err(GUEST_NOT_CONNECTED.into())));
    w.cx.run_until_parked();
    assert_eq!(w.host.calls_of(cmd::LIST_ACCOUNTS).len(), 2);
    assert!(w.host.resolve(cmd::LIST_ACCOUNTS, Ok(demo::accounts())));
    w.cx.run_until_parked();
}

#[gpui::test]
fn queued_guest_install_survives_rebind_and_both_clis_are_rechecked(cx: &mut TestAppContext) {
    use crate::{Host, status::cmd::CLI_STATUS};
    let w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        *host.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
        *host.coordinator.lock().unwrap() = Some(("a".repeat(32), 1));
        host.fail(cmd::ENSURE_CLAUDE_SESSION, Some("not installed"));
        host.respond(CLI_STATUS, |args| json!({"provider":args["provider"], "phase":"downloading", "got":0}));
    });
    let pane = w.cx.update(|_, cx| w.view.read(cx).board.read(cx).terminal_in(0, cx).unwrap());
    assert_eq!(pane.read_with(w.cx, |p, _| p.phase()), crate::term::Phase::ForCli);
    let before = w.host.binding();
    let n = w.host.calls_of(CLI_STATUS).len();
    w.host.fail(cmd::ENSURE_CLAUDE_SESSION, None);
    w.host.defer(CLI_STATUS);
    let installed = json!({"provider":"claude", "phase":"idle", "version":"2.1.330", "got":0});
    assert!(w.mailbox.scoped_event(before.clone(), crate::status::event::CLI_STATUS, installed, 100, || true));
    *w.host.coordinator.lock().unwrap() = Some(("b".repeat(32), 1));
    w.mailbox.local(before.target.clone(), event::CORE_STATE, up());
    w.cx.run_until_parked();
    assert_eq!(pane.read_with(w.cx, |p, _| p.phase()), crate::term::Phase::Live(1));
    assert_eq!(&w.host.calls_of(CLI_STATUS)[n..], &[json!({"provider":"claude"}), json!({"provider":"codex"})]);

    w.host.reconnect(2);
    assert!(w.mailbox.scoped_event(before, event::PTY_EXIT, json!({"id":"c-parser","generation":1}), 64, || true));
    w.cx.run_until_parked();
    assert_eq!(pane.read_with(w.cx, |p, _| p.phase()), crate::term::Phase::Live(1));
}

#[gpui::test]
fn queued_guest_exit_survives_coordinator_replacement(cx: &mut TestAppContext) {
    use crate::Host;
    let w = guest_board(cx, false);
    let pane = w.cx.update(|_, cx| w.view.read(cx).board.read(cx).terminal_in(0, cx).unwrap());
    assert_eq!(pane.read_with(w.cx, |p, _| p.phase()), crate::term::Phase::Live(1));
    let before = w.host.binding();
    assert!(w.mailbox.scoped_event(before.clone(), event::PTY_EXIT, json!({"id":"c-parser","generation":1}), 64, || true));
    *w.host.coordinator.lock().unwrap() = Some(("b".repeat(32), 1));
    w.mailbox.local(before.target, event::CORE_STATE, up());
    w.cx.run_until_parked();
    assert_eq!(pane.read_with(w.cx, |p, _| p.phase()), crate::term::Phase::Ended);
}

#[gpui::test]
fn guest_start_losing_its_answer_to_a_rebind_reattaches(cx: &mut TestAppContext) {
    use crate::Host;
    let w = guest_board(cx, true);
    let pane = w.cx.update(|_, cx| w.view.read(cx).board.read(cx).terminal_in(0, cx).unwrap());
    *w.host.coordinator.lock().unwrap() = Some(("b".repeat(32), 1));
    assert!(w.host.resolve(cmd::ENSURE_CLAUDE_SESSION, Err(crate::host::Attachment::CHANGED.into())));
    w.cx.run_until_parked();
    w.mailbox.local(w.host.binding().target, event::CORE_STATE, up());
    w.cx.run_until_parked();
    assert!(w.host.resolve(cmd::ENSURE_CLAUDE_SESSION, Ok(demo::attached("", 2))));
    w.cx.run_until_parked();
    assert_eq!(pane.read_with(w.cx, |p, _| p.phase()), crate::term::Phase::Live(2));
}

#[gpui::test]
fn guest_rebind_retries_an_unfinished_mode_read(cx: &mut TestAppContext) {
    use crate::Host;
    let w = guest_board(cx, true);
    w.host.defer(cmd::SESSION_MODES);
    assert!(w.host.resolve(cmd::ENSURE_CLAUDE_SESSION, Ok(demo::attached("backlog", 1))));
    w.cx.run_until_parked();
    assert_eq!(w.host.calls_of(cmd::SESSION_MODES).len(), 1);
    *w.host.coordinator.lock().unwrap() = Some(("b".repeat(32), 1));
    w.mailbox.local(w.host.binding().target, event::CORE_STATE, up());
    w.cx.run_until_parked();
    assert!(w.host.resolve(cmd::ENSURE_CLAUDE_SESSION, Ok(demo::attached("", 1))));
    assert!(w.host.resolve(cmd::SESSION_MODES, Err(crate::host::Attachment::CHANGED.into())));
    w.cx.run_until_parked();
    assert_eq!(w.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).len(), 2);
    let pane = w.cx.update(|_, cx| w.view.read(cx).board.read(cx).terminal_in(0, cx).unwrap());
    assert_eq!(pane.read_with(w.cx, |p, _| p.phase()), crate::term::Phase::Live(1));
}

fn attach_catalog(w: &mut W<'_>, catalog: &WindowState, core: Value) -> (Models, Arc<FakeHost>) {
    attach_nth(w, 1, "b", catalog, core)
}

/// The `n`th environment attached, its id `digit` over and over.
fn attach_nth(w: &mut W<'_>, n: usize, digit: &str, catalog: &WindowState, core: Value) -> (Models, Arc<FakeHost>) {
    let guest = FakeHost::new();
    let target = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from(digit.repeat(32)).unwrap());
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = target.clone();
    guest.answer(cmd::CORE_STATE, core);
    guest.answer(cmd::WINDOW_STATE, demo::kept(catalog));
    guest.answer(cmd::LIST_ACCOUNTS, demo::accounts());
    guest.answer(cmd::SESSIONS_META, json!([]));
    guest.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 1));
    guest.answer(cmd::ENSURE_CODEX_SESSION, demo::attached("", 1));
    let name = if n == 1 { "guest".to_owned() } else { format!("guest {n}") };
    assert!(w.mailbox.attachment(n, name, guest.clone()));
    w.cx.run_until_parked();
    (w.cx.update(|_, cx| crate::target_models(&target, cx).unwrap()), guest)
}

/// A target's header, picked with none of its chats on the board, puts its
/// empty sheet up; a chat of it put in a pane then closes the sheet and has
/// the keyboard, and what is typed goes to that chat of that target alone.
#[gpui::test]
fn a_chat_put_under_its_targets_empty_sheet_takes_the_keyboard(cx: &mut TestAppContext) {
    use crate::state::Place;
    let mut w = chats(cx, 2);
    let (one, one_host) = attach_nth(&mut w, 1, "a", &demo::chats_state(2, true), up());
    let (two, two_host) = attach_nth(&mut w, 2, "b", &demo::chats_state(2, true), up());
    let targets = [(w.models.clone(), w.host.clone()), (one, one_host), (two, two_host)];
    let typed = |i: usize| {
        let sends = targets[i].1.sends_of(cmd::WRITE_SESSION);
        sends.iter().map(|a| (a["id"].as_str().unwrap().to_owned(), a["data"].as_str().unwrap().to_owned())).collect::<Vec<_>>()
    };
    w.ws(|w, cx| {
        w.state.auto_tile = false;
        w.set_layout(2, cx);
    });
    for (from, to) in [(1, 0), (0, 1), (1, 2), (2, 1)] {
        for chat in ["c-parser", "c-codex"] {
            let target = targets[to].0.host.binding().target;
            let other = Place::new(&targets[from].0.host.binding().target, chat);
            w.ws(|w, cx| {
                w.unseat(0, cx);
                w.unseat(1, cx);
                w.put(0, other, cx);
            });
            w.cx.run_until_parked();
            w.cx.update(|window, cx| crate::focus_target(targets[to].0.clone(), None, window, cx));
            w.cx.run_until_parked();
            assert_eq!(w.state().peek, Some(Peek::Vacant(target.clone())));
            let before = [0, 1, 2].map(typed);
            w.keys("x");
            assert_eq!([0, 1, 2].map(typed), before, "the sheet takes no text");
            let place = Place::new(&target, chat);
            w.ws(|w, cx| w.put(0, place.clone(), cx));
            w.cx.run_until_parked();
            assert_eq!((w.state().peek.clone(), w.state().home_chat()), (None, Some(&place)));
            w.keys("y enter");
            for (i, before) in before.iter().enumerate() {
                let new: Vec<_> = typed(i)[before.len()..].iter().map(|(id, data)| format!("{id} {data:?}")).collect();
                let expected = if i == to { vec![format!("{chat} \"y\""), format!("{chat} \"\\r\"")] } else { vec![] };
                assert_eq!(new, expected, "{chat} from {from} to {to}, target {i}");
            }
        }
    }
}

#[gpui::test]
fn inactive_pane_drop_activates_before_pasting_and_keeps_the_keyboard(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.focus("c-parser");
    w.keys("x");
    let g = w.view.read_with(w.cx, |v, cx| v.board.read(cx).terminal_in(1, cx).unwrap().read(cx).geom());
    let position = gpui::point(g.origin.x + g.cell_w * 2.5, g.origin.y + g.line_h * 2.5);
    let path = if cfg!(windows) { r"C:\shots\a b.png" } else { "/shots/a b.png" };
    w.cx.simulate_event(gpui::FileDropEvent::Entered { position, paths: gpui::ExternalPaths(vec![path.into()].into()) });
    w.cx.simulate_event(gpui::FileDropEvent::Submit { position });
    w.cx.run_until_parked();
    assert_eq!(w.state().active_pane, 1);
    assert_eq!(w.focused_terminal().as_deref(), Some("c-codex"));
    assert!(w.typed("c-codex").join("").contains("a b.png"));
    w.keys("y");
    assert_eq!(w.typed("c-codex").last().unwrap(), "y");
    assert_eq!(w.typed("c-parser"), ["x"]);
}

#[gpui::test]
fn partial_guest_read_cannot_prune_or_complete_migration(cx: &mut TestAppContext) {
    let id = crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap();
    let target = crate::identity::Target::Docker(id.clone());
    let mut saved = demo::chats_state(2, true);
    let place = crate::state::Place::new(&target, "c-parser");
    saved.boards[0].slots[1][1] = Some(place.clone());
    saved.boards[3].slots[3][2] = Some(place.clone());
    let mut w = open(cx, demo::kept(&saved));
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = target.clone();
    let clean = demo::kept(&demo::chats_state(1, true));
    let mut partial = clean.clone();
    partial["saved"]["folders"][0]["chats"][0]["provider"] = json!("unknown");
    guest.answer(cmd::WINDOW_STATE, partial);
    w.mailbox.attachment(1, "work".into(), guest.clone());
    w.cx.run_until_parked();
    w.mailbox.registry(vec![id.clone()]);
    w.cx.run_until_parked();
    assert_eq!(w.state().seat(1), Some(&place));
    assert_eq!(w.state().boards[3].slots[3][2], Some(place.clone()));
    assert!(w.state().merged.is_empty());
    assert!(guest.sends_of(cmd::SAVE_WINDOW_STATE).is_empty());
    guest.answer(cmd::WINDOW_STATE, clean);
    let m = w.cx.update(|_, cx| crate::target_models(&target, cx).unwrap());
    m.workspace.update(w.cx, |ws, cx| ws.retry("read", cx));
    w.cx.run_until_parked();
    assert_eq!(w.state().merged, vec![id]);
    assert_eq!(w.state().seat(1), Some(&place));
    assert_eq!(w.state().boards[3].slots[3][2], Some(place));
}

#[gpui::test]
fn cold_guest_pane_cannot_type_into_the_visible_native_terminal(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let (guest, host) = attach_catalog(&mut w, &demo::chats_state(1, true), json!({"state":"stopped","revision":1}));
    w.focus("c-parser");
    w.keys("a");
    assert_eq!(w.typed("c-parser"), ["a"]);
    w.keys("ctrl-2");
    assert_eq!(w.state().focus_target(), Some(guest.host.binding().target));
    assert_eq!(w.focused_terminal(), None);
    w.keys("x enter");
    assert_eq!(w.typed("c-parser"), ["a"]);
    assert!(host.sends_of(cmd::WRITE_SESSION).is_empty());
}

#[gpui::test]
fn late_guest_merge_keeps_the_peek_and_its_keyboard_on_the_same_chat(cx: &mut TestAppContext) {
    let mut native = demo::chats_state(2, true);
    native.boards[0].slots[2][0] = Some("c-parser".into());
    let mut w = open(cx, demo::kept(&native));
    w.keys("alt-2 x");
    assert_eq!(w.typed("c-codex"), ["x"]);
    let mut guest = demo::chats_state(1, true);
    guest.boards[0].slots[2][1] = Some("c-parser".into());
    let (_, host) = attach_catalog(&mut w, &guest, up());
    assert_eq!(w.state().layout(), 3);
    assert_eq!(w.state().peek, Some(Peek::Pane(2)));
    assert_eq!(w.state().active_pane, 2);
    assert_eq!(w.state().home_chat(), Some(&"c-codex".into()));
    assert_eq!(w.focused_terminal().as_deref(), Some("c-codex"));
    w.keys("y");
    assert_eq!(w.typed("c-codex"), ["x", "y"]);
    assert!(host.sends_of(cmd::WRITE_SESSION).is_empty());
}

#[gpui::test]
fn late_native_read_prunes_missing_and_early_unlisted_guest_places(cx: &mut TestAppContext) {
    let mut w = open_as(cx, json!({}), up(), json!([]), |host| host.defer(cmd::WINDOW_STATE));
    let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
    let target = guest.host.binding().target;
    let crate::identity::Target::Docker(id) = &target else { unreachable!() };
    let mut native = demo::chats_state(2, true);
    native.merged.push(id.clone());
    native.auto_tile = false;
    native.boards[0].slots[1][1] = Some(crate::state::Place::new(&target, "c-parser"));
    native.boards[1].slots[2][1] = Some(crate::state::Place::new(&target, "gone"));
    native.boards[1].slots[2][2] = Some(crate::state::Place::new(&target, "c-codex"));
    guest.workspace.update(w.cx, |w, cx| w.unlist_promoted("c-parser", cx));
    w.cx.run_until_parked();
    assert!(w.host.resolve(cmd::WINDOW_STATE, Ok(demo::kept(&native))));
    w.cx.run_until_parked();
    let state = w.state();
    assert_eq!(state.seat(0), Some(&"c-parser".into()));
    assert_eq!(state.seat(1), None);
    assert_eq!(state.boards[1].slots[2][1], None);
    assert_eq!(state.boards[1].slots[2][2], native.boards[1].slots[2][2]);
}

#[gpui::test]
fn guest_open_and_show_respect_the_shared_board_freeze(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
    w.ws(|w, cx| w.freeze(cx));
    let before = w.state();
    guest.workspace.update(w.cx, |w, cx| {
        w.show_chat("c-notes", cx);
        w.open_chat("c-site", cx);
    });
    w.cx.run_until_parked();
    let after = w.state();
    assert_eq!(after.to_text(), before.to_text());
    assert_eq!(after.peek, before.peek);
}

#[gpui::test]
fn empty_pane_keeps_the_last_active_chat(cx: &mut TestAppContext) {
    let mut saved = demo::chats_state(2, true);
    saved.boards[0].slots[1][1] = None;
    let mut w = open(cx, demo::kept(&saved));
    w.ws(|w, cx| w.set_active_pane(1, cx));
    assert_eq!(w.state().active, Some("c-parser".into()));
    w.keys("ctrl-1 ctrl-2");
    assert_eq!(w.state().active_pane, 1);
    assert_eq!(w.state().active, Some("c-parser".into()));
    assert_eq!(w.state().home_chat(), None);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn guest_read_retry_is_available_with_native_focus(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    guest.answer(cmd::WINDOW_STATE, json!({"readError": "in use"}));
    w.mailbox.attachment(1, "work".into(), guest.clone());
    w.cx.run_until_parked();
    assert_eq!(w.state().focus_target(), Some(crate::identity::Target::ThisPc));
    let retry = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-read-notice-retry";
    assert!(w.cx.debug_bounds(retry).is_some());
    let at = w.cx.debug_bounds("env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-group-retry").expect("Retry in guest group").center();
    guest.answer(cmd::WINDOW_STATE, demo::kept(&demo::chats_state(1, true)));
    w.cx.simulate_click(at, gpui::Modifiers::none());
    w.cx.run_until_parked();
    assert_eq!(w.host.calls_of(cmd::WINDOW_STATE).len(), 1);
    assert_eq!(guest.calls_of(cmd::WINDOW_STATE).len(), 2);
    assert!(w.cx.debug_bounds(retry).is_none());
    assert_eq!(w.state().layout(), 2);
}

#[gpui::test]
fn waiting_cycles_across_attached_targets_with_identical_ids(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let (guest, host) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
    let waiting = json!([{ "id": "c-parser", "meta": { "status": "waiting" } }]);
    w.host.answer(cmd::SESSIONS_META, waiting.clone());
    host.answer(cmd::SESSIONS_META, waiting);
    w.tick();
    assert_eq!(w.ws(|w, cx| w.waiting(cx).len()), 2);
    w.keys("ctrl-shift-w");
    assert_eq!(w.state().focus_target(), Some(guest.host.binding().target));
    w.keys("ctrl-shift-w");
    assert_eq!(w.state().focus_target(), Some(crate::identity::Target::ThisPc));
    w.core(down(2));
    assert_eq!(w.ws(|w, cx| w.waiting(cx).len()), 1);
    w.keys("ctrl-shift-w");
    assert_eq!(w.state().focus_target(), Some(guest.host.binding().target));
}

#[gpui::test]
fn mixed_board_keeps_colliding_terminals_separate_through_loss_and_removal(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    guest.answer(cmd::CORE_STATE, up());
    guest.answer(cmd::WINDOW_STATE, demo::kept(&demo::chats_state(1, true)));
    guest.answer(cmd::LIST_ACCOUNTS, demo::accounts());
    guest.answer(cmd::SESSIONS_META, json!([]));
    guest.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 1));
    assert!(w.mailbox.attachment(1, "guest".into(), guest.clone()));
    w.cx.run_until_parked();
    let targets = w.cx.update(|_, cx| cx.global::<crate::Targets>().0.clone());
    let target = targets[1].1.host.binding().target;
    let board = w.view.read_with(w.cx, |v, _| v.board.clone());
    let pane = |cx: &mut VisualTestContext, i| cx.update(|_, cx| board.read(cx).terminal_in(i, cx).unwrap());
    let local = pane(w.cx, 0);
    let remote = pane(w.cx, 1);
    assert_ne!(local, remote);
    assert_eq!(local.read_with(w.cx, |t, _| t.id().to_owned()), "c-parser");
    assert_eq!(remote.read_with(w.cx, |t, _| t.id().to_owned()), "c-parser");
    assert_eq!(guest.calls_of(cmd::ENSURE_CLAUDE_SESSION).len(), 1);
    assert!(w.host.output("c-parser", b"P"));
    assert!(guest.output("c-parser", b"G"));
    let first = |pane: &Entity<crate::term::TermPane>, cx: &mut VisualTestContext| {
        pane.read_with(cx, |p, _| {
            use alacritty_terminal::index::{Column, Line};
            p.parser().settle();
            p.parser().term.lock().grid()[Line(0)][Column(0)].c
        })
    };
    assert_eq!(first(&local, w.cx), 'P');
    assert_eq!(first(&remote, w.cx), 'G');
    w.cx.update(|window, cx| remote.update(cx, |p, cx| p.focus(window, cx)));
    w.cx.run_until_parked();
    assert_eq!(w.state().active_pane, 1);
    assert_eq!(w.view.read_with(w.cx, |v, _| v.target()), target);
    w.ws(|ws, cx| ws.swap(1, 0, cx));
    assert_eq!(pane(w.cx, 0), remote);
    assert_eq!(pane(w.cx, 1), local);
    w.mailbox.local(target.clone(), event::CORE_STATE, json!({"state":"down","revision":2,"error":"relay ended"}));
    w.cx.run_until_parked();
    assert_eq!(remote.read_with(w.cx, |p, _| p.phase()), crate::term::Phase::Waiting);
    assert_eq!(local.read_with(w.cx, |p, _| p.phase()), crate::term::Phase::Live(1));
    assert!(w.host.output("c-parser", b" still working"));
    assert!(guest.calls_of(cmd::PANE_REPOSITORY).is_empty());
    w.mailbox.removed(target);
    w.cx.run_until_parked();
    assert_eq!(pane(w.cx, 1), local);
    assert_eq!(w.view.read_with(w.cx, |v, _| v.target()), crate::identity::Target::ThisPc);
    assert!(w.state().seat(0).is_none());
    assert_eq!(w.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).len(), 1);
}

#[gpui::test]
fn removing_a_registration_drops_only_that_guest_model(cx: &mut TestAppContext) {
    let w = chats(cx, 1);
    let target = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = target.clone();
    guest.answer(cmd::CORE_STATE, up());
    guest.answer(cmd::WINDOW_STATE, demo::kept(&demo::chats_state(1, true)));
    assert!(w.mailbox.attachment(1, "guest".into(), guest));
    w.cx.run_until_parked();
    assert!(w.cx.update(|_, cx| crate::target_models(&target, cx).is_some()));
    w.mailbox.removed(target.clone());
    w.cx.run_until_parked();
    w.cx.update(|_, cx| {
        assert!(crate::target_models(&target, cx).is_none());
        assert_eq!(crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap().workspace, w.models.workspace);
    });
}

#[gpui::test]
fn retrying_an_unreadable_catalog_merges_once_and_registry_removal_forgets_all_layouts(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let guest = FakeHost::new();
    let env = crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap();
    let target = crate::identity::Target::Docker(env.clone());
    *guest.target.lock().unwrap() = target.clone();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    guest.answer(cmd::CORE_STATE, json!({"state":"stopped","revision":1}));
    guest.answer(cmd::WINDOW_STATE, json!({"readError":"busy"}));
    w.mailbox.attachment(1, "work".into(), guest.clone());
    w.cx.run_until_parked();
    assert!(w.state().merged.is_empty());
    assert_eq!(w.state().layout(), 1);
    guest.answer(cmd::WINDOW_STATE, demo::kept(&demo::chats_state(1, true)));
    let m = w.cx.update(|_, cx| crate::target_models(&target, cx).unwrap());
    m.workspace.update(w.cx, |ws, cx| ws.retry("read", cx));
    w.cx.run_until_parked();
    assert_eq!(w.state().seat(1).unwrap().target(), target);
    assert!(guest.calls_of(cmd::ENSURE_CLAUDE_SESSION).is_empty());
    w.ws(|ws, cx| ws.unseat(1, cx));
    w.mailbox.registry(vec![env]);
    w.cx.run_until_parked();
    assert!(w.state().seat(1).is_none());
    w.mailbox.removed(target.clone());
    w.mailbox.registry(Vec::new());
    w.cx.run_until_parked();
    assert!(w.state().merged.is_empty());
    assert!(w.state().boards.iter().flat_map(|b| b.slots.iter().flatten().flatten()).all(|p| p.target() != target));
}

#[gpui::test]
fn guest_board_uses_native_zoom_and_new_chat_defaults(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("a".repeat(32)).unwrap());
    guest.answer(cmd::CORE_STATE, up());
    guest.answer(cmd::WINDOW_STATE, demo::kept(&demo::chats_state(1, true)));
    guest.answer(cmd::LIST_ACCOUNTS, demo::accounts());
    guest.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 1));
    w.mailbox.attachment(1, "guest".into(), guest);
    w.cx.run_until_parked();
    let models = w.cx.update(|_, cx| cx.global::<crate::Targets>().0[1].1.clone());
    w.cx.update(|window, cx| crate::focus_target(models.clone(), None, window, cx));
    w.ws(|ws, cx| {
        let mut prefs = ws.prefs().clone();
        prefs.new_chat.worktree = false;
        prefs.new_chat.tools = true;
        ws.take_prefs(prefs, cx);
    });
    assert_eq!(models.workspace.read_with(w.cx, |ws, _| ws.start_in("/fresh")), (false, true));
    w.keys(&crate::keys::primary_chord("="));
    assert_eq!(w.state().ui_scale, 110);
    assert_eq!(models.workspace.read_with(w.cx, |ws, _| ws.state.ui_scale), 100);
}

#[gpui::test]
fn three_links_keep_equal_chats_helpers_accounts_and_polls_separate(cx: &mut TestAppContext) {
    use crate::Host;
    let w = chats(cx, 1);
    let mut hosts = vec![w.host.clone()];
    for digit in ["a", "b"] {
        let host = FakeHost::new();
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        *host.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from(digit.repeat(32)).unwrap());
        host.answer(cmd::CORE_STATE, up());
        host.answer(cmd::WINDOW_STATE, demo::kept(&demo::chats_state(1, true)));
        host.answer(cmd::LIST_ACCOUNTS, demo::accounts());
        host.answer(cmd::SESSIONS_META, json!([]));
        host.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 1));
        assert!(w.mailbox.attachment(hosts.len(), digit.into(), host.clone()));
        hosts.push(host);
    }
    w.cx.run_until_parked();
    let targets = w.cx.update(|_, cx| cx.global::<crate::Targets>().0.clone());
    assert_eq!(targets.len(), 3);
    let places = w.models.workspace.read_with(w.cx, |ws, _| ws.state.shown());
    assert_eq!(places.len(), 3);
    for (_, m) in &targets {
        assert!(places.contains(&crate::state::Place::new(&m.host.binding().target, "c-parser")));
        m.workspace.update(w.cx, |ws, _| {
            assert!(ws.state.find("c-parser").is_some());
            assert!(!ws.accounts().unwrap().is_empty());
            assert!(ws.begin_opening("helper"));
        });
    }
    let origin = hosts[1].binding();
    for _ in 0..256 {
        assert!(w.mailbox.scoped_event(origin.clone(), event::HELPERS, json!([]), 1, || true));
    }
    assert!(!w.mailbox.scoped_event(origin.clone(), event::HELPERS, json!([]), 1, || true));
    w.mailbox.local(origin.target.clone(), event::CORE_STATE, json!({"state":"down","revision":2,"error":"relay ended"}));
    w.cx.run_until_parked();
    for (i, (_, m)) in targets.iter().enumerate() {
        assert_eq!(m.core.read_with(w.cx, |c, _| c.link().state == LinkState::Up), i != 1);
        assert!(m.workspace.read_with(w.cx, |ws, _| ws.state.find("c-parser").is_some()));
        if i != 1 {
            assert!(w.mailbox.scoped_event(hosts[i].binding(), event::HELPERS, json!([]), 1, || true));
        }
    }
    let count = || hosts.iter().map(|h| h.calls_of(cmd::WORKTREE_REMOVALS).len()).collect::<Vec<_>>();
    let mut expected = count();
    expected[1] += 1;
    let mut back = up();
    back["revision"] = 3.into();
    w.mailbox.local(origin.target, event::CORE_STATE, back);
    w.cx.run_until_parked();
    assert_eq!(count(), expected);
}

#[gpui::test]
fn stale_start_click_after_disconnect_freeze_or_removal_cannot_reenter_the_sidebar(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let (guest, host) = attach_catalog(&mut w, &demo::chats_state(1, true), json!({"state":"stopped","revision":1}));
    let sidebar = w.view.read_with(w.cx, |view, _| view.sidebar.clone());
    // Keep the enabled button's actual click handler across redraws. Deliver
    // it inside an update, where a synchronous callback would borrow twice.
    let action = crate::sidebar::Sidebar::start_click(guest.clone());
    let click = |w: &mut W| {
        w.cx.update(|window, cx| sidebar.update(cx, |_, cx| action(window, cx)));
        w.cx.run_until_parked();
        assert!(w.host.calls_of(panels_cmd::ENVIRONMENT_START).is_empty());
        assert!(w.host.calls_of(panels_cmd::ENVIRONMENT_LIST).is_empty());
        assert!(host.calls_of(cmd::FLUSH_WINDOW_STATE).is_empty());
    };
    w.core(down(2));
    click(&mut w);
    w.core(replaced(3));
    guest.workspace.update(w.cx, |ws, cx| ws.freeze(cx));
    click(&mut w);
    assert!(guest.workspace.read_with(w.cx, |ws, _| ws.frozen()));
    guest.workspace.update(w.cx, |ws, cx| ws.thaw(cx));
    w.mailbox.removed(guest.host.binding().target);
    w.cx.run_until_parked();
    click(&mut w);
}

#[gpui::test]
fn failed_guest_attach_leaves_the_native_workspace_editable(cx: &mut TestAppContext) {
    let kept = demo::kept(&demo::chats_state(1, true));
    let mut w = open_as(cx, kept, up(), json!([]), |host| {
        host.answer(cmd::FLUSH_WINDOW_STATE, json!({"seq":999}));
        host.answer(
            panels_cmd::ENVIRONMENT_LIST,
            json!({
                "revision":0, "activeId":null, "available":true, "canCreate":true,
                "environments":[{"id":"test","name":"work","status":"Running"}]
            }),
        );
        host.fail(panels_cmd::ENVIRONMENT_ATTACH, Some("Test attachment refused"));
    });
    let before = w.state();
    w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
    w.cx.run_until_parked();
    w.cx.update(|window, cx| assert!(crate::panels::drive("environment", "attach work", window, cx)));
    w.cx.run_until_parked();
    assert_eq!(w.host.calls_of(panels_cmd::ENVIRONMENT_ATTACH).len(), 1);
    assert!(!w.models.workspace.read_with(w.cx, |v, _| v.frozen()));
    assert_eq!(w.state().chats().count(), before.chats().count());
}

#[gpui::test]
fn stale_queued_events_do_not_open_a_chat_on_the_next_attachment(cx: &mut TestAppContext) {
    use std::sync::atomic::{AtomicU64, Ordering};
    let mut w = chats(cx, 1);
    let before = w.state().active.clone();
    let id = w.state().chats().find(|c| before.as_deref() != Some(c.id.as_str())).unwrap().id.clone();
    let attachment = Arc::new(AtomicU64::new(8));
    let guard = attachment.clone();
    let open = crate::desktop::event::OPEN_CHAT;
    assert!(w.mailbox.trusted_scoped_event(open, json!({"chatId":id}), move || guard.load(Ordering::Acquire) == 8));
    assert!(w.mailbox.scoped_event(Default::default(), event::STATE_SAVED, json!({"seq":999,"error":null}), 128, {
        let guard = attachment.clone();
        move || guard.load(Ordering::Acquire) == 8
    }));
    attachment.store(9, Ordering::Release);
    w.cx.run_until_parked();
    assert_eq!(w.state().active, before);
    assert!(w.models.workspace.read_with(w.cx, |v, _| v.saved_sequence()) < 999);

    // A host-generated click still reaches the pump after This PC's
    // reader exhausts its event allowance.
    for _ in 0..256 {
        assert!(w.mailbox.scoped_event(Default::default(), event::STATE_SAVED, Value::Null, 0, || false));
    }
    assert!(!w.mailbox.scoped_event(Default::default(), event::STATE_SAVED, Value::Null, 0, || false));
    assert!(w.mailbox.native_event((9, 1), open, json!({"chatId":id}), || true));
    w.cx.run_until_parked();
    assert_eq!(w.state().active.as_deref(), Some(id.as_str()));
}

#[gpui::test]
fn identical_local_keys_do_not_match_across_targets(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let select = |digit: &str| crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from(digit.repeat(32)).unwrap());
    *w.host.target.lock().unwrap() = select("a");
    assert!(w.ws(|ws, _| ws.begin_opening("helper")));
    let account = "/accounts/anthropic/work";
    w.models.status.update(w.cx, |status, cx| status.forget_usage(account, cx));
    let before = w.state().active.clone();
    let id = w.state().chats().find(|c| before.as_deref() != Some(c.id.as_str())).unwrap().id.clone();
    let open = |target| {
        w.mailbox.scoped_event(
            crate::identity::Binding { target, ..Default::default() },
            crate::desktop::event::OPEN_CHAT,
            json!({"chatId":id}),
            100,
            || true,
        )
    };
    assert!(open(select("a")));
    *w.host.target.lock().unwrap() = select("b");
    w.cx.run_until_parked();
    assert_eq!(w.models.workspace.read_with(w.cx, |ws, _| ws.state.active.clone()), before);
    assert!(!w.models.workspace.read_with(w.cx, |ws, _| ws.is_opening("helper")));
    assert_eq!(w.models.status.read_with(w.cx, |status, _| status.usage_gen(account)), 0);
    assert!(open(select("b")));
    w.cx.run_until_parked();
    assert_eq!(w.state().active.as_deref(), Some(id.as_str()));
    *w.host.target.lock().unwrap() = select("a");
    assert!(w.ws(|ws, _| ws.is_opening("helper")));
    assert_eq!(w.models.status.read_with(w.cx, |status, _| status.usage_gen(account)), 1);
}

#[gpui::test]
fn a_coalesced_reconnect_to_the_same_process_refreshes_workspace_snapshots(cx: &mut TestAppContext) {
    let helpers = crate::dialogs::cmd::BACKGROUND_HELPERS;
    let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
        host.answer(helpers, json!([]));
        host.answer(cmd::WORKTREE_REMOVALS, json!([]));
    });
    let calls = || (w.host.calls_of(helpers).len(), w.host.calls_of(cmd::WORKTREE_REMOVALS).len());
    assert_eq!(calls(), (1, 1));
    w.host.answer(cmd::WORKTREE_REMOVALS, json!([{"id":"c-gone","name":"after reconnect"}]));
    let mut same = up();
    same["revision"] = json!(3);
    w.mailbox.native_event((0, 2), event::CORE_STATE, json!({"state":"starting","revision":2}), || true);
    w.mailbox.native_event((0, 3), event::CORE_STATE, same.clone(), || true);
    w.cx.run_until_parked();
    assert_eq!(calls(), (2, 2));
    w.mailbox.native_event((0, 3), event::CORE_STATE, same, || true);
    w.cx.run_until_parked();
    assert_eq!(calls(), (2, 2));
    assert!(w.notice_of("removing").unwrap().contains("after reconnect"));
}

#[gpui::test]
fn guest_open_waits_for_the_shared_board_and_survives_a_restamped_reader(cx: &mut TestAppContext) {
    use crate::desktop::ToastClick;
    let mut w = open_as(cx, json!({}), up(), json!([]), |host| host.defer(cmd::WINDOW_STATE));
    let (guest, host) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
    let origin = guest.host.binding();
    let target = origin.target.clone();
    let click = ToastClick { origin, chat_id: Some("c-notes".into()), review: false };
    let owner = guest.host.clone();
    assert!(click.clone().open_chat(&w.mailbox, move |b| owner.binding().target == b.target));
    host.reconnect(7);
    w.cx.run_until_parked();
    assert!(w.state().home_chat().is_none());
    assert!(w.host.resolve(cmd::WINDOW_STATE, Ok(demo::kept(&demo::chats_state(1, true)))));
    w.cx.run_until_parked();
    assert_eq!(w.state().home_chat(), Some(&crate::state::Place::new(&target, "c-notes")));
    w.mailbox.removed(target);
    w.cx.run_until_parked();
    let before = w.state().home_chat().cloned();
    assert!(click.open_chat(&w.mailbox, |_| true));
    w.cx.run_until_parked();
    assert_eq!(w.state().home_chat(), before.as_ref());
}

#[gpui::test]
fn last_toast_wins_across_targets_while_the_shared_board_waits_for_retry(cx: &mut TestAppContext) {
    use crate::{
        Host,
        desktop::ToastClick,
        identity::{EnvironmentId, Target},
        state::Place,
    };
    let mut w = open(cx, json!({"readError": "in use"}));
    let saved = demo::chats_state(1, true);
    let (b, _) = attach_catalog(&mut w, &saved, up());
    let a = FakeHost::new();
    a.session_paths_as(crate::SessionPaths::GuestLinux(2));
    *a.target.lock().unwrap() = Target::Docker(EnvironmentId::try_from("a".repeat(32)).unwrap());
    a.answer(cmd::CORE_STATE, up());
    a.answer(cmd::WINDOW_STATE, demo::kept(&saved));
    a.answer(cmd::LIST_ACCOUNTS, demo::accounts());
    assert!(w.mailbox.attachment(1, "first".into(), a.clone()));
    w.cx.run_until_parked();
    for origin in [b.host.binding(), a.binding()] {
        let click = ToastClick { origin, chat_id: Some("c-notes".into()), review: false };
        assert!(click.open_chat(&w.mailbox, |_| true));
        w.cx.run_until_parked();
    }
    assert!(w.state().home_chat().is_none());
    w.host.answer(cmd::WINDOW_STATE, demo::kept(&saved));
    w.ws(|ws, cx| ws.retry("read", cx));
    assert_eq!(w.state().home_chat(), Some(&Place::new(&a.binding().target, "c-notes")));
}

#[gpui::test]
fn adoption_reports_the_shared_board_read_error(cx: &mut TestAppContext) {
    use crate::status::cmd::{ORPHAN_LIVE, ORPHAN_SESSIONS};
    let mut w = open(cx, json!({"readError": "in use"}));
    let (guest, host) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
    host.answer(
        ORPHAN_SESSIONS,
        json!([{
            "id":"lost", "provider":"claude", "start":{"generation":1,"core":"c1"},
            "cwd":"/work", "accountPath":demo::accounts()[0]["path"]
        }]),
    );
    host.answer(ORPHAN_LIVE, json!(true));
    guest.status.update(w.cx, |v, cx| v.scan(cx));
    w.cx.run_until_parked();
    guest.status.update(w.cx, |v, cx| v.adopt("lost", cx));
    w.cx.run_until_parked();
    guest.workspace.read_with(w.cx, |ws, _| {
        assert!(ws.state.find("lost").is_none());
        let notice = ws.notices().into_iter().find(|n| n.key == "orphan").unwrap();
        assert!(notice.text.contains("shared board") && notice.text.contains("Retry"), "{}", notice.text);
    });
}

/// The dialog went as if the changes were made.
#[gpui::test]
fn what_the_person_allowed_and_was_not_made_is_said_until_dismissed(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    assert_eq!(w.notice_of("not-made"), None);
    w.event(event::SETTINGS_NOT_MADE, Value::Null);
    assert!(w.notice_of("not-made").is_some_and(|says| says.contains("were not made")));
    w.ws(|w, cx| w.dismiss("not-made", cx));
    assert_eq!(w.notice_of("not-made"), None);
}

#[gpui::test]
fn guest_toasts_have_a_per_target_cooldown_and_plain_bounded_titles(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let (_, host) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
    let waiting =
        json!([{"id":"c-parser","meta":{"status":"waiting","title":format!("bad\n\u{202e}{}", "a".repeat(200)),"titleRenamed":true}}]);
    for _ in 0..2 {
        host.answer(cmd::SESSIONS_META, waiting.clone());
        w.tick();
        host.answer(cmd::SESSIONS_META, json!([]));
        w.tick();
    }
    w.ws(|ws, cx| ws.on_notice("Ready".into(), "".into(), None, cx));
    {
        let n = w.host.desktop.notices.lock().unwrap();
        assert_eq!(n.len(), 2);
        assert!(n[0].body.starts_with("“bad"));
        assert!(!n[0].body.contains(['\n', '\u{202e}']));
        assert!(n[0].body.chars().count() <= 100);
        assert_eq!(n[1].title, "This PC · Ready");
    }
    w.cx.executor().advance_clock(Duration::from_secs(31));
    host.answer(cmd::SESSIONS_META, waiting);
    w.tick();
    assert_eq!(w.host.desktop.notices.lock().unwrap().len(), 3);
}

#[gpui::test]
fn reconnected_sidebar_waits_for_the_new_helper_snapshot(cx: &mut TestAppContext) {
    use crate::dialogs::cmd::BACKGROUND_HELPERS;
    let mut w = chats(cx, 1);
    let (guest, host) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
    let target = guest.host.binding().target;
    let rows = crate::dialogs::demo::helpers();
    guest.workspace.update(w.cx, |ws, cx| {
        ws.on_helpers(serde_json::from_value(rows.clone()).unwrap(), None, cx);
        assert!(ws.sidebar_helper_count(0, cx) > 0);
    });
    host.defer(BACKGROUND_HELPERS);
    w.mailbox.local(target.clone(), event::CORE_STATE, down(2));
    w.cx.run_until_parked();
    w.mailbox.local(target, event::CORE_STATE, replaced(3));
    w.cx.run_until_parked();
    assert_eq!(guest.workspace.read_with(w.cx, |ws, cx| ws.sidebar_helper_count(0, cx)), 0);
    assert!(host.resolve(BACKGROUND_HELPERS, Ok(rows)));
    w.cx.run_until_parked();
    assert!(guest.workspace.read_with(w.cx, |ws, cx| ws.sidebar_helper_count(0, cx)) > 0);
}

#[gpui::test]
fn sidebar_skips_offline_helpers_and_hidden_shortcuts(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let mut saved = demo::chats_state(1, true);
    saved.sidebar.folded = true;
    saved.clear_board(0);
    let (guest, _) = attach_catalog(&mut w, &saved, up());
    let target = guest.host.binding().target;
    guest.workspace.update(w.cx, |ws, cx| {
        ws.on_helpers(serde_json::from_value(crate::dialogs::demo::helpers()).unwrap(), None, cx);
        assert!(ws.sidebar_helper_count(0, cx) > 0);
        ws.show_chat("c-parser", cx);
    });
    w.cx.run_until_parked();
    assert_eq!(w.state().layout(), 1);
    assert!(!w.ws(|ws, cx| ws.digit(2, cx)));
    w.mailbox.local(target, event::CORE_STATE, down(2));
    w.cx.run_until_parked();
    assert_eq!(guest.workspace.read_with(w.cx, |ws, cx| ws.sidebar_helper_count(0, cx)), 0);
    w.ws(|ws, cx| {
        ws.show_chat("c-parser", cx);
        ws.state.sidebar.folded = true;
    });
    assert!(!w.ws(|ws, cx| ws.digit(2, cx)));
}

#[gpui::test]
fn guest_wait_uses_the_desktop_and_opens_only_the_originating_catalog(cx: &mut TestAppContext) {
    use crate::Host;
    use crate::desktop::ToastClick;
    let mut w = chats(cx, 1);
    let (guest, host) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
    let binding = host.binding();
    w.mailbox.scoped_event(binding.clone(), event::NOTIFY, json!({"title":"fake","body":"text"}), 64, || true);
    host.answer(cmd::SESSIONS_META, json!([{"id":"c-parser","meta":{"status":"waiting_for_input"}}]));
    w.tick();
    w.tick();
    assert!(host.desktop.notices.lock().unwrap().is_empty());
    let notices = w.host.desktop.notices.lock().unwrap().clone();
    assert_eq!(notices.len(), 1);
    let notice = notices.into_iter().next().unwrap();
    assert_eq!(notice.title, "guest · Claude Code is waiting");
    assert_eq!(notice.origin, binding);
    assert_eq!(notice.chat_id.as_deref(), Some("c-parser"));
    let click = ToastClick { origin: notice.origin, chat_id: notice.chat_id, review: false };
    let live = guest.host.clone();
    assert!(click.clone().open_chat(&w.mailbox, move |b| live.binding() == *b));
    w.cx.run_until_parked();
    assert_eq!(w.state().focus_target(), Some(binding.target));
    w.ws(|ws, cx| ws.open_chat("c-parser", cx));
    let live = guest.host.clone();
    assert!(click.open_chat(&w.mailbox, move |b| live.binding() == *b));
    host.reconnect(7);
    w.cx.run_until_parked();
    assert_eq!(w.state().focus_target(), Some(crate::identity::Target::ThisPc));
}

#[gpui::test]
fn a_toast_callback_cannot_open_an_identically_named_chat_after_a_round_trip(cx: &mut TestAppContext) {
    use crate::desktop::ToastClick;
    use std::sync::atomic::{AtomicU64, Ordering};
    let mut w = chats(cx, 1);
    let before = w.state().active.clone();
    let id = w.state().chats().find(|c| before.as_deref() != Some(c.id.as_str())).unwrap().id.clone();
    let attachment = Arc::new(AtomicU64::new(8));
    let inbox = w.mailbox.clone();
    let display = |generation| {
        let attachment = attachment.clone();
        let inbox = inbox.clone();
        ToastClick { origin: crate::identity::Binding { generation, ..Default::default() }, chat_id: Some(id.clone()), review: false }
            .activation(move |click| {
                let attachment = attachment.clone();
                click.open_chat(&inbox, move |origin| {
                    let selected = attachment.load(Ordering::Acquire);
                    selected.is_multiple_of(2) && selected == origin.generation
                });
            })
    };
    let old_toast = display(8);
    old_toast(None); // A click admitted just before the switch.
    attachment.store(9, Ordering::Release);
    old_toast(None);
    attachment.store(10, Ordering::Release);
    old_toast(None); // A click on a toast left in the notification center.
    w.cx.run_until_parked();
    assert_eq!(w.state().active, before);
    display(10)(None);
    w.cx.run_until_parked();
    assert_eq!(w.state().active.as_deref(), Some(id.as_str()));
}

#[gpui::test]
fn the_environments_opened_during_startup_load_on_each_coordinator(cx: &mut TestAppContext) {
    let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), json!({"state":"starting"}), json!([]), |host| {
        host.answer(panels_cmd::ENVIRONMENT_LIST, json!({"revision":1,"available":true,"canCreate":true,"environments":[]}));
    });
    w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
    w.cx.run_until_parked();
    assert!(w.host.calls_of(panels_cmd::ENVIRONMENT_LIST).is_empty());
    for revision in 1..=2 {
        let mut state = up();
        state["revision"] = json!(revision);
        w.core(state);
        let checks = w.host.calls_of(panels_cmd::ENVIRONMENT_LIST).into_iter().filter(|args| args["checkStatus"] == true).count();
        assert_eq!(checks, revision);
    }
}

#[gpui::test]
fn a_legacy_active_id_never_switches_away_from_this_pc(cx: &mut TestAppContext) {
    let w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
        host.answer(cmd::FLUSH_WINDOW_STATE, json!({"seq":999}));
        host.answer(
            panels_cmd::ENVIRONMENT_LIST,
            json!({
                "revision":7,"activeId":"guest","available":true,"canCreate":false,"environments":[],"registryError":"unreadable registry"
            }),
        );
    });
    w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
    w.cx.run_until_parked();
    assert!(w.host.calls_of(panels_cmd::ENVIRONMENT_ATTACH).is_empty());
    assert_eq!(w.models.host.binding().target, crate::identity::Target::ThisPc);
}

/// The core up anew: another pid, a newer revision (a core replaced).
fn replaced(revision: u64) -> Value {
    let mut core = demo::core();
    core.pid += revision as u32;
    serde_json::to_value(CoreState { state: LinkState::Up, core: Some(core), error: None, revision, ..Default::default() }).unwrap()
}

fn down(revision: u64) -> Value {
    serde_json::to_value(CoreState { state: LinkState::Down, core: None, error: Some("gone".into()), revision, ..Default::default() })
        .unwrap()
}

impl W<'_> {
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn seats(&mut self) -> Vec<Option<String>> {
        let s = self.state();
        (0..s.layout()).map(|i| s.seat(i).map(|p| p.id().to_owned())).collect()
    }

    fn renders(&mut self) -> (usize, usize, usize) {
        self.view.read_with(self.cx, |v, cx| (v.title_bar.read(cx).renders, v.sidebar.read(cx).renders, v.board.read(cx).renders))
    }

    fn terminal_of(&mut self, id: &str) -> Option<gpui::EntityId> {
        self.view.read_with(self.cx, |v, cx| v.board.read(cx).terminal_of(id).map(|t| t.entity_id()))
    }

    /// Everything chat `id`'s session wrote is parsed, and drawn if it is shown.
    fn settle(&mut self, id: &str) {
        self.view.read_with(self.cx, |v, cx| v.board.read(cx).terminal_of(id).unwrap().read(cx).parser().settle());
        self.cx.run_until_parked();
    }

    fn focus(&mut self, id: &str) {
        let board = self.view.read_with(self.cx, |v, _| v.board.clone());
        let id = id.to_owned();
        self.cx.update(|window, cx| board.update(cx, |b, cx| b.focus_chat(&id, window, cx)));
        self.cx.run_until_parked();
    }
}

fn s(v: &str) -> Option<String> {
    Some(v.to_owned())
}

#[gpui::test]
fn the_first_start_imports_0_19s_list_and_writes_it_at_once(cx: &mut TestAppContext) {
    let old = serde_json::to_value(crate::import::fixture()).unwrap();
    let mut w = open(cx, json!({ "saved": null, "old": old }));
    let state = w.state();
    assert_eq!(state.chats().count(), 7);
    assert_eq!(state.folders.len(), 3);
    assert_eq!(state.layout(), 2);
    assert!(state.imported.as_ref().unwrap().ok);
    assert_eq!(w.models.workspace.read_with(w.cx, |w, _| w.notice()), None);
    let saves = w.saves();
    assert!(!saves.is_empty(), "written at once");
    assert_eq!(saves[0].chats().count(), 7);
}

/// 0.19's sound and new-chat boxes go to the host as its list is
/// imported, which keeps them where Settings does; the window takes the
/// host's answer, so the new-chat dialog starts as 0.19's did, and a
/// notification plays as Settings says from then on.
#[gpui::test]
fn the_import_hands_0_19s_choices_to_settings_and_the_window_follows_settings(cx: &mut TestAppContext) {
    let old = serde_json::to_value(crate::import::fixture()).unwrap();
    let mut w = open_as(cx, json!({ "saved": null, "old": old }), up(), json!([]), |h| {
        h.respond(panels_cmd::IMPORT_WINDOW_PREFS, |a| json!({ "prefs": { "sound": a["sound"], "newChat": a["newChat"] }, "theme": null }));
    });
    let asked = w.host.calls_of(panels_cmd::IMPORT_WINDOW_PREFS);
    assert_eq!(asked, [json!({ "sound": false, "newChat": { "worktree": false, "tools": true }, "theme": "dark" })]);
    assert_eq!(w.models.shell.read_with(w.cx, |s, _| s.pref()), ThemePref::Light, "the host kept a theme of its own");
    let prefs = w.models.workspace.read_with(w.cx, |w, _| w.prefs().clone());
    assert!(!prefs.sound);
    // The list was written with them at once, and again without them once
    // the host had them.
    w.cx.executor().advance_clock(workspace::GAP);
    w.cx.run_until_parked();
    let saves = w.saves();
    assert!(saves[0].prefs_to_import.is_some() && saves.last().unwrap().prefs_to_import.is_none());
    let start = w.models.workspace.read_with(w.cx, |w, _| w.new_chat_start());
    assert!(!start.worktree && start.tools, "as 0.19's dialog started");
    w.ws(|w, cx| w.on_notice("Done".into(), "It is done".into(), None, cx));
    // Settings turns it on: the next one plays it.
    w.ws(|w, cx| w.take_prefs(Prefs { sound: true, ..prefs }, cx));
    w.ws(|w, cx| w.on_notice("Done".into(), "Again".into(), None, cx));
    let sounds: Vec<bool> = w.host.desktop.notices.lock().unwrap().iter().map(|n| n.sound).collect();
    assert_eq!(sounds, [false, true]);
}

/// The 0.19 → 0.20.0 → 0.20.1 path: a list 0.20.0 wrote after importing
/// 0.19's kept its sound and new-chat boxes in the window's own file, where
/// Settings did not look, and no theme; the host reads 0.19's store again
/// for it (`oldPrefs`). All go to the host, and once it has them the list
/// is written without them, so the store is not read again.
#[gpui::test]
fn choices_0_20_0_imported_into_the_list_go_to_settings(cx: &mut TestAppContext) {
    let mut saved = serde_json::to_value(demo::chats_state(1, true)).unwrap();
    saved["notify"] = json!({ "sound": false });
    saved["newChat"]["worktree"] = json!(false);
    saved["newChat"]["tools"] = json!(true);
    let store = json!({ "luna.theme": "dark", "luna.chats": "{}" });
    let mut w = open_as(cx, json!({ "saved": saved, "oldPrefs": store }), up(), json!([]), |h| {
        h.respond(
            panels_cmd::IMPORT_WINDOW_PREFS,
            |a| json!({ "prefs": { "sound": a["sound"], "newChat": a["newChat"] }, "theme": a["theme"] }),
        );
    });
    let asked = w.host.calls_of(panels_cmd::IMPORT_WINDOW_PREFS);
    assert_eq!(asked, [json!({ "sound": false, "newChat": { "worktree": false, "tools": true }, "theme": "dark" })]);
    assert!(!w.models.workspace.read_with(w.cx, |w, _| w.prefs().sound));
    assert_eq!(w.models.shell.read_with(w.cx, |s, _| s.pref()), ThemePref::Dark);
    assert_eq!(w.state().chats().count(), 7, "the list is not imported again");
    let written: Value = serde_json::from_str(w.host.sends_of(cmd::SAVE_WINDOW_STATE).last().unwrap()["text"].as_str().unwrap()).unwrap();
    assert_eq!(written.get("notify"), None);
    assert_eq!(written["newChat"].get("worktree"), None);
    assert_eq!(written.get("prefsToImport"), None);
    assert!(!crate::import::reads_old_prefs_again(&written));
}

/// 0.19's choices stay in the list until the host has written them: the
/// import's write of the list comes first and holds them, and a host that
/// could not write them (or a quit before its answer) leaves them there for
/// the next start, which hands them over again.
#[gpui::test]
fn choices_the_host_did_not_keep_are_handed_over_at_the_next_start(cx: &mut TestAppContext) {
    let old = serde_json::to_value(crate::import::fixture()).unwrap();
    let mut w = open_as(cx, json!({ "saved": null, "old": old }), up(), json!([]), |h| {
        h.answer(panels_cmd::WINDOW_PREFS, json!({}));
        h.fail(panels_cmd::IMPORT_WINDOW_PREFS, Some("disk full"));
    });
    let saves = w.host.sends_of(cmd::SAVE_WINDOW_STATE);
    assert!(!saves.is_empty());
    let first: Value = serde_json::from_str(saves[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(first["prefsToImport"]["sound"], json!(false), "written with the list, before the host has them");
    assert!(w.state().prefs_to_import.is_some(), "still to hand over");
    // Settings is not kept waiting by a failure.
    assert!(w.models.workspace.read_with(w.cx, |w, _| w.settled_prefs().is_some()));
}

#[gpui::test]
fn choices_kept_in_the_list_are_handed_over_again(cx: &mut TestAppContext) {
    let mut saved = serde_json::to_value(demo::chats_state(1, true)).unwrap();
    saved["prefsToImport"] = json!({ "sound": false, "theme": "dark" });
    let mut w = open_as(cx, json!({ "saved": saved }), up(), json!([]), |h| {
        h.answer(panels_cmd::IMPORT_WINDOW_PREFS, json!({ "prefs": { "sound": false }, "theme": "dark" }));
    });
    assert_eq!(w.host.calls_of(panels_cmd::IMPORT_WINDOW_PREFS), [json!({ "sound": false, "theme": "dark" })]);
    assert_eq!(w.state().prefs_to_import, None);
    let written: Value = serde_json::from_str(w.host.sends_of(cmd::SAVE_WINDOW_STATE).last().unwrap()["text"].as_str().unwrap()).unwrap();
    assert_eq!(written.get("prefsToImport"), None);
}

/// 0.19's theme, taken by the host where none was kept here, is the
/// window's at once; one chosen with the button meanwhile stays. A store
/// that kept only its theme has no list to import, and still gives it.
#[gpui::test]
fn the_theme_the_host_took_from_0_19_is_shown(cx: &mut TestAppContext) {
    let old = json!({ "luna.theme": "dark", "luna.sidebar": "off" });
    let mut w = open_as(cx, json!({ "saved": null, "old": old }), up(), json!([]), |h| {
        h.answer(panels_cmd::IMPORT_WINDOW_PREFS, json!({ "prefs": {}, "theme": "dark" }));
    });
    assert_eq!(w.host.calls_of(panels_cmd::IMPORT_WINDOW_PREFS), [json!({ "theme": "dark" })]);
    assert_eq!(w.models.shell.read_with(w.cx, |s, _| s.pref()), ThemePref::Dark);
    w.cx.update(|_, cx| w.models.cycle_theme(cx));
    w.ws(|_, cx| cx.emit(workspace::ThemeTaken(ThemePref::Light)));
    assert_eq!(w.models.shell.read_with(w.cx, |s, _| s.pref()), ThemePref::System, "the button's choice stays");
}

#[gpui::test]
fn a_list_that_imported_nothing_hands_no_choices_to_settings(cx: &mut TestAppContext) {
    let mut saved = serde_json::to_value(demo::chats_state(1, true)).unwrap();
    saved["notify"] = json!({ "sound": false });
    saved["newChat"]["tools"] = json!(true);
    saved.as_object_mut().unwrap().remove("imported");
    let w = open(cx, json!({ "saved": saved }));
    assert!(w.host.calls_of(panels_cmd::IMPORT_WINDOW_PREFS).is_empty());
}

/// Settings has no preferences to show or change while the host takes
/// 0.19's, and then has the host's answer: a change made then is never
/// made over a copy older than the import.
#[gpui::test]
fn settings_waits_for_the_import_of_0_19s_choices(cx: &mut TestAppContext) {
    let old = serde_json::to_value(crate::import::fixture()).unwrap();
    let w = open_as(cx, json!({ "saved": null, "old": old }), up(), json!([]), |h| h.defer(panels_cmd::IMPORT_WINDOW_PREFS));
    assert_eq!(w.models.workspace.read_with(w.cx, |w, _| w.settled_prefs().cloned()), None);
    let imported = json!({ "sound": false, "newChat": { "worktree": false, "tools": true }, "gsyncAsk": true });
    assert!(w.host.resolve(panels_cmd::IMPORT_WINDOW_PREFS, Ok(json!({ "prefs": imported }))));
    w.cx.run_until_parked();
    let settled = w.models.workspace.read_with(w.cx, |w, _| w.settled_prefs().cloned()).unwrap();
    let mut expected = imported;
    expected["editor"] = json!("");
    assert_eq!(serde_json::to_value(settled).unwrap(), expected);
}

#[gpui::test]
fn an_import_that_fails_starts_empty_and_says_so_until_dismissed(cx: &mut TestAppContext) {
    let mut w = open(cx, json!({ "saved": null, "oldError": "the store does not open" }));
    assert_eq!(w.state().chats().count(), 0);
    let notice = w.models.workspace.read_with(w.cx, |w, _| w.notice()).unwrap();
    assert!(notice.contains("could not be read") && notice.contains("does not open"), "{notice}");
    // Not written: the next start (or Retry) tries again.
    assert!(w.saves().is_empty());
    let import = w.notices().into_iter().find(|n| n.key == "import").unwrap();
    assert!(import.retry && import.ok);
    w.ws(|w, cx| w.dismiss_notice(cx));
    assert_eq!(w.models.workspace.read_with(w.cx, |w, _| w.notice()), None);
    w.cx.executor().advance_clock(workspace::GAP);
    w.cx.run_until_parked();
    assert!(w.saves().last().unwrap().imported.as_ref().unwrap().seen);
}

#[gpui::test]
fn a_store_without_a_chat_list_is_nothing_to_import(cx: &mut TestAppContext) {
    let mut w = open(cx, json!({ "saved": null, "old": { "luna.theme": "dark", "luna.sidebar": "off" } }));
    assert_eq!(w.models.workspace.read_with(w.cx, |w, _| w.notice()), None);
    assert!(w.notices().is_empty());
    assert_eq!(w.saves().len(), 1, "written, so a later start does not look again");
}

#[gpui::test]
fn a_list_that_holds_no_folders_is_a_failed_import_not_an_empty_one(cx: &mut TestAppContext) {
    let old = json!({ "luna.chats": r#"{"state":{},"version":2}"# });
    let mut w = open(cx, json!({ "saved": null, "old": old }));
    assert!(w.notice_of("import").unwrap().contains("no folder list"));
    assert!(w.saves().is_empty());
}

/// A list older than the import reads (v0.1.0's, version 0) is said in a
/// line with no Retry, nothing of it is written, and once seen it is not
/// asked for again.
#[gpui::test]
fn a_list_too_old_to_read_says_so_without_retry_and_writes_nothing(cx: &mut TestAppContext) {
    let old = json!({ "luna.chats": r#"{"state":{"folders":[{"path":"/x","chats":[]}]},"version":0}"# });
    let mut w = open(cx, json!({ "saved": null, "old": old }));
    let import = w.notices().into_iter().find(|n| n.key == "import").unwrap();
    assert!(import.text.contains("from an older Luna could not be imported"), "{}", import.text);
    assert!(!import.retry && import.ok);
    assert_eq!(w.state().folders.len(), 0);
    assert!(w.saves().is_empty(), "nothing written");
    assert!(!w.state().import_retryable());
    w.ws(|w, cx| w.retry("import", cx));
    assert_eq!(w.host.calls_of(cmd::WINDOW_STATE).len(), 1, "Retry asks nothing");
    w.ws(|w, cx| w.dismiss_notice(cx));
    w.cx.executor().advance_clock(workspace::GAP);
    w.cx.run_until_parked();
    let imported = w.saves().last().unwrap().imported.clone().unwrap();
    assert!(imported.older && imported.seen && imported.why.unwrap().contains("version 0"));
}

/// An import that left rows out says so, naming the copy the host kept.
#[gpui::test]
fn an_import_that_left_rows_out_names_the_copy_kept(cx: &mut TestAppContext) {
    let list = json!({ "state": { "folders": [
        { "id": "f1", "path": "/a", "chats": [{ "id": "c1", "provider": "claude", "account": "w" }, "not a chat"] },
        { "id": "f2" },
    ] }, "version": 2 });
    let old = json!({ "luna.chats": list.to_string() });
    let mut w = open(cx, json!({ "saved": null, "old": old, "oldKept": "C:\\data\\window\\chats.kept-1-ab.json" }));
    assert_eq!(w.state().chats().count(), 1);
    let kept = w.notice_of("kept").unwrap();
    assert!(kept.contains("1 chat could not be read") && kept.contains("1 folder could not be read"), "{kept}");
    assert!(kept.contains("chats.kept-1-ab.json"), "{kept}");
    assert_eq!(w.saves().last().unwrap().chats().count(), 1, "what read is written");
}

/// A failed import is tried again by Retry while the list is still empty:
/// it then imports, and is written.
#[gpui::test]
fn retry_imports_what_failed_before(cx: &mut TestAppContext) {
    let mut w = open(cx, json!({ "saved": null, "oldError": "the store changed while it was copied" }));
    assert_eq!(w.state().chats().count(), 0);
    let old = serde_json::to_value(crate::import::fixture()).unwrap();
    w.host.answer(cmd::WINDOW_STATE, json!({ "saved": null, "old": old }));
    w.ws(|w, cx| w.retry("import", cx));
    assert_eq!(w.state().chats().count(), 7);
    assert_eq!(w.notice_of("import"), None);
    assert_eq!(w.saves().last().unwrap().chats().count(), 7);
    // Once there are chats, Retry asks nothing.
    w.ws(|w, cx| w.retry("import", cx));
    assert_eq!(w.host.calls_of(cmd::WINDOW_STATE).len(), 2);
}

/// Retry asks one read at a time, and an answer that comes after the list
/// was changed is let go of: it would put the list back over the change.
#[gpui::test]
fn a_retry_is_asked_once_and_a_late_answer_does_not_undo_a_change(cx: &mut TestAppContext) {
    let mut w = open(cx, json!({ "saved": null, "oldError": "the store changed while it was copied" }));
    let pinned = w.state().sidebar.pinned;
    w.host.defer(cmd::WINDOW_STATE);
    w.ws(|w, cx| w.retry("import", cx));
    w.ws(|w, cx| w.retry("import", cx));
    assert_eq!(w.host.calls_of(cmd::WINDOW_STATE).len(), 2, "one read under way at a time");
    w.ws(|w, cx| w.toggle_sidebar(cx));
    let old = serde_json::to_value(crate::import::fixture()).unwrap();
    assert!(w.host.resolve(cmd::WINDOW_STATE, Ok(json!({ "saved": null, "old": old.clone() }))));
    w.cx.run_until_parked();
    assert_eq!(w.state().chats().count(), 0, "the late answer let go of");
    assert_eq!(w.state().sidebar.pinned, !pinned, "the change stays");
    // Asked again, with nothing changed meanwhile: taken.
    w.ws(|w, cx| w.retry("import", cx));
    assert_eq!(w.host.calls_of(cmd::WINDOW_STATE).len(), 3);
    assert!(w.host.resolve(cmd::WINDOW_STATE, Ok(json!({ "saved": null, "old": old }))));
    w.cx.run_until_parked();
    assert_eq!(w.state().chats().count(), 7);
}

/// The app quits once the host says the list is written: until then it
/// waits, and a quit asked again asks nothing more. Where the host could
/// not write it, the window comes up and says so, with Retry and Quit
/// anyway; one the host would not even take is said at once.
#[gpui::test]
fn a_quit_waits_for_the_list_and_one_not_saved_keeps_the_window(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.cx.executor().advance_clock(workspace::GAP);
    w.ws(|w, cx| w.set_layout(3, cx));
    w.ws(|w, cx| w.set_layout(4, cx));
    w.host.defer(cmd::FLUSH_WINDOW_STATE);
    w.cx.update(|_, cx| cx.default_global::<crate::desktop::Shown>().hidden = true);
    w.cx.update(|_, cx| workspace::quit(cx));
    w.cx.run_until_parked();
    assert_eq!(w.saves().last().unwrap().layout(), 4, "what waited for the gap sent first");
    w.cx.update(|_, cx| workspace::quit(cx));
    w.cx.run_until_parked();
    assert_eq!(w.host.calls_of(cmd::FLUSH_WINDOW_STATE).len(), 1, "one quit under way");
    assert!(w.host.resolve(cmd::FLUSH_WINDOW_STATE, Err("cannot keep the chat list: disk full".into())));
    w.cx.run_until_parked();
    let notice = w.notices().into_iter().find(|n| n.key == "quit").unwrap();
    assert!(notice.text.contains("disk full") && notice.retry && notice.quit_anyway && !notice.ok, "{notice:?}");
    // The host is told, to let go of the way out it claimed for the quit.
    let refused = w.host.sends_of(crate::desktop::cmd::QUIT_REFUSED);
    assert_eq!(refused.len(), 1);
    assert!(refused[0]["why"].as_str().unwrap().contains("disk full"));
    w.cx.update(|_, cx| assert!(!cx.global::<crate::desktop::Shown>().hidden, "the window came up"));
    // Retry asks again; a failure again keeps the notice.
    w.ws(|w, cx| w.retry("quit", cx));
    assert_eq!(w.host.calls_of(cmd::FLUSH_WINDOW_STATE).len(), 2);
    assert!(w.host.resolve(cmd::FLUSH_WINDOW_STATE, Err("cannot keep the chat list: disk full".into())));
    w.cx.run_until_parked();
    assert!(w.notice_of("quit").is_some());
    // A change the host would not take, as it came nor as the quit sent
    // it: said at once, nothing asked.
    w.host.refuse(cmd::SAVE_WINDOW_STATE, 2);
    w.cx.executor().advance_clock(workspace::GAP);
    w.ws(|w, cx| w.set_layout(1, cx));
    w.ws(|w, cx| w.retry("quit", cx));
    assert_eq!(w.host.calls_of(cmd::FLUSH_WINDOW_STATE).len(), 2);
    assert!(w.notice_of("quit").unwrap().contains("did not take"));
}

/// A change that lands after the host finished its flush, before the window
/// handles the answer, is not covered by it: the app does not quit on that
/// answer, it flushes again, and quits on the one that names the newest state.
#[gpui::test]
fn a_change_made_during_the_flush_is_flushed_again_before_the_app_quits(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.cx.executor().advance_clock(workspace::GAP);
    w.ws(|w, cx| w.set_layout(3, cx));
    w.host.defer(cmd::FLUSH_WINDOW_STATE);
    w.cx.update(|_, cx| workspace::quit(cx));
    w.cx.run_until_parked();
    let sent = |w: &W| w.host.sends_of(cmd::SAVE_WINDOW_STATE).last().unwrap()["seq"].as_u64().unwrap();
    let first = sent(&w);
    // The host's flush wrote `first`; the person changes the layout (it
    // waits for the gap) before the answer is handled.
    w.ws(|w, cx| w.set_layout(4, cx));
    assert_eq!(sent(&w), first, "waiting for the gap");
    assert!(w.host.resolve(cmd::FLUSH_WINDOW_STATE, Ok(json!({ "seq": first }))));
    w.cx.run_until_parked();
    let second = sent(&w);
    assert!(second > first, "the change was sent when the answer came");
    assert_eq!(w.host.calls_of(cmd::FLUSH_WINDOW_STATE).len(), 2, "asked again");
    assert!(w.notice_of("quit").is_none());
    // Answered for the newest: the quit goes through.
    assert!(w.host.resolve(cmd::FLUSH_WINDOW_STATE, Ok(json!({ "seq": second }))));
    w.cx.run_until_parked();
    assert_eq!(w.host.calls_of(cmd::FLUSH_WINDOW_STATE).len(), 2);
    assert!(w.models.workspace.read_with(w.cx, |w, _| w.quitting()), "quitting, not stopped by a notice");
    assert!(w.notice_of("quit").is_none());
}

/// An answer that says nothing of what it wrote is no acknowledgment, and
/// changes that never stop are not flushed for ever: the window stays and says so.
#[gpui::test]
fn a_flush_that_does_not_cover_the_latest_state_never_quits(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.cx.executor().advance_clock(workspace::GAP);
    w.host.answer(cmd::FLUSH_WINDOW_STATE, json!(null));
    w.host.defer(cmd::FLUSH_WINDOW_STATE);
    w.ws(|w, cx| w.set_layout(3, cx));
    w.cx.update(|_, cx| workspace::quit(cx));
    w.cx.run_until_parked();
    assert!(w.host.resolve(cmd::FLUSH_WINDOW_STATE, Ok(json!(null))));
    w.cx.run_until_parked();
    assert!(w.notice_of("quit").unwrap().contains("names no state"));
    // The host keeps answering for an old state while the list changes.
    w.ws(|w, cx| w.retry("quit", cx));
    for round in 0..10 {
        let layout = if round % 2 == 0 { 4 } else { 1 };
        w.cx.executor().advance_clock(workspace::GAP);
        w.ws(|w, cx| w.set_layout(layout, cx));
        if !w.host.resolve(cmd::FLUSH_WINDOW_STATE, Ok(json!({ "seq": 0 }))) {
            break;
        }
        w.cx.run_until_parked();
    }
    assert!(w.notice_of("quit").unwrap().contains("kept changing"));
    assert!(!w.models.workspace.read_with(w.cx, |w, _| w.quitting()));
}

/// The core is told every chat's name and board (`chat_names`, the page's
/// bridge) once the list has come, when one changes and for a new core;
/// a look that changes no name tells it nothing.
#[gpui::test]
fn the_core_is_told_the_chats_names_and_boards(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    let told = |w: &W| w.host.calls_of(cmd::CHAT_NAMES);
    let last = told(&w).last().cloned().expect("told once the list came");
    let state = w.state();
    assert_eq!(last["names"].as_object().unwrap().len(), state.chats().count());
    for c in state.chats() {
        assert_eq!(last["names"][&c.id], json!(c.name), "{}", c.id);
        assert_eq!(last["groups"][&c.id], json!(c.board), "{}", c.id);
    }
    let n = told(&w).len();
    w.tick();
    assert_eq!(told(&w).len(), n, "nothing new, nothing told");
    w.ws(|w, cx| w.rename("c-parser", "Parser, renamed", cx));
    assert_eq!(told(&w).len(), n + 1);
    assert_eq!(told(&w).last().unwrap()["names"]["c-parser"], json!("Parser, renamed"));
    // Whose name the person gave, for the log: the CLIs' titles are not.
    assert_eq!(last["given"], json!(["c-old"]));
    assert_eq!(told(&w).last().unwrap()["given"], json!(["c-old", "c-parser"]));
    // A new core knows nothing the old one was told.
    w.core(replaced(5));
    assert_eq!(told(&w).len(), n + 2);
    // One the core did not take is told again at the next change.
    w.host.fail(cmd::CHAT_NAMES, Some("the core went away"));
    w.ws(|w, cx| w.rename("c-parser", "Parser again", cx));
    w.host.fail(cmd::CHAT_NAMES, None);
    w.ws(|w, cx| w.rename("c-notes", "Notes, renamed", cx));
    assert_eq!(told(&w).len(), n + 4);
}

/// With no chat to look at, no timer runs at all; a chat added is looked at
/// from then on.
#[gpui::test]
fn no_timer_runs_while_there_is_no_chat_to_look_at(cx: &mut TestAppContext) {
    let mut w = open(cx, demo::kept(&WindowState::default()));
    let armed = |w: &mut W| w.models.workspace.read_with(w.cx, |w, _| w.look_armed());
    let rounds = |w: &mut W| w.models.workspace.read_with(w.cx, |w, _| w.rounds);
    assert!(!armed(&mut w));
    w.cx.executor().advance_clock(Duration::from_secs(60));
    w.cx.run_until_parked();
    assert_eq!(rounds(&mut w), 0);
    let mut chat = demo::chats_state(2, true).find("c-parser").unwrap().clone();
    chat.id = "c-new".into();
    w.ws(|w, cx| w.add_chat("C:\\work\\parser", chat, true, cx)).unwrap();
    assert!(armed(&mut w), "the chat is looked at from now on");
    w.tick();
    assert_eq!(rounds(&mut w), 1);
    w.ws(|w, cx| w.remove_chat("c-new", cx));
    assert!(!armed(&mut w), "none left to look at: the timer armed for it goes with it");
    w.tick();
    assert_eq!(rounds(&mut w), 1);
}

/// Hidden to the tray, the sessions are looked at as before for five
/// minutes, then once a minute, as the page's throttled timers did; shown
/// again, at once.
#[gpui::test]
fn hidden_to_the_tray_the_looks_slow_down_and_come_at_once_when_shown(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    let rounds = |w: &mut W| w.models.workspace.read_with(w.cx, |w, _| w.rounds);
    assert!(w.mailbox.request(crate::desktop::Request::Hide));
    w.cx.run_until_parked();
    let r = rounds(&mut w);
    w.tick();
    assert_eq!(rounds(&mut w), r + 1, "as before at first");
    w.cx.executor().advance_clock(workspace::HIDDEN_AFTER);
    w.cx.run_until_parked();
    let r = rounds(&mut w);
    w.cx.executor().advance_clock(workspace::HIDDEN_EVERY / 2);
    w.cx.run_until_parked();
    assert_eq!(rounds(&mut w), r, "once a minute after five");
    w.cx.executor().advance_clock(workspace::HIDDEN_EVERY / 2);
    w.cx.run_until_parked();
    assert_eq!(rounds(&mut w), r + 1);
    assert!(w.mailbox.request(crate::desktop::Request::Show));
    w.cx.run_until_parked();
    assert_eq!(rounds(&mut w), r + 2, "shown, looked at at once");
    w.tick();
    assert_eq!(rounds(&mut w), r + 3, "and every four seconds again");
}

/// The models ask the host nothing until the window has opened (`begin`):
/// a window that cannot open leaves nothing begun, no import, no update
/// checked.
#[gpui::test]
fn nothing_is_asked_of_the_host_before_the_window_opens(cx: &mut TestAppContext) {
    let host = FakeHost::new();
    let (_mailbox, inbox) = mailbox();
    let models = cx.update(|cx| crate::prepare(host.clone(), inbox, ThemePref::Light, cx));
    cx.run_until_parked();
    assert!(host.calls().is_empty(), "{:?}", host.calls());
    assert!(host.sends().is_empty(), "{:?}", host.sends());
    cx.update(|cx| crate::begin(&models, cx));
    cx.run_until_parked();
    assert_eq!(host.calls_of(cmd::WINDOW_STATE).len(), 1);
    assert_eq!(host.calls_of(crate::desktop::cmd::UPDATE_CHECK).len(), 1);
}

/// The accounts are asked for again after a failure, ever later, until a
/// list comes: the sessions are looked at again once it does.
#[gpui::test]
fn accounts_that_failed_to_load_are_asked_for_again(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.host.defer(cmd::LIST_ACCOUNTS);
    let asked = |w: &W| w.host.calls_of(cmd::LIST_ACCOUNTS).len();
    let before = asked(&w);
    w.ws(|w, cx| w.reload_accounts(cx));
    w.ws(|w, cx| w.reload_accounts(cx));
    assert_eq!(asked(&w), before + 1, "one ask at a time");
    assert!(w.host.resolve(cmd::LIST_ACCOUNTS, Err("the accounts' folder is not reachable".into())));
    w.cx.run_until_parked();
    w.cx.executor().advance_clock(workspace::ACCOUNTS_RETRY_FIRST);
    w.cx.run_until_parked();
    assert_eq!(asked(&w), before + 2, "asked again");
    assert!(w.host.resolve(cmd::LIST_ACCOUNTS, Err("still not".into())));
    w.cx.run_until_parked();
    w.cx.executor().advance_clock(workspace::ACCOUNTS_RETRY_FIRST);
    w.cx.run_until_parked();
    assert_eq!(asked(&w), before + 2, "the wait doubled");
    w.cx.executor().advance_clock(workspace::ACCOUNTS_RETRY_FIRST);
    w.cx.run_until_parked();
    assert_eq!(asked(&w), before + 3);
    let rounds = w.models.workspace.read_with(w.cx, |w, _| w.rounds);
    assert!(w.host.resolve(cmd::LIST_ACCOUNTS, Ok(demo::accounts())));
    w.cx.run_until_parked();
    assert!(w.models.workspace.read_with(w.cx, |w, _| w.rounds) > rounds, "the sessions looked at once it came");
    w.cx.executor().advance_clock(workspace::ACCOUNTS_RETRY_MAX);
    w.cx.run_until_parked();
    assert_eq!(asked(&w), before + 3, "nothing more asked once it came");
}

/// A file that is there and could not be read is no list: nothing is
/// imported, nothing written over it, whatever is done meanwhile; Retry
/// reads it.
#[gpui::test]
fn a_list_that_could_not_be_read_is_never_written_over(cx: &mut TestAppContext) {
    let mut w = open(cx, json!({ "readError": "chats.json: sharing violation (os error 32)" }));
    assert!(w.notice_of("read").unwrap().contains("sharing violation"));
    assert!(!w.models.workspace.read_with(w.cx, |w, _| w.loaded_yet()));
    w.ws(|w, cx| w.toggle_sidebar(cx));
    w.cx.executor().advance_clock(workspace::GAP * 4);
    w.cx.run_until_parked();
    assert!(w.saves().is_empty(), "nothing written over the list");
    w.host.answer(cmd::WINDOW_STATE, demo::kept(&demo::chats_state(2, true)));
    w.ws(|w, cx| w.retry("read", cx));
    assert_eq!(w.state().chats().count(), 7);
    assert_eq!(w.notice_of("read"), None);
}

/// A list that did not all read says what was left out and where the file
/// is kept; one put aside says where.
#[gpui::test]
fn a_list_read_in_part_or_put_aside_says_so(cx: &mut TestAppContext) {
    let mut v: Value = serde_json::from_str(&demo::chats_state(2, true).to_text()).unwrap();
    v["version"] = 2.into();
    v["folders"][0]["chats"][0]["provider"] = "gemini".into();
    let mut w = open(cx, json!({ "saved": v, "kept": "C:\\data\\window\\chats.kept-1-ab.json" }));
    assert_eq!(w.state().chats().count(), 6);
    let kept = w.notice_of("kept").unwrap();
    assert!(kept.contains("version 2") && kept.contains("1 chat ") && kept.contains("chats.kept-1-ab.json"), "{kept}");
    w.ws(|w, cx| w.dismiss("kept", cx));
    assert!(w.notices().is_empty());
}

#[gpui::test]
fn a_list_put_aside_starts_empty_and_says_where(cx: &mut TestAppContext) {
    let mut w = open(cx, json!({ "saved": null, "aside": "C:\\data\\window\\chats.unreadable-1-ab.json" }));
    assert!(w.notice_of("aside").unwrap().contains("chats.unreadable-1-ab.json"));
    assert_eq!(w.saves().len(), 1, "the empty list written in its place");
    assert!(w.host.calls_of(cmd::WINDOW_STATE).len() == 1);
}

/// A save the host failed is said until one as new is written; one it
/// could not take is sent again.
#[gpui::test]
fn a_failed_save_is_said_and_a_refused_one_sent_again(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.cx.executor().advance_clock(workspace::GAP);
    w.ws(|w, cx| w.set_layout(3, cx));
    w.cx.executor().advance_clock(workspace::GAP);
    w.cx.run_until_parked();
    let seq = w.host.sends_of(cmd::SAVE_WINDOW_STATE).last().unwrap()["seq"].as_u64().unwrap();
    w.event(event::STATE_SAVED, json!({ "seq": seq, "error": "disk full" }));
    assert!(w.notice_of("save").unwrap().contains("disk full"));
    assert!(!w.models.workspace.read_with(w.cx, |w, _| w.saved_all()));
    w.event(event::STATE_SAVED, json!({ "seq": seq, "error": null }));
    assert_eq!(w.notice_of("save"), None);
    assert!(w.models.workspace.read_with(w.cx, |w, _| w.saved_all()));
    // The host would not take it: sent again shortly, unasked.
    w.host.refuse(cmd::SAVE_WINDOW_STATE, 1);
    let before = w.saves().len();
    w.cx.executor().advance_clock(workspace::GAP);
    w.ws(|w, cx| w.set_layout(4, cx));
    assert_eq!(w.saves().len(), before);
    w.cx.executor().advance_clock(workspace::SEND_RETRY);
    w.cx.run_until_parked();
    assert_eq!(w.saves().len(), before + 1);
    assert_eq!(w.saves().last().unwrap().layout(), 4);
}

#[gpui::test]
fn a_machine_0_19_never_ran_on_starts_empty_and_quiet(cx: &mut TestAppContext) {
    let mut w = open(cx, json!({ "saved": null }));
    assert_eq!(w.state().chats().count(), 0);
    assert_eq!(w.models.workspace.read_with(w.cx, |w, _| w.notice()), None);
}

#[gpui::test]
fn a_kept_state_is_read_and_nothing_is_imported_or_written(cx: &mut TestAppContext) {
    // No core: no session's news changes anything either.
    let starting = serde_json::to_value(CoreState::default()).unwrap();
    let mut w = open_with(cx, demo::kept(&demo::chats_state(3, true)), starting, json!([]));
    assert_eq!(w.state().layout(), 3);
    assert_eq!(w.seats(), [s("c-parser"), s("c-codex"), s("c-notes")]);
    assert!(w.saves().is_empty(), "nothing changed");
    assert_eq!(w.host.calls_of(cmd::WINDOW_STATE).len(), 1);
}

#[gpui::test]
fn writes_come_at_once_after_a_quiet_spell_then_one_per_gap(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.ws(|w, cx| w.set_layout(3, cx));
    assert_eq!(w.saves().len(), 1, "after a quiet spell, at once");
    w.ws(|w, cx| w.set_auto_tile(false, cx));
    w.ws(|w, cx| w.set_auto_tile(true, cx));
    w.ws(|w, cx| w.toggle_sidebar(cx));
    assert_eq!(w.saves().len(), 1, "within the gap they wait");
    w.cx.executor().advance_clock(workspace::GAP);
    w.cx.run_until_parked();
    assert_eq!(w.saves().len(), 2, "and go as one");
    assert!(!w.saves()[1].sidebar.pinned);
    // A chat deleted is written at once, gap or not.
    w.ws(|w, cx| w.set_layout(2, cx));
    let before = w.saves().len();
    w.ws(|w, cx| w.remove_chat("c-old", cx));
    assert_eq!(w.saves().len(), before + 1);
    assert!(w.saves().last().unwrap().find("c-old").is_none());
    // What waits is written as the app quits.
    w.ws(|w, cx| w.set_layout(4, cx));
    let before = w.saves().len();
    w.cx.update(|_, cx| workspace::flush(cx));
    w.cx.run_until_parked();
    assert_eq!(w.saves().len(), before + 1);
    assert_eq!(w.saves().last().unwrap().layout(), 4);
}

#[gpui::test]
fn the_sessions_meta_every_four_seconds_keeps_rows_and_notifies_once(cx: &mut TestAppContext) {
    let looks = json!([
        { "id": "c-parser", "meta": { "status": "waiting", "context": 0.5, "draft": true, "held": 0, "title": "Parser fix" } },
        { "id": "c-notes", "meta": { "status": "busy", "context": 0.2, "firstPrompt": "write the notes", "sessionId": "sess-notes" } },
    ]);
    // The first round as the accounts come, then one every four seconds.
    let mut w = open_with(cx, demo::kept(&demo::chats_state(2, true)), up(), looks);
    assert_eq!(w.models.workspace.read_with(w.cx, |w, _| w.rounds), 1);
    w.cx.executor().advance_clock(workspace::EVERY);
    w.cx.run_until_parked();
    assert_eq!(w.models.workspace.read_with(w.cx, |w, _| w.rounds), 2);
    let state = w.state();
    assert_eq!(state.find("c-parser").unwrap().status, Status::Waiting);
    assert_eq!(state.find("c-notes").unwrap().status, Status::Working);
    assert_eq!(state.find("c-notes").unwrap().session_id.as_deref(), Some("sess-notes"));
    assert_eq!(state.find("c-codex").unwrap().status, Status::Resting, "not running");
    // Not running, with a session and a name it may still lose: its saved
    // title, looked up once.
    assert_eq!(state.find("c-codex").unwrap().name, "Saved title");
    let live = w.models.workspace.read_with(w.cx, |w, _| w.live("c-parser"));
    assert_eq!((live.context, live.draft_tag().as_deref()), (Some(0.5), Some("draft")));
    let notices = w.host.desktop.notices.lock().unwrap().clone();
    // c-parser was imported waiting: it was announced already, no new one.
    assert!(notices.is_empty(), "{notices:?}");
    // It rests, then waits again: one notification, with its chat, and
    // Settings' sound off.
    w.ws(|w, cx| w.take_prefs(Prefs { sound: false, ..Prefs::default() }, cx));
    w.host.answer(cmd::SESSIONS_META, json!([]));
    w.cx.executor().advance_clock(workspace::EVERY);
    w.cx.run_until_parked();
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": { "status": "waiting_for_input" } }]));
    for _ in 0..2 {
        w.cx.executor().advance_clock(workspace::EVERY);
        w.cx.run_until_parked();
    }
    let notices = w.host.desktop.notices.lock().unwrap().clone();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].title, "Claude Code is waiting");
    assert_eq!(notices[0].chat_id.as_deref(), Some("c-parser"));
    assert!(!notices[0].sound, "Settings has the sound off");
    assert_eq!(w.host.calls_of(cmd::SAVED_TITLE).iter().filter(|a| a["sessionId"] == "0d6f1c2e-0000-4000-8000-000000000002").count(), 1);
    // Every chat with an account is asked about, by its account's path.
    let asked = w.host.calls_of(cmd::SESSIONS_META).last().cloned().unwrap();
    assert!(
        asked["chats"].as_array().unwrap().iter().any(|c| c["id"] == "c-codex" && c["accountPath"] == "C:\\accounts\\openai\\personal")
    );
}

/// A live session its CLI has left nothing on disk for answers its record's
/// status alone: the row says it, and its name is looked for in its saved
/// title once, as a resting chat's is.
#[gpui::test]
fn a_session_known_only_by_its_record_keeps_its_saved_title(cx: &mut TestAppContext) {
    let looks = json!([{ "id": "c-codex", "meta": { "status": "busy", "draft": false, "held": 0 } }]);
    let mut w = open_with(cx, demo::kept(&demo::chats_state(2, true)), up(), looks);
    w.tick();
    let chat = w.state().find("c-codex").unwrap().clone();
    assert_eq!((chat.status, chat.name.as_str()), (Status::Working, "Saved title"));
    let session = chat.session_id.clone().expect("the fixture's chat has a session");
    let host = w.host.clone();
    let asked = || host.calls_of(cmd::SAVED_TITLE).iter().filter(|a| a["sessionId"] == session.as_str()).count();
    assert_eq!(asked(), 1);
    w.tick();
    assert_eq!(asked(), 1, "once a chat");
}

/// A look asked before a session exited, or of a core since replaced, puts
/// nothing back; a look that fails says nothing; a wait is told once.
#[gpui::test]
fn stale_or_failed_looks_change_nothing(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": { "status": "busy", "sessionId": "s-1" } }]));
    w.tick();
    assert_eq!(w.state().find("c-parser").unwrap().status, Status::Working);
    // Asked; then the session exits; then the answer, from before it.
    w.host.defer(cmd::SESSIONS_META);
    w.tick();
    w.host.desktop.notices.lock().unwrap().clear();
    let before = w.state().find("c-parser").unwrap().clone();
    w.ws(|w, cx| w.on_exit("c-parser", cx));
    let late = json!([{ "id": "c-parser", "meta": { "status": "waiting", "draft": true, "sessionId": "s-old" } }]);
    assert!(w.host.resolve(cmd::SESSIONS_META, Ok(late.clone())));
    w.cx.run_until_parked();
    let after = w.state().find("c-parser").unwrap().clone();
    assert_eq!(after.status, Status::Resting);
    assert_eq!(after.session_id, before.session_id, "the old session is not put back");
    assert!(!w.models.workspace.read_with(w.cx, |w, _| w.live("c-parser").draft));
    assert!(w.host.desktop.notices.lock().unwrap().is_empty());
    // Asked; then the core is replaced; then the answer: dropped.
    w.tick();
    w.core(replaced(5));
    assert!(w.host.resolve(cmd::SESSIONS_META, Ok(late.clone())));
    w.cx.run_until_parked();
    assert_eq!(w.state().find("c-parser").unwrap().status, Status::Resting);
    // A look that fails is not "nothing runs".
    w.ws(|w, cx| {
        w.state.find_mut("c-parser").unwrap().status = Status::Working;
        cx.notify();
    });
    w.tick();
    assert!(w.host.resolve(cmd::SESSIONS_META, Err("the core went away".into())));
    w.cx.run_until_parked();
    assert_eq!(w.state().find("c-parser").unwrap().status, Status::Working);
    // One that never answers is given up, and the next tick asks again.
    w.tick();
    let rounds = w.models.workspace.read_with(w.cx, |w, _| w.rounds);
    w.cx.executor().advance_clock(workspace::POLL_TIMEOUT + workspace::EVERY);
    w.cx.run_until_parked();
    assert!(w.models.workspace.read_with(w.cx, |w, _| w.rounds) > rounds, "not stuck behind the hung one");
}

/// What is counted and told of a chat by its id goes at the look after the
/// chat leaves the list, not under a look on its way.
#[gpui::test]
fn a_chat_off_the_list_leaves_no_count_behind(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": { "status": "waiting" } }]));
    w.tick();
    w.ws(|w, cx| w.on_exit("c-parser", cx));
    w.tick();
    let kept = |w: &mut W| w.models.workspace.read_with(w.cx, |w, _| w.kept_of("c-parser"));
    assert_eq!(kept(&mut w), (true, true), "exited once, and told of its wait since");
    w.ws(|w, cx| w.unlist_promoted("c-parser", cx));
    w.tick();
    assert_eq!(kept(&mut w), (false, false));
}

#[gpui::test]
fn a_wait_is_told_once_and_rows_wait_for_the_core(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": { "status": "busy" } }]));
    w.tick();
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": { "status": "waiting" } }]));
    w.tick();
    assert_eq!(w.host.desktop.notices.lock().unwrap().len(), 1);
    // The core goes: every row says so, and Ctrl+Shift+W finds no wait.
    w.core(down(5));
    let shown = w.models.workspace.read_with(w.cx, |w, cx| w.shown_status(w.state.find("c-parser").unwrap(), cx));
    assert_eq!(shown, Status::NoCore);
    w.ws(|w, cx| w.set_board(1, cx));
    w.keys("ctrl-shift-w");
    assert_eq!(w.state().board, 1, "no wait known while the core is down");
    // Back, the same wait: not told again.
    w.core(replaced(6));
    w.tick();
    assert_eq!(w.host.desktop.notices.lock().unwrap().len(), 1);
    let shown = w.models.workspace.read_with(w.cx, |w, cx| w.shown_status(w.state.find("c-parser").unwrap(), cx));
    assert_eq!(shown, Status::Waiting);
}

/// A terminal made before the first look resumes the session the look
/// found when the core is replaced; the warm ones out of sight are let go,
/// not started again.
#[gpui::test]
fn a_restart_resumes_the_session_as_it_is_now_and_lets_hidden_ones_go(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    w.ws(|w, cx| {
        w.state.find_mut("c-parser").unwrap().session_id = None;
        cx.notify();
    });
    w.ws(|w, cx| w.show_chat("c-codex", cx));
    w.ws(|w, cx| w.show_chat("c-parser", cx));
    assert!(w.terminal_of("c-codex").is_some(), "warm");
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": { "status": "busy", "sessionId": "s-now" } }]));
    w.tick();
    let codex_starts = w.host.calls_of(cmd::ENSURE_CODEX_SESSION).len();
    w.core(replaced(5));
    let last = w.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).into_iter().rfind(|a| a["id"] == "c-parser").unwrap();
    assert_eq!(last["resume"], "s-now");
    assert_eq!(w.host.calls_of(cmd::ENSURE_CODEX_SESSION).len(), codex_starts, "the hidden one is not started");
    assert!(w.terminal_of("c-codex").is_none(), "and let go");
}

/// Output of a chat kept warm off the board is parsed and draws no frame:
/// the board used to draw for it as for a pane of its own.
#[gpui::test]
fn output_of_a_chat_off_the_board_draws_nothing(cx: &mut TestAppContext) {
    let mut w = chats(cx, 4);
    // Each layout has seats of its own.
    w.ws(|w, cx| {
        w.set_layout(1, cx);
        w.put(0, "c-parser", cx);
    });
    let frames = |w: &mut W<'_>| w.view.read_with(w.cx, |v, cx| v.title_bar.read(cx).controls.painted.get());
    let before = frames(&mut w);
    let hidden = ["c-codex", "c-notes", "c-old"];
    for id in hidden.into_iter().cycle().take(30) {
        assert!(w.host.output(id, b"\r\nstill at work"), "{id} is warm");
        w.settle(id);
    }
    assert_eq!(frames(&mut w), before);
    // On the board again, it shows what it was sent meanwhile.
    w.ws(|w, cx| w.set_layout(4, cx));
    let shown = frames(&mut w);
    assert!(shown > before);
    assert!(w.host.output("c-codex", b"\r\nstill at work"));
    w.settle("c-codex");
    assert_eq!(frames(&mut w), shown + 1);
}

/// Output that leaves the screen as it was draws no frame either: a CLI at
/// work animates its window title, and hides and shows the cursor.
#[gpui::test]
fn output_that_changes_nothing_on_screen_draws_nothing(cx: &mut TestAppContext) {
    let mut w = chats(cx, 4);
    let frames = |w: &mut W<'_>| w.view.read_with(w.cx, |v, cx| v.title_bar.read(cx).controls.painted.get());
    assert!(w.host.output("c-codex", b"at work"));
    w.settle("c-codex");
    let before = frames(&mut w);
    for title in ["* At work", "+ At work"] {
        assert!(w.host.output("c-codex", format!("\x1b]0;{title}\x07\x1b[?25l\x1b[?25h\x1b[1;1Hat work").as_bytes()));
        w.settle("c-codex");
    }
    assert_eq!(frames(&mut w), before);
    // A move of the cursor alone shows.
    assert!(w.host.output("c-codex", b"\x1b[1;1H"));
    w.settle("c-codex");
    assert_eq!(frames(&mut w), before + 1);
}

/// The whole board draws for one pane's output, but only the rows that
/// changed are shaped anew: none in the other panes.
#[gpui::test]
fn one_panes_output_shapes_only_the_rows_it_changed(cx: &mut TestAppContext) {
    let mut w = chats(cx, 4);
    let all = ["c-parser", "c-codex", "c-notes", "c-old"];
    for id in all {
        assert!(w.host.output(id, b"\x1b[2J\x1b[Hone\r\ntwo\r\nthree"));
        w.settle(id);
    }
    let shaped = |w: &mut W<'_>| {
        w.view.read_with(w.cx, |v, cx| {
            let board = v.board.read(cx);
            all.map(|id| board.terminal_of(id).unwrap().read(cx).drawn.borrow().shaped)
        })
    };
    let before = shaped(&mut w);
    for glyph in ["*", "+", "."] {
        assert!(w.host.output("c-codex", format!("\x1b7\x1b[2;1H{glyph}\x1b8").as_bytes()));
        w.settle("c-codex");
    }
    let after = shaped(&mut w);
    assert_eq!(std::array::from_fn::<_, 4, _>(|i| after[i] - before[i]), [0, 3, 0, 0]);
}

/// An exit of a spawn before the one the pane runs rests nothing.
#[gpui::test]
fn an_exit_of_an_older_spawn_rests_nothing(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": { "status": "busy" } }]));
    w.tick();
    w.event(event::PTY_EXIT, json!({ "id": "c-parser", "code": 0, "generation": 0 }));
    assert_eq!(w.state().find("c-parser").unwrap().status, Status::Working);
    w.event(event::PTY_EXIT, json!({ "id": "c-parser", "code": 0, "generation": 1 }));
    assert_eq!(w.state().find("c-parser").unwrap().status, Status::Resting);
}

/// A chat whose session ended, shown again, gets a new terminal, and the
/// keyboard goes there, not to the one let go of.
#[gpui::test]
fn a_chat_reopened_after_its_exit_has_the_keyboard(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    w.event(event::PTY_EXIT, json!({ "id": "c-parser", "code": 0, "generation": 1 }));
    w.ws(|w, cx| w.show_chat("c-codex", cx));
    let old = w.terminal_of("c-parser");
    w.ws(|w, cx| w.show_chat("c-parser", cx));
    assert_eq!(w.seats(), [s("c-parser")]);
    assert_ne!(w.terminal_of("c-parser"), old);
    assert_eq!(w.focused_terminal().as_deref(), Some("c-parser"));
}

/// Ctrl+Shift+W goes by the status each chat shows, the core's lifecycle
/// record where it has one, not the chat's own a round behind it: a chat
/// the record has back at work is passed over, one it has waiting gone to.
#[gpui::test]
fn the_next_waiting_chat_is_the_one_shown_waiting(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    w.ws(|w, _| {
        let ids: Vec<String> = w.state.chats().map(|c| c.id.clone()).collect();
        for id in ids {
            w.state.find_mut(&id).unwrap().status = Status::Resting;
        }
        w.state.find_mut("c-parser").unwrap().status = Status::Waiting;
    });
    let lives = std::collections::HashMap::from([("c-parser".to_owned(), Status::Working), ("c-notes".to_owned(), Status::Waiting)]);
    // In one go: the status bar hands the workspace the records again as it
    // changes, from a power state this window has not been told.
    w.ws(|w, cx| {
        w.set_lives(lives, cx);
        w.next_waiting(cx);
    });
    assert_eq!(w.state().active.as_deref(), Some("c-notes"));
}

fn asking(status: &str, count: u32, goes_on: bool, tell: &str) -> Value {
    json!([{ "id": "c-parser", "meta": {
        "status": status,
        "question": { "count": count, "waits": !goes_on, "goesOn": goes_on, "key": format!("k{tell}"), "tell": tell },
    } }])
}

/// The same chat with no session of its own running.
fn asking_at_rest(tell: &str) -> Value {
    let mut look = asking("idle", 1, false, tell);
    let question = look[0]["meta"]["question"].take();
    look[0]["meta"] = Value::Null;
    look[0]["question"] = question;
    look
}

/// Neither an exit nor a core started anew answers a question: a chat whose
/// session does not run shows it, is counted and gone to, and is told of once.
#[gpui::test]
fn a_question_stands_while_the_chats_session_does_not_run(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let shown = |w: &mut W<'_>| {
        w.models.workspace.read_with(w.cx, |ws, cx| (ws.shown_status(ws.state.find("c-parser").unwrap(), cx), ws.waiting_count(cx)))
    };
    w.host.answer(cmd::SESSIONS_META, asking("idle", 1, false, "1"));
    w.tick();
    w.ws(|w, cx| w.on_exit("c-parser", cx));
    assert_eq!(shown(&mut w), (Status::Waiting, 1), "at once, before the next look");
    w.host.desktop.notices.lock().unwrap().clear();
    w.host.answer(cmd::SESSIONS_META, asking_at_rest("1"));
    w.tick();
    w.tick();
    assert_eq!(shown(&mut w), (Status::Waiting, 1));
    assert_eq!(w.host.desktop.notices.lock().unwrap().len(), 0);
    w.ws(|w, cx| w.show_chat("c-codex", cx));
    w.ws(|w, cx| w.next_waiting(cx));
    assert_eq!(w.state().active.as_deref(), Some("c-parser"));
    // Its CLI ended before the report was looked at.
    w.host.answer(cmd::SESSIONS_META, asking_at_rest("2"));
    w.tick();
    w.tick();
    assert_eq!(w.host.desktop.notices.lock().unwrap().len(), 1);
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": null }]));
    w.tick();
    assert_eq!(shown(&mut w), (Status::Resting, 0));
}

/// An environment's chat asks as one of This PC's does. Its notifications share
/// a budget: one held back is told by a later look, not lost.
#[gpui::test]
fn an_environments_question_is_shown_and_told_within_its_budget(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let (guest, host) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
    // This PC's window shows them, its own chats having nothing to say.
    w.host.answer(cmd::SESSIONS_META, json!([]));
    w.tick();
    w.host.desktop.notices.lock().unwrap().clear();
    let bodies = |w: &W<'_>| w.host.desktop.notices.lock().unwrap().iter().map(|n| n.body.clone()).collect::<Vec<_>>();
    let told = |w: &W<'_>| guest.workspace.read_with(w.cx, |ws, _| ws.state.find("c-parser").unwrap().question_told.clone());
    host.answer(cmd::SESSIONS_META, asking("busy", 1, true, "1"));
    w.tick();
    assert_eq!(guest.workspace.read_with(w.cx, |ws, _| ws.live("c-parser").question_tag(false)).as_deref(), Some("1 question"));
    assert_eq!((bodies(&w).len(), told(&w).as_deref()), (1, Some("1")));
    host.answer(cmd::SESSIONS_META, asking("idle", 2, false, "2"));
    w.tick();
    assert_eq!((bodies(&w).len(), told(&w).as_deref()), (1, Some("1")), "within 30 s of the last");
    w.cx.executor().advance_clock(Duration::from_secs(31));
    w.cx.run_until_parked();
    w.tick();
    let shown = bodies(&w);
    assert!(shown.len() == 2 && shown[1].ends_with("waits for you, with 2 questions"), "{shown:?}");
    assert_eq!(told(&w).as_deref(), Some("2"));
}

/// A chat at rest whose report asks something waits; one at work stays at
/// work with the question a mark beside it. Ctrl+Shift+W goes to either.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_question_shows_beside_what_the_chat_does(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    let shown = |w: &mut W<'_>| {
        w.models.workspace.read_with(w.cx, |ws, cx| {
            let chat = ws.state.find("c-parser").unwrap();
            (ws.shown_status(chat, cx), ws.waiting_count(cx), ws.questions(cx))
        })
    };
    w.host.answer(cmd::SESSIONS_META, asking("idle", 0, false, "1"));
    w.tick();
    assert_eq!(shown(&mut w), (Status::Waiting, 1, 0));
    w.host.answer(cmd::SESSIONS_META, asking("idle", 3, false, "1b"));
    w.tick();
    assert_eq!(shown(&mut w), (Status::Waiting, 1, 3), "a chat that waits has its questions in the count too");
    w.host.answer(cmd::SESSIONS_META, asking("busy", 2, true, "2"));
    w.tick();
    assert_eq!(shown(&mut w), (Status::Working, 0, 2));
    assert!(w.cx.debug_bounds("sidebar-question-c-parser").is_some());
    assert!(w.cx.debug_bounds("pane-1-question").is_some());
    w.ws(|w, cx| w.show_chat("c-codex", cx));
    w.ws(|w, cx| w.next_waiting(cx));
    assert_eq!(w.state().active.as_deref(), Some("c-parser"));
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": { "status": "busy" } }]));
    w.tick();
    assert_eq!(shown(&mut w), (Status::Working, 0, 0));
    assert!(w.cx.debug_bounds("sidebar-question-c-parser").is_none());
}

/// The core says which report is news (`Question::tell`); each is told once,
/// by this window or one started after it.
#[gpui::test]
fn a_question_is_told_once_and_says_whether_the_chat_goes_on(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    w.host.desktop.notices.lock().unwrap().clear();
    let told = |w: &mut W<'_>, looks: Value| {
        w.host.answer(cmd::SESSIONS_META, looks);
        w.tick();
        w.tick();
        let notices = std::mem::take(&mut *w.host.desktop.notices.lock().unwrap());
        notices.into_iter().map(|n| (n.title, n.body)).collect::<Vec<_>>()
    };
    assert_eq!(told(&mut w, asking("idle", 1, false, "")), [], "asked before Luna looked");
    let name = w.state().find("c-parser").unwrap().name.clone();
    let says = |title: &str, body: &str| vec![(title.to_owned(), format!("\u{201c}{name}\u{201d} {body}"))];
    assert_eq!(told(&mut w, asking("busy", 1, true, "1")), says("Claude Code has 1 question", "goes on, with 1 question for you"));
    assert_eq!(told(&mut w, asking("idle", 1, true, "1")), [], "the same question in the next report");
    assert_eq!(told(&mut w, asking("idle", 0, false, "2")), says("Claude Code is waiting", "waits for you"));
    assert_eq!(told(&mut w, asking("idle", 2, false, "3")), says("Claude Code is waiting", "waits for you, with 2 questions"));
    let mut neither = asking("idle", 1, true, "4");
    neither[0]["meta"]["question"]["goesOn"] = false.into();
    assert_eq!(told(&mut w, neither), says("Claude Code has 1 question", "has 1 question for you"), "it said neither");
    assert_eq!(w.state().find("c-parser").unwrap().question_told.as_deref(), Some("4"), "kept for the next window");
}

/// Clear question, in the list's menu and the pane's: gone at once, and the
/// core told which report it was.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_question_is_cleared_from_the_menus(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    let menu = |w: &mut W<'_>| {
        let at = w.cx.debug_bounds("row-c-parser").unwrap().center();
        w.cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        w.cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        w.cx.run_until_parked();
    };
    menu(&mut w);
    assert!(w.cx.debug_bounds("sidebar-menu-clear-question").is_none(), "nothing to clear");
    w.keys("escape");
    w.host.answer(cmd::CLEAR_QUESTION, json!(null));
    w.host.answer(cmd::SESSIONS_META, asking("idle", 1, false, "1"));
    w.tick();
    menu(&mut w);
    let item = w.cx.debug_bounds("sidebar-menu-clear-question").expect("the item").center();
    w.cx.simulate_click(item, gpui::Modifiers::none());
    w.cx.run_until_parked();
    assert_eq!(w.host.calls_of(cmd::CLEAR_QUESTION), [json!({ "id": "c-parser", "key": "k1" })]);
    assert!(w.models.workspace.read_with(w.cx, |ws, _| ws.live("c-parser").question.is_none()));
}

/// Esc in a peek: the frame has the keyboard as it opens, and Esc closes
/// it at once, for a chat or a pane; once its terminal has the keyboard
/// (a key typed, a click), Esc is the CLI's and Shift+Esc closes.
#[gpui::test]
fn esc_closes_a_peek_until_its_terminal_has_the_keyboard(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.ws(|w, cx| w.show_chat("c-notes", cx));
    assert!(w.peek_frame_focused());
    w.keys("escape");
    assert_eq!(w.state().peek, None, "one press");
    // A pane held up: one press too.
    w.ws(|w, cx| w.show_chat("c-codex", cx));
    assert_eq!(w.state().peek, Some(Peek::Pane(1)));
    w.keys("escape");
    assert_eq!(w.state().peek, None);
    // A key typed in the frame goes to the terminal, which takes the keyboard.
    w.ws(|w, cx| w.show_chat("c-notes", cx));
    w.keys("x");
    assert_eq!(w.typed("c-notes"), ["x"]);
    assert_eq!(w.focused_terminal().as_deref(), Some("c-notes"));
    w.keys("escape");
    assert!(w.state().peek.is_some(), "Esc is the CLI's now");
    assert_eq!(w.typed("c-notes").last().map(String::as_str), Some("\u{1b}"));
    w.keys("shift-escape");
    assert_eq!(w.state().peek, None);
}

/// Ctrl+digit by the key pressed, whatever the layout names it: on French
/// AZERTY the digit row's first key is `&`, and `1` with Shift.
#[gpui::test]
fn ctrl_digits_go_by_the_key_pressed(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    // The virtual keys down as the keystroke comes.
    let down = std::rc::Rc::new(std::cell::RefCell::new(Vec::<u16>::new()));
    let reader = down.clone();
    let models = w.models.clone();
    // What French AZERTY calls the digit row's first key.
    let names = |vk: u16| {
        if vk == 0x31 {
            crate::keys::KeyNames { plain: vec!["&".to_owned(), "1".to_owned()], shifted: vec!["1".to_owned()] }
        } else {
            crate::keys::KeyNames::default()
        }
    };
    w.cx.update(|_, cx| crate::keys::watch_digit_row(models, move |vk| reader.borrow().contains(&vk), names, cx));
    // VK_1 down, named `&`: the keyboard into pane 1.
    w.ws(|w, cx| w.set_active_pane(1, cx));
    *down.borrow_mut() = vec![0x31];
    w.keys("ctrl-&");
    assert_eq!(w.state().active_pane, 0);
    // Shift and VK_1, named `1`: layout 1, not pane 1.
    *down.borrow_mut() = vec![0x10, 0x31];
    w.keys("ctrl-1");
    assert_eq!(w.state().layout(), 1);
    // 1 held, and Ctrl+/ typed: the terminal's, not pane 1's or layout 1's.
    w.ws(|w, cx| w.set_layout(2, cx));
    w.ws(|w, cx| w.set_active_pane(1, cx));
    *down.borrow_mut() = vec![0x31];
    w.keys("ctrl-/");
    assert_eq!((w.state().layout(), w.state().active_pane), (2, 1));
}

#[gpui::test]
fn the_cores_notices_and_a_sessions_exit_reach_the_window(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    w.host.answer(cmd::SESSIONS_META, json!([{ "id": "c-parser", "meta": { "status": "busy" } }]));
    w.cx.executor().advance_clock(workspace::EVERY);
    w.cx.run_until_parked();
    assert_eq!(w.state().find("c-parser").unwrap().status, Status::Working);
    assert!(w.mailbox.event(event::NOTIFY, json!({ "title": "Shutting down", "body": "in 60 s", "chatId": null })));
    assert!(w.mailbox.event(event::PTY_EXIT, json!({ "id": "c-parser", "code": 0, "generation": 1 })));
    w.cx.run_until_parked();
    assert_eq!(w.host.desktop.notices.lock().unwrap()[0].title, "Shutting down");
    assert_eq!(w.state().find("c-parser").unwrap().status, Status::Resting);
}

#[gpui::test]
fn a_notifications_click_opens_its_chat_over_the_board(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    assert!(w.mailbox.event(crate::desktop::event::OPEN_CHAT, json!({ "chatId": "c-site" })));
    w.cx.run_until_parked();
    let state = w.state();
    assert_eq!(state.board, 1, "its own board");
    assert_eq!(state.peek, Some(Peek::Chat("c-site".into())));
}

#[gpui::test]
fn panes_show_their_chats_terminals_and_a_peek_its_own(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    let parser = w.terminal_of("c-parser").expect("a terminal for a seated chat");
    assert!(w.terminal_of("c-codex").is_some());
    assert!(w.terminal_of("c-site").is_none());
    let started = w.host.calls_of(cmd::ENSURE_CLAUDE_SESSION);
    let args = started.iter().find(|a| a["id"] == "c-parser").unwrap();
    assert_eq!(args["accountPath"], "C:\\accounts\\anthropic\\work");
    assert_eq!(args["folder"], "C:\\work\\parser");
    assert_eq!(args["permissionMode"], "default");
    assert_eq!(args["model"], "opus");
    assert_eq!(args["resume"], "0d6f1c2e-0000-4000-8000-000000000001");
    w.ws(|w, cx| w.set_board(0, cx));
    // A row's click on a chat not on the board: up over it, its terminal
    // made; To board seats it, the board growing by one.
    w.ws(|w, cx| w.show_chat("c-notes", cx));
    assert_eq!(w.state().peek, Some(Peek::Chat("c-notes".into())));
    assert!(w.terminal_of("c-notes").is_some());
    w.ws(|w, cx| w.to_board("c-notes", cx));
    assert_eq!(w.state().peek, None);
    assert_eq!(w.seats(), [s("c-parser"), s("c-codex"), s("c-notes")]);
    // The same terminal all along.
    assert_eq!(w.terminal_of("c-parser"), Some(parser));
}

#[gpui::test]
fn put_swap_unseat_layouts_boards_and_clear(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.ws(|w, cx| w.swap(0, 1, cx));
    assert_eq!(w.seats(), [s("c-codex"), s("c-parser")]);
    w.ws(|w, cx| w.put(0, "c-notes", cx));
    assert_eq!(w.seats(), [s("c-notes"), s("c-parser")]);
    w.ws(|w, cx| w.unseat(1, cx));
    assert_eq!(w.seats(), [s("c-notes")], "auto-tile closed the gap");
    w.ws(|w, cx| w.set_layout(4, cx));
    assert_eq!(w.state().layout(), 4);
    w.ws(|w, cx| w.next_board(cx));
    assert_eq!(w.state().board, 1);
    w.ws(|w, cx| w.set_board(0, cx));
    w.ws(|w, cx| w.clear_board(cx));
    assert!(w.seats().iter().all(Option::is_none));
    assert_eq!(w.state().chats().count(), 7);
}

#[gpui::test]
fn a_chat_whose_session_ended_starts_anew_when_shown_again(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let first = w.terminal_of("c-parser").unwrap();
    assert!(w.mailbox.event(event::PTY_EXIT, json!({ "id": "c-parser", "code": 0, "generation": 1 })));
    w.cx.run_until_parked();
    assert_eq!(w.terminal_of("c-parser"), Some(first), "shown on: it says it exited");
    w.ws(|w, cx| w.show_chat("c-codex", cx));
    w.ws(|w, cx| w.show_chat("c-parser", cx));
    let again = w.terminal_of("c-parser").unwrap();
    assert_ne!(again, first);
    // A chat that did not end comes back to the terminal it had (warm).
    let codex = w.terminal_of("c-codex").unwrap();
    w.ws(|w, cx| w.show_chat("c-codex", cx));
    assert_eq!(w.terminal_of("c-codex"), Some(codex));
}

#[gpui::test]
fn a_pane_waits_for_the_core_and_for_an_account_it_knows(cx: &mut TestAppContext) {
    let starting = serde_json::to_value(CoreState::default()).unwrap();
    let mut w = open_with(cx, demo::kept(&demo::chats_state(1, true)), starting, json!([]));
    assert!(w.terminal_of("c-parser").is_some(), "a terminal waiting for the core");
    assert!(w.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).is_empty(), "nothing asked of no core");
    w.ws(|w, cx| {
        let c = w.state.find_mut("c-parser").unwrap();
        c.account = "nobody".into();
        cx.notify();
    });
    let why = w.models.workspace.read_with(w.cx, |w, cx| w.spec_of("c-parser", cx).unwrap_err());
    assert!(why.contains("not one Luna knows"), "{why}");
}

/// While Luna's settings do not read, no list of accounts comes: the pane
/// says that, not that it waits for the list.
#[gpui::test]
fn a_pane_whose_accounts_cannot_come_says_why(cx: &mut TestAppContext) {
    let w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
        host.answer(cmd::SETTINGS_UNREAD, demo::settings_unread());
        host.fail(cmd::LIST_ACCOUNTS, Some("Luna cannot read its settings."));
    });
    assert!(w.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).is_empty());
    let why = w.models.workspace.read_with(w.cx, |w, cx| w.spec_of("c-parser", cx).unwrap_err());
    let said = w.cx.update(|_, cx| crate::banner::settings_said(w.models.core.read(cx)));
    assert_eq!(Some(why), said);
}

#[gpui::test]
fn the_windows_keys_work_with_no_terminal_focused(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.keys(&crate::keys::layout_chord(1));
    assert_eq!(w.state().layout(), 1);
    w.keys(&crate::keys::layout_chord(4));
    assert_eq!(w.state().layout(), 4);
    // The keyboard's terminal taken off the board: the keys still work.
    w.focus("c-parser");
    w.ws(|w, cx| w.unseat(0, cx));
    w.keys(&crate::keys::layout_chord(2));
    assert_eq!(w.state().layout(), 2);
}

#[gpui::test]
fn the_windows_keys_do_what_the_pages_did(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.focus("c-parser");
    w.keys(&crate::keys::layout_chord(3));
    assert_eq!(w.state().layout(), 3);
    w.keys(&crate::keys::layout_chord(1));
    assert_eq!(w.state().layout(), 1);
    // One pane: the digits count through the list.
    w.keys("ctrl-2");
    assert_eq!(w.seats(), [s("c-codex")]);
    w.keys(&crate::keys::layout_chord(2));
    w.keys("ctrl-2");
    assert_eq!(w.state().active_pane, 1);
    w.keys("ctrl-tab");
    assert_eq!(w.state().board, 1);
    w.keys("ctrl-tab ctrl-tab ctrl-tab");
    assert_eq!(w.state().board, 0);
    // Ctrl+Shift+W: the next chat waiting, up over the board if it has no pane.
    w.ws(|w, cx| {
        w.state.find_mut("c-site").unwrap().status = Status::Waiting;
        w.state.find_mut("c-parser").unwrap().status = Status::Resting;
        cx.notify();
    });
    w.keys("ctrl-shift-w");
    assert_eq!(w.state().board, 1);
    assert_eq!(w.state().peek, Some(Peek::Chat("c-site".into())));
    // Esc puts it back.
    w.keys("escape");
    assert_eq!(w.state().peek, None);
}

/// Ctrl+Tab wraps from V back to I and skips IV, which has no chats. II,
/// III, and V have chats in a folded sidebar folder and no occupied panes.
#[gpui::test]
fn ctrl_tab_goes_round_boards_with_chats_from_any_pane(cx: &mut TestAppContext) {
    for pane in ["c-parser", "c-codex", "c-notes", "c-old"] {
        let mut w = chats(cx, 4);
        w.focus(pane);
        assert_eq!(w.focused_terminal().as_deref(), Some(pane));
        let mut seen = Vec::new();
        for _ in 0..4 {
            w.keys("ctrl-tab");
            seen.push(w.state().board + 1);
        }
        assert_eq!(seen, [2, 3, 5, 1], "from {pane}");
        assert!(w.focused_terminal().is_some(), "back on the first board, a terminal has the keyboard");
    }
}

#[gpui::test]
fn ctrl_tab_keeps_the_peek_and_active_pane_when_only_one_board_has_chats(cx: &mut TestAppContext) {
    let mut state = demo::chats_state(2, true);
    for chat in state.folders.iter_mut().flat_map(|folder| &mut folder.chats) {
        chat.board = 0;
    }
    let mut w = open(cx, demo::kept(&state));
    w.keys("alt-2");
    let before = w.state();
    let saves = w.saves().len();
    assert_eq!((before.peek.as_ref(), before.active_pane), (Some(&Peek::Pane(1)), 1));
    assert!(w.peek_frame_focused());
    w.keys("ctrl-tab");
    assert_eq!(w.state(), before);
    assert!(w.peek_frame_focused());
    assert_eq!(w.saves().len(), saves);
}

#[gpui::test]
fn ctrl_tab_stays_when_all_boards_are_empty(cx: &mut TestAppContext) {
    let mut w = open(cx, demo::kept(&WindowState::default()));
    w.ws(|w, cx| w.set_board(3, cx));
    let before = w.state();
    let saves = w.saves().len();
    w.keys("ctrl-tab");
    assert_eq!(w.state(), before);
    assert_eq!(w.saves().len(), saves);
}

/// Alt+digit holds the chat in that pane up over the board from wherever
/// the keyboard is, a terminal included, and the same key puts it back; Esc
/// closes it as it closes a peek opened by a click. One that means nothing
/// (a pane past the layout) goes on to the terminal.
#[gpui::test]
fn alt_digits_toggle_the_peek_of_a_pane(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.focus("c-parser");
    w.keys("alt-2");
    assert_eq!(w.state().peek, Some(Peek::Pane(1)));
    assert!(w.peek_frame_focused(), "the frame, not the terminal, has the keyboard");
    w.keys("alt-2");
    assert_eq!(w.state().peek, None, "the same key puts it back");
    w.keys("alt-1");
    assert_eq!(w.state().peek, Some(Peek::Pane(0)));
    w.keys("alt-2");
    assert_eq!(w.state().peek, Some(Peek::Pane(1)), "another pane's key moves the peek");
    w.keys("escape");
    assert_eq!(w.state().peek, None);
    w.focus("c-parser");
    let before = w.typed("c-parser").len();
    w.keys("alt-3");
    assert_eq!(w.state().peek, None);
    assert_eq!(w.typed("c-parser")[before..], ["\u{1b}3"], "past the layout: the terminal's");
}

/// A pane held up whose chat cannot have a terminal (its account is not
/// one Luna knows), moved to another pane from its menu: the peek closes,
/// and the keyboard, on the peek's frame and with no terminal to go to,
/// goes back to the window, where its keys still work.
#[gpui::test]
fn moving_a_held_up_chat_with_no_terminal_leaves_the_windows_keys_working(cx: &mut TestAppContext) {
    let mut state = demo::chats_state(2, true);
    state.find_mut("c-parser").unwrap().account = "nobody".into();
    let mut w = open(cx, demo::kept(&state));
    assert!(w.terminal_of("c-parser").is_none());
    w.keys("alt-1");
    assert_eq!(w.state().peek, Some(Peek::Pane(0)));
    assert!(w.peek_frame_focused());
    w.ws(|w, cx| w.put(1, "c-parser", cx));
    assert_eq!((w.state().peek, w.seats()), (None, vec![None, s("c-parser")]));
    assert!(!w.peek_frame_focused());
    w.keys("ctrl-tab");
    assert_eq!(w.state().board, 1);
}

/// Ctrl+= and Ctrl+- step the window's scale, Ctrl+0 puts it back; they
/// work with a terminal focused and type nothing into it; the scale is
/// kept and applied at once: the chrome, GPUI's rem and the terminal's
/// cells, whose PTY is told its new size.
#[gpui::test]
fn the_scale_keys_step_the_window_scale_and_the_terminal_follows(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.focus("c-parser");
    let resized = |w: &W| w.host.sends_of(cmd::RESIZE_SESSION).iter().filter(|a| a["id"] == "c-parser").count();
    let cols = |w: &mut W| {
        let board = w.view.read_with(w.cx, |v, _| v.board.clone());
        w.cx.update(|_, cx| board.read(cx).terminal_of("c-parser").map(|t| t.read(cx).geom().cols)).unwrap()
    };
    let (typed, sized, before) = (w.typed("c-parser").len(), resized(&w), cols(&mut w));
    w.keys(&crate::keys::primary_chord("="));
    assert_eq!(w.state().ui_scale, 110);
    assert!((crate::scale::current() - 1.1).abs() < 1e-6);
    for key in ["+", "=", "="] {
        w.keys(&crate::keys::primary_chord(key));
    }
    assert_eq!(w.state().ui_scale, 175);
    assert!((crate::scale::current() - 1.75).abs() < 1e-6);
    assert_eq!(w.cx.update(|window, _| window.rem_size()), gpui::px(28.));
    assert!(cols(&mut w) < before, "bigger cells, fewer of them");
    assert!(resized(&w) > sized, "the PTY is told");
    w.keys(&crate::keys::primary_chord("-"));
    assert_eq!(w.state().ui_scale, 150);
    w.keys(&crate::keys::primary_chord("0"));
    assert_eq!(w.state().ui_scale, 100);
    assert_eq!(crate::scale::current(), 1.);
    assert_eq!(cols(&mut w), before);
    assert_eq!(w.typed("c-parser").len(), typed, "nothing typed into the terminal");
    w.tick();
    assert_eq!(w.saves().last().map(|s| s.ui_scale), Some(100));
    w.ws(|w, cx| w.set_ui_scale(250, cx));
    w.keys(&crate::keys::primary_chord("="));
    assert_eq!(w.state().ui_scale, 250, "the top step stays");
    // The scale is the thread's: left as it was found.
    w.keys(&crate::keys::primary_chord("0"));
}

#[gpui::test]
fn esc_and_a_digit_that_mean_nothing_go_on_to_the_terminal(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    w.focus("c-parser");
    let before = w.host.sends_of(cmd::WRITE_SESSION).len();
    w.keys("escape");
    w.keys("ctrl-4");
    let typed: Vec<Value> = w.host.sends_of(cmd::WRITE_SESSION)[before..].to_vec();
    assert!(typed.iter().any(|a| a["id"] == "c-parser" && a["data"] == "\u{1b}"), "{typed:?}");
    assert_eq!(w.state().layout(), 2);
}

/// A pane that goes takes its output's route with it: a chat deleted has no
/// output to come that would end it.
#[gpui::test]
fn a_deleted_chats_pane_leaves_no_output_route(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    assert!(w.host.routed("c-parser") && w.host.routed("c-codex"));
    w.ws(|ws, cx| ws.remove_chat("c-codex", cx));
    w.cx.run_until_parked();
    assert!(!w.host.routed("c-codex"), "the closed pane's route is let go");
    assert!(w.host.routed("c-parser"), "and no other");
}

#[gpui::test]
fn new_chat_and_delete_go_to_their_seams(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (a, b, c) = (asked.clone(), asked.clone(), asked.clone());
    w.ws(move |w, _| {
        w.seams.new_chat = Some(std::rc::Rc::new(move |_, _| a.lock().unwrap().push("new".to_string())));
        w.seams.quick_chat = Some(std::rc::Rc::new(move |_, _| b.lock().unwrap().push("quick".to_string())));
        w.seams.delete_chat = Some(std::rc::Rc::new(move |id, _, _| c.lock().unwrap().push(format!("delete {id}"))));
    });
    w.focus("c-parser");
    w.keys("ctrl-n");
    w.keys("ctrl-shift-n");
    assert_eq!(*asked.lock().unwrap(), ["new", "quick"]);
    // What the new-chat dialog then does: the chat listed and seated.
    let mut chat = w.state().find("c-parser").unwrap().clone();
    chat.id = "c-new".into();
    let placed = w.ws(|w, cx| w.add_chat("C:\\work\\parser", chat, true, cx));
    assert_eq!(placed, Ok(crate::state::Placed::Pane(2)));
    assert_eq!(w.saves().last().unwrap().find("c-new").map(|c| c.id.as_str()), Some("c-new"));
}

/// Either way the keyboard goes back to the board's terminal, where the
/// window's keys reach it: Ctrl+Tab still goes to the next board.
#[gpui::test]
fn renaming_in_a_pane_keeps_the_name_on_enter_and_lets_it_go_on_esc(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    let board = w.view.read_with(w.cx, |v, _| v.board.clone());
    w.cx.update(|window, cx| board.update(cx, |b, cx| b.start_rename("c-parser", window, cx)));
    w.cx.run_until_parked();
    let input = board.read_with(w.cx, |b, _| b.renaming.as_ref().unwrap().input.clone());
    w.cx.update(|window, cx| input.update(cx, |i, cx| i.set_value("Parser, renamed", window, cx)));
    w.keys("enter");
    let c = w.state().find("c-parser").unwrap().clone();
    assert_eq!((c.name.as_str(), c.name_source), ("Parser, renamed", Some(crate::state::NameSource::User)));
    assert_eq!(w.focused_terminal().as_deref(), Some("c-parser"), "the keyboard back in the board's terminal");
    let before = w.state().find("c-codex").unwrap().name.clone();
    w.cx.update(|window, cx| board.update(cx, |b, cx| b.start_rename("c-codex", window, cx)));
    w.cx.run_until_parked();
    w.keys("escape");
    assert!(board.read_with(w.cx, |b, _| b.renaming.is_none()));
    assert_eq!(w.state().find("c-codex").unwrap().name, before);
    assert_eq!(w.focused_terminal().as_deref(), Some("c-parser"));
    w.keys("ctrl-tab");
    assert_eq!(w.state().board, 1);
    w.keys("ctrl-tab");
    assert_eq!(w.state().board, 2);
}

/// The sidebar's rename the same way: Esc lets it go, and the window's keys
/// still work.
#[gpui::test]
fn esc_on_a_sidebar_rename_leaves_the_windows_keys_working(cx: &mut TestAppContext) {
    let mut w = chats(cx, 2);
    let sidebar = w.view.read_with(w.cx, |v, _| v.sidebar.clone());
    w.cx.update(|window, cx| sidebar.update(cx, |s, cx| s.rename("c-notes", window, cx)));
    w.cx.run_until_parked();
    w.keys("escape");
    assert!(sidebar.read_with(w.cx, |s, _| s.renaming.is_none()));
    w.keys("ctrl-tab");
    assert_eq!(w.state().board, 1);
}

/// An idle window with chats on its board: the sessions are looked at every
/// four seconds, and with nothing new nothing redraws.
#[gpui::test]
fn nothing_redraws_while_the_sessions_say_nothing_new(cx: &mut TestAppContext) {
    let mut w = open_with(cx, demo::kept(&demo::chats_state(4, true)), up(), demo::looks());
    w.cx.executor().advance_clock(workspace::EVERY);
    w.cx.run_until_parked();
    let before = w.renders();
    let rounds = w.models.workspace.read_with(w.cx, |w, _| w.rounds);
    w.cx.executor().advance_clock(Duration::from_secs(60));
    w.cx.run_until_parked();
    assert!(w.models.workspace.read_with(w.cx, |w, _| w.rounds) >= rounds + 14);
    assert_eq!(w.renders(), before);
}

/// The controls themselves, clicked where they are drawn. Selectors are
/// recorded only in builds with debug assertions.
#[cfg(debug_assertions)]
mod clicks {
    use super::*;
    use gpui::Modifiers;

    #[gpui::test]
    fn a_codex_skills_overflow_notice_belongs_to_its_pane(cx: &mut TestAppContext) {
        let kept = demo::kept(&demo::chats_state(2, true));
        let w = open_as(cx, kept, up(), json!([]), |host| {
            host.answer(cmd::ENSURE_CODEX_SESSION, json!({ "generation": 1, "skillsUnhidden": 12 }));
        });
        let notice = w.cx.debug_bounds("skills-overflow-c-codex").expect("the Codex pane shows the notice");
        let pane = w.cx.debug_bounds("pane-2").expect("the Codex pane is drawn");
        assert!(pane.contains(&notice.center()));
        assert!(w.cx.debug_bounds("skills-overflow-c-parser").is_none(), "the Claude pane has no notice");
    }

    /// The layout chosen already, clicked again, puts the board back in
    /// view: the peek over it goes.
    #[gpui::test]
    fn the_chosen_layout_clicked_again_puts_the_peek_away(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        assert_eq!(w.state().layout(), 2);
        w.ws(|w, cx| w.show_chat("c-notes", cx));
        assert!(w.state().peek.is_some());
        click(&mut w, "layout-2");
        assert_eq!(w.state().peek, None);
        assert_eq!(w.state().layout(), 2);
    }

    fn click(w: &mut W<'_>, selector: &'static str) {
        let at = w.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).center();
        w.cx.simulate_click(at, Modifiers::none());
        w.cx.run_until_parked();
    }

    #[gpui::test]
    fn sidebar_lone_pc_cannot_be_folded_even_with_environment_support(cx: &mut TestAppContext) {
        let mut saved = demo::chats_state(1, true);
        saved.sidebar.folded = true;
        let mut w = open_as(cx, demo::kept(&saved), up(), json!([]), |host| host.answer(panels_cmd::ENVIRONMENT_LIST, json!({})));
        assert!(w.cx.debug_bounds("group-fold").is_none());
        assert!(w.cx.debug_bounds("row-c-parser").is_some());
        assert!(w.ws(|ws, cx| ws.digit(2, cx)));
    }

    #[gpui::test]
    fn sidebar_groups_follow_registration_and_keep_colliding_chats_across_disconnects(cx: &mut TestAppContext) {
        let mut w = chats(cx, 1);
        w.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(1000.)));
        let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
        let target = guest.host.binding().target;
        let other = FakeHost::new();
        other.session_paths_as(crate::SessionPaths::GuestLinux(1));
        *other.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("f".repeat(32)).unwrap());
        other.answer(cmd::WINDOW_STATE, demo::kept(&WindowState::default()));
        w.mailbox.attachment(1, "first".into(), other);
        w.cx.run_until_parked();
        let mut top = |id| w.cx.debug_bounds(id).unwrap().top();
        let first = top("env-ffffffffffffffffffffffffffffffff-group-title");
        assert!(top("group-title") < first && first < top("env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-group-title"));
        let row = "env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-row-c-parser";
        let fold = "env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-group-fold";
        click(&mut w, fold);
        assert!(w.cx.debug_bounds(row).is_none());
        assert!(w.cx.debug_bounds("row-c-parser").is_some());
        assert!(!w.state().sidebar.folded);
        let saved = guest.workspace.read_with(w.cx, |ws, _| serde_json::to_value(&ws.state).unwrap());
        assert!(WindowState::read(&saved).unwrap().0.sidebar.folded);
        click(&mut w, fold);
        for (link, expected) in [(down(2), "Unavailable"), (replaced(3), "Connected")] {
            w.mailbox.local(target.clone(), event::CORE_STATE, link);
            w.cx.run_until_parked();
            assert_eq!(w.cx.update(|_, cx| crate::link_label(&guest, cx)), expected);
            assert!(w.cx.debug_bounds(row).is_some());
            assert!(w.cx.debug_bounds("row-c-parser").is_some());
        }
        click(&mut w, row);
        assert_eq!(w.state().focus_target(), Some(target));
    }

    #[gpui::test]
    fn sidebar_start_is_explicit_and_uses_the_coordinator_and_fresh_receipt(cx: &mut TestAppContext) {
        let mut w = chats(cx, 1);
        w.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        let stopped =
            serde_json::to_value(CoreState { state: LinkState::Stopped, core: None, error: None, revision: 1, ..Default::default() })
                .unwrap();
        let (guest, host) = attach_catalog(&mut w, &demo::chats_state(1, true), stopped);
        let id = "b".repeat(32);
        let rows = json!({"revision":7,"available":true,"canCreate":true,"environments":[{"id":id,"name":"guest","fingerprint":"fp","status":"Stopped","containerId":"container"}]});
        w.host.answer(panels_cmd::ENVIRONMENT_LIST, rows.clone());
        w.host.defer(panels_cmd::ENVIRONMENT_START);
        click(&mut w, "env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-group-title");
        assert!(w.host.calls_of(panels_cmd::ENVIRONMENT_START).is_empty());
        let start = "env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-group-start";
        click(&mut w, start);
        assert!(host.calls_of(panels_cmd::ENVIRONMENT_START).is_empty());
        assert_eq!(host.calls_of(cmd::FLUSH_WINDOW_STATE).len(), 1);
        assert_eq!(w.host.calls_of(panels_cmd::ENVIRONMENT_START), [json!({"id":id,"expectedRevision":7,"fingerprint":"fp"})]);
        assert!(w.cx.debug_bounds(start).is_none());
        assert!(guest.workspace.read_with(w.cx, |ws, _| ws.frozen()));
        assert!(guest.workspace.read_with(w.cx, |ws, _| ws.notices().iter().all(|n| n.key != "frozen")));
        assert!(w.host.resolve(panels_cmd::ENVIRONMENT_START, Ok(rows)));
        w.mailbox.local(guest.host.binding().target, event::CORE_STATE, replaced(2));
        w.cx.run_until_parked();
        assert!(!guest.workspace.read_with(w.cx, |ws, _| ws.frozen()));
        assert!(w.cx.debug_bounds(start).is_none());
    }

    fn guest_rows(extra: Value) -> Value {
        let mut row =
            json!({"id":"b".repeat(32),"name":"guest","fingerprint":"fp","status":"Running","containerId":"container","digest":"old"});
        row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!({"revision":7,"available":true,"canCreate":true,"environments":[row]})
    }

    fn mismatch(revision: u64) -> Value {
        serde_json::to_value(CoreState {
            state: LinkState::Mismatch,
            core: None,
            error: Some("another core".into()),
            revision,
            ..Default::default()
        })
        .unwrap()
    }

    /// The core runs, so the start did its work: that the window cannot use it
    /// is said of the link, and a stop later is a stop.
    #[gpui::test]
    fn a_start_that_reached_a_core_of_another_version_did_not_fail(cx: &mut TestAppContext) {
        let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |_| {});
        let stopped = |revision| {
            serde_json::to_value(CoreState { state: LinkState::Stopped, core: None, error: None, revision, ..Default::default() }).unwrap()
        };
        let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), stopped(1));
        let target = guest.host.binding().target;
        let finish = |w: &mut W<'_>| {
            guest.workspace.update(w.cx, |ws, cx| ws.finish_start(Some("The guest core does not match.".into()), cx));
        };
        let failed =
            |w: &W<'_>| guest.workspace.read_with(w.cx, |ws, _| matches!(ws.environment_start, workspace::EnvironmentStart::Failed(_)));
        finish(&mut w);
        assert!(failed(&w));
        // The link's word comes after the start's, or before it.
        w.mailbox.local(target.clone(), event::CORE_STATE, mismatch(2));
        w.cx.run_until_parked();
        assert!(!failed(&w));
        finish(&mut w);
        assert!(!failed(&w));
        w.mailbox.local(target, event::CORE_STATE, stopped(3));
        w.cx.run_until_parked();
        assert!(!failed(&w), "a stop in Docker is no failed start");
    }

    /// A core of this build that cannot be used is no start that worked.
    #[gpui::test]
    fn a_start_whose_core_of_this_build_refused_keeps_its_error(cx: &mut TestAppContext) {
        let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |_| {});
        let refused = crate::dto::Core { refused: Some("elevated".into()), ..demo::core() };
        let link = CoreState { state: LinkState::Mismatch, core: Some(refused), error: None, revision: 1, ..Default::default() };
        let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), serde_json::to_value(link).unwrap());
        guest.workspace.update(w.cx, |ws, cx| ws.finish_start(Some("The guest core refused.".into()), cx));
        assert!(guest.workspace.read_with(w.cx, |ws, _| matches!(ws.environment_start, workspace::EnvironmentStart::Failed(_))));
    }

    /// The same for the panel's word of a failed Start, once the row runs.
    #[gpui::test]
    fn the_panel_drops_a_failed_start_that_reached_another_version(cx: &mut TestAppContext) {
        use crate::environments::EnvironmentWork;
        let older = crate::dto::Core { version: "0.0.1".into(), ..demo::core() };
        for (core, kept) in [(older, false), (demo::core(), true)] {
            let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
                host.answer(panels_cmd::ENVIRONMENT_LIST, guest_rows(json!({})));
            });
            let link = CoreState { state: LinkState::Mismatch, core: Some(core), error: None, revision: 1, ..Default::default() };
            attach_catalog(&mut w, &demo::chats_state(1, true), serde_json::to_value(link).unwrap());
            let id = "b".repeat(32);
            w.models.core.update(w.cx, |core, _| {
                let failed =
                    EnvironmentWork::Failed { name: "guest".into(), reason: "No match.".into(), command: panels_cmd::ENVIRONMENT_START };
                core.environment_work.insert(id.clone(), failed);
            });
            w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
            w.cx.run_until_parked();
            assert_eq!(w.models.core.read_with(w.cx, |core, _| core.environment_work.contains_key(&id)), kept);
        }
    }

    #[gpui::test]
    fn the_panel_says_that_the_list_waits_for_the_core_to_be_restarted(cx: &mut TestAppContext) {
        let w = open_as(cx, demo::kept(&demo::chats_state(1, true)), mismatch(1), json!([]), |host| {
            host.answer(panels_cmd::ENVIRONMENT_LIST, json!(null)); // it offers environments
            host.defer(panels_cmd::ENVIRONMENT_LIST);
        });
        w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("environments-need-core").is_some());
        w.mailbox.local(crate::identity::Target::ThisPc, event::CORE_STATE, replaced(2));
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("environments-need-core").is_none(), "now it is being read");
    }

    #[gpui::test]
    fn the_panel_asks_again_for_the_offer_when_a_guest_link_turns_into_a_mismatch(cx: &mut TestAppContext) {
        let rows = guest_rows(json!({}));
        let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
            host.answer(panels_cmd::ENVIRONMENT_LIST, rows.clone());
        });
        let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
        let target = guest.host.binding().target;
        w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
        w.cx.run_until_parked();
        let asked = |w: &W<'_>| w.host.calls_of(panels_cmd::ENVIRONMENT_LIST).iter().filter(|args| args["checkUpdates"] == true).count();
        assert_eq!(asked(&w), 1, "the offers are asked once, with the rows");
        // The link was connecting then: no offer came for the mismatch it turns into.
        w.mailbox.local(target.clone(), event::CORE_STATE, mismatch(2));
        w.cx.run_until_parked();
        assert_eq!(asked(&w), 2);
        w.mailbox.local(target.clone(), event::CORE_STATE, mismatch(3));
        w.cx.run_until_parked();
        assert_eq!(asked(&w), 2, "one question per link state, never a loop");
        // Another mismatch, after the link was up between, asks again.
        w.mailbox.local(target.clone(), event::CORE_STATE, replaced(4));
        w.mailbox.local(target, event::CORE_STATE, mismatch(5));
        w.cx.run_until_parked();
        assert_eq!(asked(&w), 3);
    }

    #[gpui::test]
    fn the_panel_asks_for_the_offer_of_a_mismatch_that_arrives_while_the_offers_are_still_out(cx: &mut TestAppContext) {
        let rows = guest_rows(json!({}));
        let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
            host.answer(panels_cmd::ENVIRONMENT_LIST, rows.clone());
        });
        let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
        w.host.defer(panels_cmd::ENVIRONMENT_LIST);
        w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
        w.cx.run_until_parked();
        let asked = |w: &W<'_>| w.host.calls_of(panels_cmd::ENVIRONMENT_LIST).iter().filter(|args| args["checkUpdates"] == true).count();
        while asked(&w) == 0 {
            assert!(w.host.resolve(panels_cmd::ENVIRONMENT_LIST, Ok(rows.clone())));
            w.cx.run_until_parked();
        }
        // The first offers were worked out before the core saw the mismatch.
        w.mailbox.local(guest.host.binding().target, event::CORE_STATE, mismatch(2));
        w.cx.run_until_parked();
        assert_eq!(asked(&w), 2);
        assert!(w.host.resolve(panels_cmd::ENVIRONMENT_LIST, Ok(rows.clone())));
        w.cx.run_until_parked();
        assert_eq!(asked(&w), 2, "the answer to the first question does not ask again");
        assert!(w.host.resolve(panels_cmd::ENVIRONMENT_LIST, Ok(guest_rows(json!({"offeredDigest":"new"})))));
        w.cx.run_until_parked();
        assert_eq!(asked(&w), 2, "an offer that arrived ends the asking");
    }

    /// The registry entry of an environment can change just after a rollback,
    /// with no event of its own: the offer made for the old one goes, and the
    /// person is not left without Update.
    #[gpui::test]
    fn the_panel_asks_again_for_an_offer_that_went_with_its_registry_entry(cx: &mut TestAppContext) {
        let offered = |fingerprint: &str| guest_rows(json!({"fingerprint":fingerprint,"offeredDigest":"new"}));
        let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
            host.answer(panels_cmd::ENVIRONMENT_LIST, offered("fp"));
        });
        let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
        let target = guest.host.binding().target;
        w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
        w.cx.run_until_parked();
        let asked = |w: &W<'_>| w.host.calls_of(panels_cmd::ENVIRONMENT_LIST).iter().filter(|args| args["checkUpdates"] == true).count();
        assert_eq!(asked(&w), 1);
        assert!(w.cx.debug_bounds("environment-update").is_some());
        w.host.answer(panels_cmd::ENVIRONMENT_LIST, offered("after"));
        w.mailbox.local(target.clone(), event::CORE_STATE, replaced(2));
        w.cx.run_until_parked();
        assert_eq!(asked(&w), 2, "the entry is another, so the offer is asked for again");
        assert!(w.cx.debug_bounds("environment-update").is_some());
        w.mailbox.local(target, event::CORE_STATE, replaced(3));
        w.cx.run_until_parked();
        assert_eq!(asked(&w), 2, "once per entry, never a loop");
    }

    #[gpui::test]
    fn an_offer_for_a_newer_registry_entry_has_the_row_read_again(cx: &mut TestAppContext) {
        let offered = |fingerprint: &str| guest_rows(json!({"fingerprint":fingerprint,"offeredDigest":"new"}));
        let w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
            host.answer(panels_cmd::ENVIRONMENT_LIST, offered("fp"));
            host.defer(panels_cmd::ENVIRONMENT_LIST);
        });
        w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
        w.cx.run_until_parked();
        let asked = |w: &W<'_>| w.host.calls_of(panels_cmd::ENVIRONMENT_LIST).iter().filter(|args| args["checkUpdates"] == true).count();
        while asked(&w) == 0 {
            assert!(w.host.resolve(panels_cmd::ENVIRONMENT_LIST, Ok(guest_rows(json!({})))));
            w.cx.run_until_parked();
        }
        // The entry changed between the row's status and the offer.
        while w.host.resolve(panels_cmd::ENVIRONMENT_LIST, Ok(offered("after"))) {
            w.cx.run_until_parked();
        }
        assert_eq!(asked(&w), 2);
        assert!(w.cx.debug_bounds("environment-update").is_some());
    }

    #[gpui::test]
    fn a_replacement_shows_a_calm_label_until_its_reply(cx: &mut TestAppContext) {
        let rows = guest_rows(json!({"recovery":{"nonce":"n","candidateDigest":"new"},"controlError":"Unable to verify guest control."}));
        let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), |host| {
            host.answer(panels_cmd::ENVIRONMENT_LIST, rows.clone());
            host.defer(panels_cmd::ENVIRONMENT_RECOVER);
        });
        let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
        let label = |w: &W<'_>| guest.core.read_with(w.cx, |core, _| core.expected_shutdown);
        w.cx.update(|window, cx| assert!(crate::panels::drive("panel", "environments", window, cx)));
        w.cx.run_until_parked();
        for reply in [Ok(rows.clone()), Err("Recovery failed.".to_owned())] {
            assert_eq!(label(&w), None);
            assert!(w.cx.debug_bounds("environment-why-0").is_some());
            w.cx.update(|window, cx| assert!(crate::panels::drive("environment", "recover guest", window, cx)));
            w.cx.run_until_parked();
            assert_eq!(label(&w), Some("Finishing the update…"));
            assert!(w.cx.debug_bounds("environment-why-0").is_none(), "no red beside the operation's label");
            assert_eq!(w.host.calls_of(panels_cmd::ENVIRONMENT_RECOVER).len(), 1 + usize::from(reply.is_err()));
            assert!(w.host.resolve(panels_cmd::ENVIRONMENT_RECOVER, reply.clone()));
            w.cx.run_until_parked();
            // A failure leaves nothing hidden: the link and the operation's error show.
            assert_eq!(label(&w), None);
            assert!(w.cx.debug_bounds("environment-why-0").is_some());
            w.host.defer(panels_cmd::ENVIRONMENT_RECOVER);
        }
    }

    #[gpui::test]
    fn the_pane_menu_requests_properties_of_the_picked_session(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let bare = "sk-fixture-bare-model-token";
        w.ws(|workspace, _| workspace.state.find_mut("c-parser").unwrap().model = Some(bare.into()));
        w.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        crate::panels::demo::answer_all(&w.host);
        click(&mut w, "pane-1-menu");
        let luna = w.cx.debug_bounds("menu-copy-luna-id").unwrap();
        let session = w.cx.debug_bounds("menu-copy-session-id").unwrap();
        let properties = w.cx.debug_bounds("menu-properties").unwrap();
        let rename = w.cx.debug_bounds("menu-rename").unwrap();
        assert!(luna.top() < session.top() && session.top() < properties.top() && properties.top() < rename.top());
        click(&mut w, "menu-properties");
        assert_eq!(w.host.calls_of(cmd::SESSION_PROPERTIES), [json!({"id": "c-parser"})]);
        click(&mut w, "props-copy-luna-id");
        assert_eq!(&*w.host.desktop.written.lock().unwrap(), &["c-parser"]);
        click(&mut w, "props-copy-conversation");
        assert_eq!(w.host.desktop.written.lock().unwrap().last().unwrap(), "b8d1f2e4-6a3c-47e9-9d05-2c7e1a9f3b60");
        click(&mut w, "props-nav-1");
        click(&mut w, "props-command");
        click(&mut w, "props-copy-command");
        assert_eq!(
            w.host.desktop.written.lock().unwrap().last().unwrap(),
            "claude --model [redacted] --permission-mode default --settings [redacted] --mcp-config [redacted]"
        );
        assert!(w.host.desktop.written.lock().unwrap().iter().all(|text| !text.contains(bare)));
        w.cx.simulate_keystrokes("escape");
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("session-properties").is_none());
    }

    #[gpui::test]
    fn properties_copies_the_visible_helper_command_with_provider_config_redacted(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        crate::panels::demo::answer_all(&w.host);
        w.cx.update(|window, cx| crate::panels::open_properties("props-helper", window, cx));
        w.cx.run_until_parked();
        click(&mut w, "props-nav-1");
        click(&mut w, "props-command");
        click(&mut w, "props-copy-command");
        assert_eq!(*w.host.desktop.written.lock().unwrap(), ["codex app-server -c [redacted]"]);
    }

    #[gpui::test]
    fn properties_opens_the_library_on_the_recorded_entry(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        crate::panels::demo::answer_all(&w.host);
        click(&mut w, "pane-1-menu");
        click(&mut w, "menu-properties");
        click(&mut w, "props-nav-4");
        click(&mut w, "props-library-entry-2");
        assert!(w.cx.debug_bounds("session-properties").is_none());
        assert!(w.cx.debug_bounds("library-close").is_some());
        assert_eq!(w.host.calls_of(panels_cmd::LIBRARY_READ), [json!({"entry": {"skill": "Code Review"}})]);
    }

    #[gpui::test]
    fn guest_properties_cannot_pick_an_entry_in_the_native_library(cx: &mut TestAppContext) {
        let mut w = open_as(cx, demo::kept(&demo::chats_state(2, true)), up(), json!([]), |host| {
            host.session_paths_as(crate::SessionPaths::GuestLinux(1));
            *host.target.lock().unwrap() =
                crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
        });
        w.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        crate::panels::demo::answer_all(&w.host);
        w.cx.update(|window, cx| crate::panels::open_properties("c-parser", window, cx));
        w.cx.run_until_parked();
        click(&mut w, "props-nav-4");
        assert!(w.cx.debug_bounds("props-open-library").is_some());
        assert!(w.cx.debug_bounds("props-library-entry-2").is_none());
        assert!(w.host.calls_of(panels_cmd::LIBRARY_READ).is_empty());
    }

    #[gpui::test]
    fn properties_opens_the_transcript_in_the_local_viewer(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(800.)));
        let path = if cfg!(windows) { r"C:\work\conversation.jsonl" } else { "/work/conversation.jsonl" };
        w.host.answer(cmd::SESSION_PROPERTIES, json!({"transcript": path, "children": [], "constraints": []}));
        w.host.answer(cmd::READ_TEXT_FILE, json!({"text": "{\"kind\":\"message\"}\n"}));
        w.cx.update(|window, cx| crate::panels::open_properties("c-parser", window, cx));
        w.cx.run_until_parked();
        click(&mut w, "props-nav-2");
        click(&mut w, "props-open-transcript");
        assert!(w.cx.debug_bounds("session-properties").is_none());
        assert!(w.cx.debug_bounds("viewer-source").is_some());
        assert_eq!(w.host.calls_of(cmd::READ_TEXT_FILE), [json!({"path": path})]);
        w.cx.simulate_keystrokes("escape");
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("viewer").is_none());
    }

    fn width(w: &mut W<'_>, selector: &'static str) -> gpui::Pixels {
        w.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).size.width
    }

    /// The left button held from `at` through `to`, each step drawn.
    fn drag(w: &mut W<'_>, at: Option<gpui::Point<gpui::Pixels>>, to: &[gpui::Point<gpui::Pixels>]) {
        if let Some(at) = at {
            w.cx.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::none());
        }
        for &p in to {
            w.cx.simulate_mouse_move(p, gpui::MouseButton::Left, Modifiers::none());
            w.cx.run_until_parked();
        }
    }

    fn let_go(w: &mut W<'_>, at: gpui::Point<gpui::Pixels>) {
        w.cx.simulate_mouse_up(at, gpui::MouseButton::Left, Modifiers::none());
        w.cx.run_until_parked();
    }

    /// A divider dragged moves the panes beside it, held short of the least
    /// a pane keeps. Nothing is written while it moves, and a terminal's PTY
    /// is told its size at most once a `HELD_GAP`; let go, the state keeps
    /// where it is, for that layout of the board alone, and the PTY has the
    /// size its pane settled at. Clear board evens it out.
    #[gpui::test]
    fn a_divider_dragged_resizes_its_panes_and_is_kept_per_layout(cx: &mut TestAppContext) {
        use crate::state::Splits;
        use gpui::{point, px};
        let mut w = chats(cx, 2);
        let even = width(&mut w, "pane-1");
        assert!((f32::from(even - width(&mut w, "pane-2"))).abs() < 1.);
        let sizes = |w: &W| w.host.sends_of(cmd::RESIZE_SESSION).into_iter().filter(|a| a["id"] == "c-parser").collect::<Vec<_>>();
        let (sized, saved) = (sizes(&w).len(), w.saves().len());
        let at = w.cx.debug_bounds("split-col").expect("a divider between two panes").center();
        let steps: Vec<_> = (1..=10).map(|n| at + point(px(12. * n as f32), px(0.))).collect();
        drag(&mut w, Some(at), &steps);
        let wide = width(&mut w, "pane-1");
        assert!((f32::from(wide - even) - 120.).abs() < 2., "the divider follows the pointer: {even:?} -> {wide:?}");
        assert_eq!(w.saves().len(), saved, "nothing written while it moves");
        assert_eq!(sizes(&w).len(), sized + 1, "the PTY told once in a HELD_GAP");
        w.cx.executor().advance_clock(crate::term::HELD_GAP);
        drag(&mut w, None, &[at + point(px(130.), px(0.))]);
        assert_eq!(sizes(&w).len(), sized + 2, "and once again after it");
        drag(&mut w, None, &[at + point(px(2000.), px(0.))]);
        assert!(width(&mut w, "pane-2") > px(159.), "the pane past it keeps its least");
        let end = at + point(px(100.), px(0.));
        drag(&mut w, None, &[end]);
        let_go(&mut w, end);
        let share = w.state().current().splits().col;
        assert!(share > 0.55 && share < 0.85, "{share}");
        w.tick();
        assert_eq!(w.saves().len(), saved + 1, "written once, as it is let go");
        assert_eq!(w.saves().last().unwrap().current().splits().col, share);
        let board = w.view.read_with(w.cx, |v, _| v.board.clone());
        let cols = w.cx.update(|_, cx| board.read(cx).terminal_of("c-parser").unwrap().read(cx).geom().cols);
        assert_eq!(sizes(&w).last().unwrap()["cols"], cols, "the PTY has the size it settled at");
        assert!((f32::from(width(&mut w, "pane-1") - even) - 100.).abs() < 2.);
        // Each layout of the board has its own; Clear board evens them out.
        w.ws(|w, cx| w.set_layout(4, cx));
        assert_eq!(w.state().current().splits(), Splits::default());
        let row = w.cx.debug_bounds("split-row-r").expect("the right column's divider").center();
        let (top, left) = (w.cx.debug_bounds("pane-2").unwrap().size.height, w.cx.debug_bounds("pane-1").unwrap().size.height);
        drag(&mut w, Some(row), &[row + point(px(0.), px(5.)), row + point(px(0.), px(60.))]);
        let_go(&mut w, row + point(px(0.), px(60.)));
        assert!((f32::from(w.cx.debug_bounds("pane-2").unwrap().size.height - top) - 60.).abs() < 2.);
        assert_eq!(w.cx.debug_bounds("pane-1").unwrap().size.height, left, "the left column's divider stays");
        let four = w.state().current().splits();
        assert!(four.row_r > 0.5 && four.col == 0.5 && four.row_l == 0.5, "{four:?}");
        w.ws(|w, cx| w.set_layout(2, cx));
        assert_eq!(w.state().current().splits().col, share, "two panes as they were left");
        w.ws(|w, cx| w.clear_board(cx));
        assert_eq!(w.state().current().splits(), Splits::default());
        w.ws(|w, cx| w.set_layout(4, cx));
        assert_eq!(w.state().current().splits(), Splits::default(), "every layout's");
    }

    /// The rows a pane keeps as drawn are those it draws from nothing,
    /// whatever changed on it since: its text, selection, place, theme or
    /// scale.
    #[gpui::test]
    fn rows_kept_as_drawn_are_the_rows_drawn_from_nothing(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let pane = |w: &mut W<'_>| w.view.read_with(w.cx, |v, cx| v.board.read(cx).terminal_of("c-parser").unwrap());
        let rows = |w: &mut W<'_>| pane(w).read_with(w.cx, |p, _| p.drawn.borrow().rows());
        let text = "\x1b[2J\x1b[Hplain \x1b[1;31mbold red\x1b[0m \u{754c}e\u{301}\r\n\x1b[4munder\x1b[4:3mwavy\x1b[0m \u{256d}\u{2500}\u{2573}\u{2588}\r\nlast";
        assert!(w.host.output("c-parser", text.as_bytes()));
        w.settle("c-parser");
        let at = |w: &mut W<'_>, col: f32| {
            let g = pane(w).read_with(w.cx, |p, _| p.geom());
            gpui::point(g.origin.x + g.cell_w * col, g.origin.y + g.line_h * 0.5)
        };
        type Change<'a> = (&'static str, &'a dyn Fn(&mut W<'_>));
        let changes: [Change<'_>; 6] = [
            ("text", &|w| {
                assert!(w.host.output("c-parser", b"\x1b[3;1Hother"));
                w.settle("c-parser");
            }),
            ("a selection", &|w| {
                let (from, to) = (at(w, 0.2), at(w, 8.8));
                drag(w, Some(from), &[to]);
                let_go(w, to);
            }),
            ("another place", &|w| w.ws(|w, cx| w.put(1, "c-parser", cx))),
            ("the selection gone", &|w| {
                let there = at(w, 3.5);
                drag(w, Some(there), &[]);
                let_go(w, there);
            }),
            ("another theme", &|w| {
                w.cx.update(|_, cx| w.models.cycle_theme(cx));
                w.cx.run_until_parked();
            }),
            ("another scale", &|w| w.ws(|w, cx| w.set_ui_scale(125, cx))),
        ];
        let mut last = rows(&mut w);
        for (what, change) in changes {
            change(&mut w);
            let kept = rows(&mut w);
            assert_ne!(kept, last, "{what} shows");
            pane(&mut w).update(w.cx, |p, cx| {
                p.drawn.take();
                cx.notify();
            });
            w.cx.run_until_parked();
            assert_eq!(rows(&mut w), kept, "{what}");
            last = kept;
        }
    }

    /// The copy key's grant in an environment's pane is for the press
    /// straight after a selection there. What is done elsewhere in the window
    /// ends that, though the pane is under none of it and keeps the keyboard.
    #[gpui::test]
    fn a_gesture_elsewhere_in_the_window_takes_the_copy_keys_grant_back(cx: &mut TestAppContext) {
        use gpui::{MouseButton, ScrollDelta, ScrollEvent, point, px};
        let mut w = open_as(cx, demo::kept(&demo::chats_state(2, true)), up(), json!([]), |host| {
            host.session_paths_as(crate::SessionPaths::GuestLinux(1));
            *host.target.lock().unwrap() =
                crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
            *host.coordinator.lock().unwrap() = Some(("a".repeat(32), 1));
        });
        w.cx.update(|window, _| window.activate_window());
        w.focus("c-parser");
        let none = Modifiers::none();
        let cell = |w: &mut W<'_>, pane: usize, col: f32| {
            let g = w.view.read_with(w.cx, |v, cx| v.board.read(cx).terminal_in(pane, cx).unwrap().read(cx).geom());
            point(g.origin.x + g.cell_w * col, g.origin.y + g.line_h * 1.5)
        };
        // Parsed on a thread of its own: a drag goes by the modes only then.
        let output = |w: &mut W<'_>, bytes: &[u8]| {
            assert!(w.host.output("c-parser", bytes));
            w.view.read_with(w.cx, |v, cx| v.board.read(cx).terminal_in(0, cx).unwrap().read(cx).parser().settle());
            w.cx.run_until_parked();
        };
        // Whether Ctrl+C is granted a copy after `between`.
        let granted = |w: &mut W<'_>, what: &str, between: &dyn Fn(&mut W<'_>)| {
            let before = w.host.desktop.written.lock().unwrap().len();
            output(w, b"\x1b[?1003h\x1b[?1006h");
            let (from, to) = (cell(w, 0, 0.5), cell(w, 0, 4.5));
            drag(w, Some(from), &[to]);
            let_go(w, to);
            // The release's own grant, used up.
            output(w, b"\x1b]52;c;?\x07");
            between(w);
            let back = cell(w, 0, 6.5);
            w.cx.simulate_mouse_move(back, None, none);
            assert_eq!(w.focused_terminal().as_deref(), Some("c-parser"), "{what}: the pane keeps the keyboard");
            w.keys("ctrl-c");
            output(w, b"\x1b]52;c;c2VsZWN0aW9u\x07");
            w.host.desktop.written.lock().unwrap().len() - before
        };
        let divider = |w: &mut W<'_>| w.cx.debug_bounds("split-col").expect("a divider between two panes").center();
        assert_eq!(granted(&mut w, "nothing between", &|_| {}), 1);
        let over = |w: &mut W<'_>| {
            let there = cell(w, 1, 3.5);
            w.cx.simulate_mouse_move(there, None, none);
        };
        assert_eq!(granted(&mut w, "the pointer alone, over the other pane and back", &over), 1);
        let moved = |w: &mut W<'_>| {
            let at = divider(w);
            let to = at + point(px(40.), px(0.));
            drag(w, Some(at), &[to]);
            let_go(w, to);
        };
        assert_eq!(granted(&mut w, "the divider dragged", &moved), 0);
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            let pressed = |w: &mut W<'_>| {
                let at = divider(w);
                w.cx.simulate_mouse_down(at, button, none);
                w.cx.simulate_mouse_up(at, button, none);
                // The divider takes the left button alone: past it, any
                // other gives the keyboard to the window.
                if button != MouseButton::Left {
                    w.focus("c-parser");
                }
            };
            assert_eq!(granted(&mut w, &format!("{button:?} pressed on the divider"), &pressed), 0);
        }
        let turned = |w: &mut W<'_>| {
            let position = cell(w, 1, 3.5);
            w.cx.simulate_event(ScrollEvent { position, delta: ScrollDelta::Lines(point(0., 1.)), ..Default::default() });
        };
        assert_eq!(granted(&mut w, "the wheel turned over the other pane", &turned), 0);
        assert_eq!(granted(&mut w, "a new selection", &|_| {}), 1);
    }

    /// A press, one move and the release move the divider: the window's own
    /// listeners take the first move, which gpui's drag would not.
    #[gpui::test]
    fn a_divider_moved_once_then_let_go_moves(cx: &mut TestAppContext) {
        use gpui::{point, px};
        let mut w = chats(cx, 2);
        let even = width(&mut w, "pane-1");
        let at = w.cx.debug_bounds("split-col").unwrap().center();
        let to = at + point(px(50.), px(0.));
        drag(&mut w, Some(at), &[to]);
        let_go(&mut w, to);
        assert!((f32::from(width(&mut w, "pane-1") - even) - 50.).abs() < 2.);
        assert!(w.state().current().splits().col > 0.5);
        // A press and release with no move keeps nothing new.
        w.tick();
        let saved = w.saves().len();
        let at = w.cx.debug_bounds("split-col").unwrap().center();
        drag(&mut w, Some(at), &[]);
        let_go(&mut w, at);
        w.tick();
        assert_eq!(w.saves().len(), saved);
    }

    /// A drag is of the board, layout and divider it was pressed on: another
    /// board or layout under it ends it, and neither board keeps anything.
    #[gpui::test]
    fn a_drag_ends_with_no_trace_when_its_board_or_layout_changes(cx: &mut TestAppContext) {
        use crate::state::Splits;
        use gpui::{point, px};
        let mut w = chats(cx, 2);
        w.ws(|w, cx| w.set_board(1, cx));
        w.ws(|w, cx| w.set_layout(2, cx));
        w.ws(|w, cx| w.set_board(0, cx));
        let at = w.cx.debug_bounds("split-col").unwrap().center();
        drag(&mut w, Some(at), &[at + point(px(30.), px(0.))]);
        w.ws(|w, cx| w.next_board(cx));
        drag(&mut w, None, &[at + point(px(90.), px(0.))]);
        let_go(&mut w, at + point(px(90.), px(0.)));
        let s = w.state();
        assert_eq!((s.boards[0].splits(), s.boards[1].splits()), (Splits::default(), Splits::default()));
        let board = w.view.read_with(w.cx, |v, _| v.board.clone());
        assert!(w.cx.update(|_, cx| board.read(cx).held.is_none()));
        // The same with the layout changed under it.
        w.ws(|w, cx| w.set_board(0, cx));
        let at = w.cx.debug_bounds("split-col").unwrap().center();
        drag(&mut w, Some(at), &[at + point(px(30.), px(0.))]);
        w.ws(|w, cx| w.set_layout(3, cx));
        drag(&mut w, None, &[at + point(px(90.), px(0.))]);
        let_go(&mut w, at + point(px(90.), px(0.)));
        let b = &w.state().boards[0];
        assert_eq!(b.splits, [Splits::default(); 3]);
    }

    /// A move with the button up is a release the window did not see: the
    /// divider stays where it was, kept, and the pointer no longer moves it.
    #[gpui::test]
    fn a_move_with_the_button_up_ends_the_drag(cx: &mut TestAppContext) {
        use gpui::{point, px};
        let mut w = chats(cx, 2);
        let even = width(&mut w, "pane-1");
        let at = w.cx.debug_bounds("split-col").unwrap().center();
        drag(&mut w, Some(at), &[at + point(px(40.), px(0.))]);
        w.cx.simulate_mouse_move(at + point(px(200.), px(0.)), None, Modifiers::none());
        w.cx.run_until_parked();
        w.cx.simulate_mouse_move(at + point(px(250.), px(0.)), None, Modifiers::none());
        w.cx.run_until_parked();
        assert!((f32::from(width(&mut w, "pane-1") - even) - 40.).abs() < 2.);
        assert!(w.state().current().splits().col > 0.5, "kept where it was");
    }

    /// The least a pane keeps holds as the board is laid out: a window made
    /// smaller draws an 85/15 split with the narrow pane at its least, and
    /// the share kept stays.
    #[gpui::test]
    fn a_smaller_window_keeps_each_pane_its_least(cx: &mut TestAppContext) {
        use gpui::{px, size};
        let mut w = chats(cx, 2);
        w.ws(|w, cx| w.set_split(0, 2, crate::state::Split::Col, 0.85, cx));
        w.cx.simulate_resize(size(px(900.), px(600.)));
        w.cx.run_until_parked();
        let narrow = width(&mut w, "pane-2");
        assert!(narrow > px(159.) && narrow < px(162.), "{narrow:?}");
        assert_eq!(w.state().current().splits().col, 0.85);
        w.cx.simulate_resize(size(px(1600.), px(900.)));
        w.cx.run_until_parked();
        assert!(width(&mut w, "pane-2") > px(162.), "with room, the share as kept");
    }

    /// The buttons reach every board, including empty IV. Ctrl+Tab still
    /// works after clicking IV and goes to V, then wraps to I.
    #[gpui::test]
    fn ctrl_tab_goes_round_the_boards_after_the_board_buttons(cx: &mut TestAppContext) {
        let mut w = chats(cx, 4);
        w.focus("c-old");
        for n in 1..=5 {
            click(&mut w, ["board-1", "board-2", "board-3", "board-4", "board-5"][n - 1]);
            assert_eq!(w.state().board, n - 1);
        }
        click(&mut w, "board-4");
        w.keys("ctrl-tab");
        assert_eq!(w.state().board, 4);
        w.keys("ctrl-tab");
        assert_eq!(w.state().board, 0);
    }

    #[gpui::test]
    fn the_title_bars_boards_layouts_clear_and_auto_tile(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        click(&mut w, "board-3");
        assert_eq!(w.state().board, 2);
        click(&mut w, "board-1");
        click(&mut w, "layout-4");
        assert_eq!(w.state().layout(), 4);
        click(&mut w, "auto-tile");
        assert!(!w.state().auto_tile);
        click(&mut w, "clear-board");
        assert!(w.seats().iter().all(Option::is_none));
    }

    #[gpui::test]
    fn the_sidebars_rows_folders_and_pin(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        click(&mut w, "row-c-notes");
        assert_eq!(w.state().peek, Some(Peek::Chat("c-notes".into())));
        click(&mut w, "peek-to-board");
        assert_eq!(w.seats(), [s("c-parser"), s("c-codex"), s("c-notes")]);
        click(&mut w, "folder-f1");
        assert!(!w.state().folders[0].open);
        assert!(w.cx.debug_bounds("row-c-codex").is_none(), "folded away");
        click(&mut w, "sidebar-pin");
        assert!(!w.state().sidebar.pinned);
        click(&mut w, "sidebar-pin");
        assert!(w.state().sidebar.pinned);
    }

    /// A folder's + opens the new-chat dialog on that folder, and the
    /// header under it does not fold.
    #[gpui::test]
    fn a_folders_plus_opens_the_new_chat_dialog_on_it(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let path = w.state().folders[0].path.clone();
        click(&mut w, "folder-f1-new");
        assert!(w.state().folders[0].open, "the header's click is not also taken");
        let on = w.view.read_with(w.cx, |v, cx| match &v.dialogs.read(cx).open {
            Some(crate::dialogs::Dialog::NewChat(d)) => Some(d.read(cx).folder.clone()),
            _ => None,
        });
        assert_eq!(on, Some(path));
    }

    #[gpui::test]
    fn hovering_opens_the_unpinned_sidebar_over_the_same_board(cx: &mut TestAppContext) {
        use gpui::px;
        let mut w = chats(cx, 2);
        let pin = w.cx.debug_bounds("sidebar-pin").unwrap();
        assert_eq!(w.cx.debug_bounds("sidebar-frame").unwrap().size.width, px(232.));
        click(&mut w, "sidebar-pin");
        let leave = w.cx.debug_bounds("pane-2").unwrap().center();
        w.cx.simulate_mouse_move(leave, None, Modifiers::none());
        w.cx.run_until_parked();
        let pane = w.cx.debug_bounds("pane-1").unwrap();
        assert_eq!(w.cx.debug_bounds("sidebar-frame").unwrap().size.width, px(26.));
        assert_eq!(w.cx.debug_bounds("sidebar-pin"), Some(pin));
        assert!(w.cx.debug_bounds("new-chat").is_none());
        assert!(w.cx.debug_bounds("strip-c-parser").is_some());

        w.cx.simulate_mouse_move(pin.center(), None, Modifiers::none());
        w.cx.run_until_parked();
        assert_eq!(w.cx.debug_bounds("sidebar-frame").unwrap().size.width, px(232.));
        assert_eq!(w.cx.debug_bounds("sidebar-pin"), Some(pin));
        assert_eq!(w.cx.debug_bounds("pane-1"), Some(pane));
        assert!(w.cx.debug_bounds("strip-c-parser").is_none());
        let row = w.cx.debug_bounds("row-c-notes").unwrap().center();
        w.cx.simulate_mouse_move(row, None, Modifiers::none());
        w.cx.run_until_parked();
        click(&mut w, "row-c-notes");
        assert_eq!(w.state().active, s("c-notes"));
        w.cx.simulate_mouse_move(leave, None, Modifiers::none());
        w.cx.run_until_parked();
        assert_eq!(w.cx.debug_bounds("sidebar-frame").unwrap().size.width, px(26.));
    }

    #[gpui::test]
    fn the_sidebar_actions_work_without_selecting_the_row(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let at = w.cx.debug_bounds("row-c-notes").unwrap().center();
        assert!(w.cx.debug_bounds("row-rename-c-notes").is_none());
        assert!(w.cx.debug_bounds("row-rename-c-parser").is_some());
        w.cx.simulate_mouse_move(at, None, Modifiers::none());
        w.cx.run_until_parked();
        click(&mut w, "row-rename-c-notes");
        let sidebar = w.view.read_with(w.cx, |v, _| v.sidebar.clone());
        assert!(sidebar.read_with(w.cx, |s, _| s.renaming.as_ref().is_some_and(|r| r.chat == "c-notes")));
        assert_eq!(w.state().active, s("c-parser"));
        w.keys("escape");
        w.cx.simulate_mouse_move(at, None, Modifiers::none());
        w.cx.run_until_parked();
        click(&mut w, "row-delete-c-notes");
        assert!(w.cx.debug_bounds("delete").is_some(), "Delete asks first");
        assert!(w.state().find("c-notes").is_some());
        assert_eq!(w.state().active, s("c-parser"));
    }

    #[gpui::test]
    fn the_sidebar_context_menu_targets_the_clicked_chat(cx: &mut TestAppContext) {
        use gpui::MouseButton;
        let mut w = chats(cx, 2);
        let at = w.cx.debug_bounds("row-c-codex").unwrap().center();
        let right_click = |w: &mut W<'_>| {
            w.cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
            w.cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
            w.cx.run_until_parked();
        };
        right_click(&mut w);
        let properties = w.cx.debug_bounds("sidebar-menu-properties").unwrap();
        let rename = w.cx.debug_bounds("sidebar-menu-rename").unwrap();
        assert!(properties.top() < rename.top());
        assert!(w.cx.debug_bounds("sidebar-menu-rename").is_some());
        let luna = w.cx.debug_bounds("sidebar-menu-copy-luna-id").unwrap();
        let session = w.cx.debug_bounds("sidebar-menu-copy-session-id").unwrap();
        assert!(luna.top() < session.top());
        assert!(w.cx.debug_bounds("sidebar-menu-delete").is_some());
        assert_eq!(w.state().active, s("c-parser"));
        let session = w.state().find("c-codex").unwrap().session_id.clone().unwrap();
        click(&mut w, "sidebar-menu-copy-luna-id");
        right_click(&mut w);
        click(&mut w, "sidebar-menu-copy-session-id");
        assert_eq!(*w.host.desktop.written.lock().unwrap(), ["c-codex".to_owned(), session]);
        assert!(w.cx.debug_bounds("sidebar-menu").is_none());
        right_click(&mut w);
        w.keys("escape");
        assert!(w.cx.debug_bounds("sidebar-menu").is_none());
        right_click(&mut w);
        click(&mut w, "sidebar-menu-properties");
        assert_eq!(w.host.calls_of(cmd::SESSION_PROPERTIES), [json!({"id": "c-codex"})]);
        assert_eq!(w.state().active, s("c-parser"));
    }

    #[gpui::test]
    fn the_sidebar_keyboard_opens_renames_and_confirms_delete(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        sidebar_keys(&mut w, "f6 tab enter");
        assert_eq!(w.state().peek, Some(Peek::Pane(0)));
        sidebar_keys(&mut w, "escape f6 tab f2");
        assert!(w.cx.debug_bounds("rename-input").is_some());
        sidebar_keys(&mut w, "escape f6 tab delete");
        assert!(w.cx.debug_bounds("delete").is_some());
        assert!(w.state().find("c-parser").is_some());
    }

    #[gpui::test]
    fn the_sidebar_keyboard_reaches_the_row_buttons_and_menu(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        sidebar_keys(&mut w, "f6 tab shift-f10");
        assert!(w.cx.debug_bounds("sidebar-menu").is_some());
        sidebar_keys(&mut w, "down down down enter");
        assert_eq!(*w.host.desktop.written.lock().unwrap(), ["0d6f1c2e-0000-4000-8000-000000000001"]);
        sidebar_keys(&mut w, "menu");
        assert!(w.cx.debug_bounds("sidebar-menu").is_some());
        sidebar_keys(&mut w, "escape tab enter");
        assert!(w.cx.debug_bounds("rename-input").is_some(), "Tab reaches the pencil");
        sidebar_keys(&mut w, "escape f6 tab tab tab enter");
        assert!(w.cx.debug_bounds("delete").is_some(), "Tab reaches the bin");
    }

    #[gpui::test]
    fn a_session_id_that_arrives_in_an_open_row_menu_is_keyboard_reachable(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        sidebar_keys(&mut w, "f6 tab");
        for key in ["down", "tab"] {
            w.ws(|ws, cx| {
                ws.state.find_mut("c-parser").unwrap().session_id = None;
                cx.notify();
            });
            sidebar_keys(&mut w, "shift-f10 down down");
            let session = "0d6f1c2e-0000-4000-8000-000000000001";
            w.ws(|ws, cx| {
                ws.state.find_mut("c-parser").unwrap().session_id = Some(session.into());
                cx.notify();
            });
            sidebar_keys(&mut w, &format!("{key} enter"));
            assert!(w.cx.debug_bounds("sidebar-menu").is_none());
            assert_eq!(w.host.desktop.written.lock().unwrap().pop().as_deref(), Some(session));
        }
    }

    #[gpui::test]
    fn the_sidebar_closes_on_window_exit_without_a_last_mouse_move(cx: &mut TestAppContext) {
        use crate::kit::tip::POINTER_OUT;
        let w = open(cx, demo::kept(&demo::chats_state(2, false)));
        let pin = w.cx.debug_bounds("sidebar-pin").unwrap().center();
        w.cx.simulate_mouse_move(pin, None, Modifiers::none());
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("new-chat").is_some());
        POINTER_OUT.with(|flag| flag.set(true));
        w.cx.update(|window, _| window.refresh());
        w.cx.run_until_parked();
        let closed = w.cx.debug_bounds("new-chat").is_none();
        POINTER_OUT.with(|flag| flag.set(false));
        w.cx.simulate_mouse_move(pin, None, Modifiers::none());
        w.cx.run_until_parked();
        assert!(closed);
        assert!(w.cx.debug_bounds("new-chat").is_some(), "hover reopens the list on re-entry");
    }

    #[gpui::test]
    fn the_sidebar_title_gives_room_to_the_account(cx: &mut TestAppContext) {
        let mut state = demo::chats_state(2, true);
        let chat = state.find_mut("c-notes").unwrap();
        chat.account = "workspace-automation".into();
        chat.name = "A title that would otherwise use the whole row".into();
        let w = open(cx, demo::kept(&state));
        let account = w.cx.debug_bounds("sidebar-account-c-notes").unwrap();
        assert!(account.size.width > crate::scale::u(92.));
        let row = w.cx.debug_bounds("row-c-notes").unwrap();
        assert!(account.right() <= row.right());
    }

    #[gpui::test]
    fn the_sidebar_scrollbar_leaves_hover_actions_in_reach(cx: &mut TestAppContext) {
        use gpui::{point, px, size};
        let mut state = demo::chats_state(2, false);
        let extra = state.find("c-notes").unwrap().clone();
        for n in 0..24 {
            state.folders[0].chats.push(crate::state::Chat { id: format!("extra-{n}"), session_id: None, ..extra.clone() });
        }
        let w = open(cx, demo::kept(&state));
        w.cx.simulate_resize(size(px(683.), px(400.)));
        w.cx.run_until_parked();
        let pin = w.cx.debug_bounds("sidebar-pin").unwrap().center();
        w.cx.simulate_mouse_move(pin, None, Modifiers::none());
        w.cx.run_until_parked();
        w.cx.update(|window, cx| window.simulate_next_frame(cx));
        w.cx.run_until_parked();

        let row = w.cx.debug_bounds("row-c-codex").unwrap();
        w.cx.simulate_mouse_move(row.center(), None, Modifiers::none());
        w.cx.run_until_parked();
        let delete = w.cx.debug_bounds("row-delete-c-codex").unwrap();
        let right = w.cx.debug_bounds("sidebar-frame").unwrap().right();
        assert!(delete.right() <= right - px(14.), "the scrollbar gutter is clear");
        let probe = crate::selector::clips::hitbox("row-delete-c-codex").unwrap();
        assert!(w.cx.update(|window, _| probe.is_hovered_at(delete.center(), window)));
        w.cx.simulate_mouse_move(point(right - px(5.), row.center().y), None, Modifiers::none());
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("new-chat").is_some(), "the list stays open over the scrollbar");
        assert!(w.cx.debug_bounds("row-delete-c-codex").is_none());
    }

    /// A row's tooltip comes once the pointer has rested on it, and while
    /// it is up no frame is painted: it costs nothing idle.
    #[gpui::test]
    fn a_rows_tooltip_shows_after_its_delay_and_holds_still(cx: &mut TestAppContext) {
        let w = chats(cx, 2);
        // What the start still has to draw, drawn first.
        w.cx.executor().advance_clock(Duration::from_secs(60));
        w.cx.run_until_parked();
        let at = w.cx.debug_bounds("row-c-codex").expect("the row is drawn").center();
        w.cx.simulate_mouse_move(at, None, Modifiers::none());
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("tip").is_none(), "not before its delay");
        w.cx.executor().advance_clock(Duration::from_secs(1));
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("tip").is_some(), "up after it");
        let painted = w.view.read_with(w.cx, |v, cx| v.title_bar.read(cx).controls.painted.clone());
        let frames = painted.get();
        w.cx.executor().advance_clock(Duration::from_secs(60));
        w.cx.run_until_parked();
        assert_eq!(painted.get(), frames, "no frame painted while it is up");
        w.cx.simulate_mouse_move(point_far(), None, Modifiers::none());
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("tip").is_none(), "gone as the pointer leaves");
    }

    /// A chat's long name wraps in its tooltip, which stays inside the
    /// window and no wider than its cap.
    #[gpui::test]
    fn a_long_name_wraps_in_its_tooltip_inside_the_window(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let long = "a very long chat title that goes on ".repeat(5);
        w.ws(|w, cx| w.rename("c-codex", &long, cx));
        let at = w.cx.debug_bounds("row-c-codex").unwrap().center();
        w.cx.simulate_mouse_move(at, None, Modifiers::none());
        w.cx.executor().advance_clock(Duration::from_secs(1));
        w.cx.run_until_parked();
        let tip = w.cx.debug_bounds("tip").expect("the tooltip is up");
        let (window, scale) = w.cx.update(|window, _| (window.viewport_size().width, crate::scale::current()));
        assert!(tip.size.width <= gpui::px(crate::kit::tip::TIP_MAX * scale + 1.), "{tip:?}");
        assert!(tip.right() <= window, "{tip:?} in {window:?}");
        let line = crate::scale::text();
        assert!(tip.size.height > line * 2., "the name wraps: {tip:?}");
    }

    /// The pointer gone out of the window with no move after the last one
    /// inside (Windows' WM_MOUSELEAVE): gpui draws every view again, and
    /// the tooltip is taken down; back in, they offer it again.
    #[gpui::test]
    fn a_tooltip_goes_when_the_pointer_leaves_the_window(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let at = w.cx.debug_bounds("board-2").expect("the board button is drawn").center();
        w.cx.simulate_mouse_move(at, None, Modifiers::none());
        w.cx.executor().advance_clock(Duration::from_secs(1));
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("tip").is_some());
        let leave = |w: &mut W<'_>, out: bool| {
            crate::kit::tip::POINTER_OUT.with(|c| c.set(out));
            w.cx.update(|window, _| window.refresh());
            w.cx.run_until_parked();
        };
        leave(&mut w, true);
        assert!(w.cx.debug_bounds("tip").is_none(), "taken down as the pointer left");
        leave(&mut w, false);
        w.cx.simulate_mouse_move(at + gpui::point(gpui::px(1.), gpui::px(0.)), None, Modifiers::none());
        w.cx.executor().advance_clock(Duration::from_secs(1));
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("tip").is_some(), "offered again back in");
    }

    /// Ctrl+N and Ctrl+- do what they do anywhere in the window.
    fn window_keys_work(w: &mut W<'_>, after: &str) {
        let dialogs = w.view.read_with(w.cx, |v, _| v.dialogs.clone());
        let scale = w.state().ui_scale;
        w.keys("ctrl--");
        assert!(w.state().ui_scale < scale, "Ctrl+-: {after}");
        w.keys("ctrl-0");
        w.keys("ctrl-n");
        assert_eq!(dialogs.read_with(w.cx, |d, _| d.shown()), Some("new-chat"), "Ctrl+N: {after}");
        w.keys("escape");
        assert!(dialogs.read_with(w.cx, |d, _| d.shown()).is_none(), "Esc closes New chat: {after}");
    }

    /// Every panel, closed by Esc, by its X and by what closes it from
    /// outside, gives the keyboard back: to the active pane's terminal, or
    /// with no pane open to the window.
    #[gpui::test]
    fn a_closed_panel_gives_the_keyboard_back(cx: &mut TestAppContext) {
        use crate::panels::{self, Panel};
        for panes in [true, false] {
            let mut state = demo::chats_state(2, true);
            if !panes {
                state.clear_board(0);
                state.active = None;
            }
            let mut w = open_as(cx, demo::kept(&state), up(), json!([]), |host| {
                panels::demo::answer_all(host);
                crate::dialogs::demo::answer_all(host);
            });
            let home = panes.then(|| "c-parser".to_owned());
            if panes {
                w.focus("c-parser");
            }
            for (panel, close) in [
                (Panel::Library, "library-close"),
                (Panel::Settings, "settings-close"),
                (Panel::Accounts, "accounts-close"),
                (Panel::Properties, "session-properties-close"),
            ] {
                if panel == Panel::Properties && !panes {
                    continue;
                }
                for how in ["escape", "x", "outside"] {
                    let after = format!("{panel:?} by {how}, panes: {panes}");
                    let layer = w.view.read_with(w.cx, |v, _| v.panels.clone());
                    w.cx.update(|window, cx| layer.update(cx, |l, cx| l.open(panel, window, cx)));
                    w.cx.run_until_parked();
                    assert_eq!(layer.read_with(w.cx, |l, _| l.shown()), Some(panel));
                    assert!(w.focused_terminal().is_none(), "the panel has the keyboard: {after}");
                    match how {
                        "escape" => w.keys("escape"),
                        "x" => click(&mut w, close),
                        _ => layer.update(w.cx, |l, cx| l.close(cx)),
                    }
                    w.cx.run_until_parked();
                    assert!(layer.read_with(w.cx, |l, _| l.shown()).is_none(), "{after}");
                    assert_eq!(w.focused_terminal(), home, "{after}");
                    window_keys_work(&mut w, &after);
                    assert_eq!(w.focused_terminal(), home, "New chat closed: {after}");
                }
            }
        }
    }

    /// A dialog over a panel gives the keyboard back to the panel, not to a
    /// terminal under it: Esc then closes the panel.
    #[gpui::test]
    fn a_dialog_over_a_panel_gives_the_keyboard_back_to_it(cx: &mut TestAppContext) {
        use crate::panels::{self, Panel};
        let mut w = open_as(cx, demo::kept(&demo::chats_state(2, true)), up(), json!([]), |host| {
            panels::demo::answer_all(host);
            crate::dialogs::demo::answer_all(host);
        });
        w.focus("c-parser");
        let (panels, dialogs) = w.view.read_with(w.cx, |v, _| (v.panels.clone(), v.dialogs.clone()));
        w.cx.update(|window, cx| panels.update(cx, |l, cx| l.open(Panel::Settings, window, cx)));
        w.cx.run_until_parked();
        w.keys("ctrl-n");
        assert_eq!(dialogs.read_with(w.cx, |d, _| d.shown()), Some("new-chat"));
        w.keys("escape");
        assert!(dialogs.read_with(w.cx, |d, _| d.shown()).is_none());
        assert_eq!(panels.read_with(w.cx, |l, _| l.shown()), Some(Panel::Settings));
        assert!(w.focused_terminal().is_none(), "the panel has it, not a terminal under it");
        w.keys("escape");
        assert!(panels.read_with(w.cx, |l, _| l.shown()).is_none(), "Esc is the panel's");
        assert_eq!(w.focused_terminal().as_deref(), Some("c-parser"));
        assert!(w.typed("c-parser").iter().all(|t| t != "\x1b"), "no Esc reached the CLI under them");
    }

    /// The list, the status bar and a pane's title bar take a status's color
    /// from one place (kit/badge.rs), wide and narrow.
    #[gpui::test]
    fn every_status_is_drawn_from_one_place(cx: &mut TestAppContext) {
        use crate::kit::drawn_status::take;
        let ids = ["c-parser", "c-codex", "c-notes", "c-old"];
        let of = [Status::Working, Status::Waiting, Status::Background, Status::Resting];
        let w = open(cx, demo::kept(&demo::chats_state(4, true)));
        let lives = ["running", "asking", "ended", "ended"]
            .iter()
            .zip(ids)
            .map(|(phase, id)| json!({ "id": id, "life": { "phase": phase, "background": { "shells": u32::from(id == "c-notes") } } }));
        w.mailbox.event(crate::status::event::POWER_STATE, json!({ "revision": 1, "summary": { "sessions": lives.collect::<Vec<_>>() } }));
        w.cx.run_until_parked();
        for (span, pane) in [(1600., "chip"), (700., "dot")] {
            take();
            w.cx.simulate_resize(gpui::size(gpui::px(span), gpui::px(800.)));
            w.cx.update(|window, _| window.refresh());
            w.cx.run_until_parked();
            let drawn = take();
            for status in of {
                assert!(drawn.contains(&("count", status)), "the bar's {status:?} at {span}");
                assert!(drawn.contains(&("row", status)), "the list's {status:?} at {span}");
                assert!(drawn.contains(&(pane, status)), "a pane's {status:?} at {span}");
            }
        }
    }

    /// A pill is cut only where the bar has no room for it: on a wide pane
    /// "Claude Code default" and "1 waiting for you" are whole, past the share
    /// each is given when short.
    #[gpui::test]
    fn a_panes_pills_are_whole_where_the_bar_has_room(cx: &mut TestAppContext) {
        let mut state = demo::chats_state(1, true);
        let chat = state.find_mut("c-parser").unwrap();
        (chat.model, chat.account) = (None, "an-account-with-a-long-name".into());
        assert_eq!(chat.pane_model(), "Claude Code default");
        let mut w = open_as(cx, demo::kept(&state), up(), demo::looks(), |host| {
            host.answer(crate::dialogs::cmd::BACKGROUND_HELPERS, crate::dialogs::demo::helpers());
        });
        let resize = |w: &mut W<'_>, span| {
            w.cx.simulate_resize(gpui::size(gpui::px(span), gpui::px(800.)));
            w.cx.run_until_parked();
        };
        let words = |w: &mut W<'_>, text: &str| {
            w.cx.update(|window, _| {
                let font = gpui::font(crate::font::FAMILY);
                let font = window.text_system().resolve_font(&font);
                text.chars().map(|c| window.text_system().layout_width(font, crate::scale::text(), c)).sum::<gpui::Pixels>()
            })
        };
        resize(&mut w, 1900.);
        for (pill, text) in [
            ("pane-1-helpers-waiting", "1 waiting for you"),
            ("pane-1-model", "Claude Code default"),
            ("pane-1-account", "an-account-with-a-long-name"),
        ] {
            let (whole, drawn) = (words(&mut w, text), width(&mut w, pill));
            assert!(drawn >= whole + crate::scale::u(18.), "{pill}: {drawn:?} for {whole:?} of text");
        }
        assert!(w.cx.debug_bounds("pane-1-menu").unwrap().right() <= gpui::px(1900.));
        // Short of room, what is over its share goes first.
        resize(&mut w, 800.);
        assert!(width(&mut w, "pane-1-model") <= crate::scale::u(110.));
        assert!(width(&mut w, "pane-1-name") >= crate::scale::u(20.));
    }

    #[gpui::test]
    fn a_panes_folder_holds_while_the_name_gives_way(cx: &mut TestAppContext) {
        let mut state = demo::term_state();
        state.find_mut(demo::DEMO_CHAT).unwrap().name = "A long chat title ".repeat(9);
        let mut w = open_as(cx, demo::kept(&state), up(), demo::looks(), |host| {
            host.answer(cmd::PANE_REPOSITORY, json!({ "name": "worktree".repeat(12), "path": "/work/parser", "worktree": false }));
        });
        let resize = |w: &mut W<'_>, span| {
            w.cx.simulate_resize(gpui::size(gpui::px(span), gpui::px(800.)));
            w.cx.run_until_parked();
        };
        resize(&mut w, 1600.);
        let name = width(&mut w, "pane-1-name");
        let folder = width(&mut w, "pane-1-folder");
        assert!(folder <= crate::scale::u(crate::board::header::FOLDER_MAX) + gpui::px(0.5), "a long folder is capped: {folder:?}");
        resize(&mut w, 683.);
        let narrowed_name = width(&mut w, "pane-1-name");
        let narrowed_folder = width(&mut w, "pane-1-folder");
        assert!(narrowed_name < name, "{name:?} → {narrowed_name:?}");
        assert!(folder - narrowed_folder < name - narrowed_name, "the name gives way more than the folder");
        let name_end = w.cx.debug_bounds("pane-1-name").unwrap().right();
        let folder_start = w.cx.debug_bounds("pane-1-folder").unwrap().left();
        assert!(folder_start - name_end <= crate::scale::u(12.), "the title and metadata are grouped");
    }

    #[gpui::test]
    fn a_long_folder_leaves_room_for_a_panes_rename_editor(cx: &mut TestAppContext) {
        let mut state = demo::chats_state(2, true);
        state.find_mut("c-parser").unwrap().worktree_path = Some(format!("/work/{}", "worktree".repeat(32)));
        let mut w = open_with(cx, demo::kept(&state), up(), demo::looks());
        w.cx.simulate_resize(gpui::size(gpui::px(1000.), gpui::px(620.)));
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("pane-1-folder").is_some());
        click(&mut w, "pane-1-menu");
        click(&mut w, "menu-rename");
        assert!(width(&mut w, "pane-1-rename") >= crate::scale::u(40.));
        assert!(w.cx.debug_bounds("pane-1-folder").is_none());
        let board = w.view.read_with(w.cx, |v, _| v.board.clone());
        let input = board.read_with(w.cx, |b, _| b.renaming.as_ref().unwrap().input.clone());
        w.cx.update(|window, cx| input.update(cx, |i, cx| i.set_value("Parser, renamed", window, cx)));
        w.keys("enter");
        assert_eq!(w.state().find("c-parser").unwrap().name, "Parser, renamed");
    }

    /// The folder tooltip gives the full path, and the context tooltip
    /// gives the denominator and any estimated tokens remaining.
    #[gpui::test]
    fn a_pane_tips_the_folder_and_context_separately(cx: &mut TestAppContext) {
        let w = open_as(cx, demo::kept(&demo::chats_state(2, true)), up(), demo::looks(), |host| {
            host.answer(cmd::PANE_REPOSITORY, json!({ "name": "parser", "path": r"C:\work\parser", "worktree": false }));
        });
        w.cx.simulate_resize(gpui::size(gpui::px(1920.), gpui::px(800.)));
        w.cx.executor().advance_clock(workspace::EVERY);
        w.cx.run_until_parked();
        let live = w.models.workspace.read_with(w.cx, |w, _| w.live("c-parser"));
        assert_eq!((live.context, live.to_compact), (Some(0.64), Some(347_400)));
        assert!(live.context_auto_compact);
        let tip = |auto, left| crate::board::header::ctx_tip(auto, left).into_iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(tip(true, Some(347_400)), ["Share of auto-compaction limit", "~347k tokens to auto-compaction (estimated)"]);
        assert_eq!(tip(true, None), ["Share of auto-compaction limit"]);
        assert_eq!(tip(false, None), ["Share of model window"]);
        for (pane, first_line) in
            [("pane-1-folder", "parser"), ("pane-1-ctx", "Share of auto-compaction limit"), ("pane-2-ctx", "Share of model window")]
        {
            let at = w.cx.debug_bounds(pane).unwrap_or_else(|| panic!("no {pane} drawn")).center();
            w.cx.simulate_mouse_move(at, None, Modifiers::none());
            w.cx.executor().advance_clock(Duration::from_secs(1));
            w.cx.run_until_parked();
            assert!(w.cx.debug_bounds("tip").is_some(), "{pane}");
            crate::kit::tip::SHOWN_TIP.with(|lines| {
                let lines = lines.borrow();
                assert_eq!(lines[0].as_str(), first_line, "{pane}");
                if pane == "pane-1-folder" {
                    assert_eq!(lines[1].as_str(), r"C:\work\parser");
                }
            });
            w.cx.simulate_mouse_move(point_far(), None, Modifiers::none());
            w.cx.run_until_parked();
        }
    }

    fn point_far() -> gpui::Point<gpui::Pixels> {
        gpui::point(gpui::px(2000.), gpui::px(2000.))
    }

    #[gpui::test]
    fn a_panes_menu_moves_swaps_and_unseats_and_its_ids_are_copied(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.ws(|w, cx| w.set_auto_tile(false, cx));
        click(&mut w, "pane-1-menu");
        click(&mut w, "menu-swap-2");
        assert_eq!(w.seats(), [s("c-codex"), s("c-parser")]);
        click(&mut w, "pane-2-menu");
        click(&mut w, "menu-move-1");
        assert_eq!(w.seats(), [s("c-parser"), None]);
        click(&mut w, "pane-1-menu");
        click(&mut w, "menu-copy-luna-id");
        click(&mut w, "pane-1-menu");
        click(&mut w, "menu-copy-session-id");
        assert_eq!(*w.host.desktop.written.lock().unwrap(), ["c-parser", "0d6f1c2e-0000-4000-8000-000000000001"]);
        w.cx.simulate_resize(gpui::size(gpui::px(683.), gpui::px(600.)));
        w.cx.run_until_parked();
        click(&mut w, "pane-1-menu");
        click(&mut w, "menu-unseat");
        assert_eq!(w.seats(), [None, None]);
    }

    #[gpui::test]
    fn a_guest_chat_copies_its_luna_id_before_the_session_id_is_known(cx: &mut TestAppContext) {
        use crate::Host;
        let mut w = guest_board(cx, false);
        let session_menu = "menu-copy-session-id";
        w.ws(|ws, _| ws.state.find_mut("c-parser").unwrap().session_id = None);
        click(&mut w, "pane-1-menu");
        click(&mut w, session_menu);
        assert!(w.cx.debug_bounds(session_menu).is_some());
        assert!(w.host.desktop.written.lock().unwrap().is_empty());
        click(&mut w, "menu-copy-luna-id");
        assert_eq!(*w.host.desktop.written.lock().unwrap(), ["c-parser"]);

        let sidebar = w.view.read_with(w.cx, |view, _| view.sidebar.clone());
        let place = crate::state::Place::new(&w.host.binding().target, "c-parser");
        let at = gpui::point(gpui::px(100.), gpui::px(100.));
        sidebar.update(w.cx, |sidebar, cx| sidebar.open_menu(place.clone(), at, cx));
        w.cx.run_until_parked();
        let width = w.cx.debug_bounds("sidebar-menu").unwrap().size.width;
        click(&mut w, "sidebar-menu-copy-session-id");
        assert!(w.cx.debug_bounds("sidebar-menu-copy-session-id").is_some());
        click(&mut w, "sidebar-menu-copy-luna-id");
        assert_eq!(*w.host.desktop.written.lock().unwrap(), ["c-parser", "c-parser"]);

        let session = "a".repeat(256);
        w.ws(|ws, _| ws.state.find_mut("c-parser").unwrap().session_id = Some(session.clone()));
        sidebar.update(w.cx, |sidebar, cx| sidebar.open_menu(place, at, cx));
        w.cx.run_until_parked();
        assert_eq!(w.cx.debug_bounds("sidebar-menu").unwrap().size.width, width);
        click(&mut w, "sidebar-menu-copy-session-id");
        assert_eq!(w.host.desktop.written.lock().unwrap().last(), Some(&session));
    }

    #[gpui::test]
    fn the_peeks_close_and_a_rows_delete(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let a = asked.clone();
        w.ws(move |w, _| w.seams.delete_chat = Some(std::rc::Rc::new(move |id, _, _| a.lock().unwrap().push(id))));
        click(&mut w, "row-c-notes");
        click(&mut w, "peek-close");
        assert_eq!(w.state().peek, None);
        // Closing the peek restores the underlying pane's selection.
        assert!(w.cx.debug_bounds("row-delete-c-parser").is_some());
        let at = w.cx.debug_bounds("row-c-notes").unwrap().center();
        w.cx.simulate_mouse_move(at, None, Modifiers::none());
        w.cx.run_until_parked();
        click(&mut w, "row-delete-c-notes");
        assert_eq!(*asked.lock().unwrap(), ["c-notes"]);
    }

    /// Delete goes through the dialog's seam for each pane.
    #[gpui::test]
    fn a_panes_delete_asks_first(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let a = asked.clone();
        w.ws(move |w, _| w.seams.delete_chat = Some(std::rc::Rc::new(move |id, _, _| a.lock().unwrap().push(id))));
        click(&mut w, "pane-2-delete");
        click(&mut w, "pane-1-menu");
        click(&mut w, "menu-delete");
        assert_eq!(*asked.lock().unwrap(), ["c-codex", "c-parser"]);
        assert_eq!(w.seats(), [s("c-parser"), s("c-codex")]);
        assert!(w.state().find("c-codex").is_some() && w.state().find("c-parser").is_some());
    }

    #[gpui::test]
    fn a_minimum_width_left_pane_keeps_its_menu_inside_the_window(cx: &mut TestAppContext) {
        use gpui::{px, size};
        let mut state = demo::chats_state(2, false);
        state.set_split(0, 2, crate::state::Split::Col, crate::state::SPLIT_MIN);
        let mut w = open(cx, demo::kept(&state));
        w.cx.simulate_resize(size(px(683.), px(400.)));
        w.cx.run_until_parked();
        let narrow = width(&mut w, "pane-1");
        assert!(narrow > px(159.) && narrow < px(162.), "{narrow:?}");
        click(&mut w, "pane-1-menu");
        let menu = w.cx.debug_bounds("pane-menu").unwrap();
        assert!(menu.left() >= px(0.) && menu.right() <= px(683.), "{menu:?}");
        click(&mut w, "menu-copy-session-id");
        assert_eq!(*w.host.desktop.written.lock().unwrap(), ["0d6f1c2e-0000-4000-8000-000000000001"]);
    }

    #[gpui::test]
    fn a_pane_menu_holds_the_pills_its_column_cannot_show(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(800.)));
        w.ws(|w, cx| w.set_split(0, 2, crate::state::Split::Col, 0.72, cx));
        w.cx.run_until_parked();
        for (model, minimize, title_id, menu, full) in [
            ("pane-1-model", "pane-1-unseat", "pane-1-copy-id", "pane-1-menu", true),
            ("pane-2-model", "pane-2-unseat", "pane-2-copy-id", "pane-2-menu", false),
        ] {
            assert_eq!(w.cx.debug_bounds(model).is_some(), full);
            assert_eq!(w.cx.debug_bounds(minimize).is_some(), full);
            assert!(w.cx.debug_bounds(title_id).is_none());
            click(&mut w, menu);
            assert_eq!(w.cx.debug_bounds("menu-model").is_some(), !full);
            assert_eq!(w.cx.debug_bounds("menu-unseat").is_some(), !full);
            assert!(w.cx.debug_bounds("menu-copy-luna-id").is_some());
            assert!(w.cx.debug_bounds("menu-copy-session-id").is_some());
            assert!(w.cx.debug_bounds("menu-rename").is_some());
            assert!(w.cx.debug_bounds("menu-delete").is_some());
            w.keys("escape");
        }
    }

    #[gpui::test]
    fn a_pane_opens_the_worktree_even_though_its_chip_names_the_main_repo(cx: &mut TestAppContext) {
        let mut state = demo::term_state();
        let path = r"C:\work\luna\.claude\worktrees\wt-130";
        state.find_mut(demo::DEMO_CHAT).unwrap().worktree_path = Some(path.into());
        let mut w = open_as(cx, demo::kept(&state), up(), demo::looks(), |host| {
            let folder = json!({ "name": "luna", "path": path, "worktree": true });
            host.answer(cmd::PANE_REPOSITORY, folder.clone());
            host.answer(cmd::OPEN_PANE_FOLDER, json!({ "folder": folder }));
        });
        click(&mut w, "pane-1-folder");
        assert_eq!(w.host.calls_of(cmd::OPEN_PANE_FOLDER), [json!({ "id": demo::DEMO_CHAT })]);
        assert_eq!(w.host.calls_of(cmd::PANE_REPOSITORY), [json!({ "id": demo::DEMO_CHAT })]);
    }

    #[gpui::test]
    fn a_pane_folder_tip_tracks_the_open_result_even_when_an_older_lookup_finishes_later(cx: &mut TestAppContext) {
        let mut w = open_as(cx, demo::kept(&demo::term_state()), up(), demo::looks(), |host| host.defer(cmd::PANE_REPOSITORY));
        let tip = |w: &mut W<'_>| {
            w.cx.simulate_mouse_move(point_far(), None, Modifiers::none());
            w.cx.run_until_parked();
            let at = w.cx.debug_bounds("pane-1-folder").unwrap().center();
            w.cx.simulate_mouse_move(at, None, Modifiers::none());
            w.cx.executor().advance_clock(Duration::from_secs(1));
            w.cx.run_until_parked();
            crate::kit::tip::SHOWN_TIP.with(|lines| lines.borrow().iter().map(ToString::to_string).collect::<Vec<_>>())
        };
        assert_eq!(tip(&mut w), ["Resolving folder…"]);
        let worktree = json!({ "name": "parser", "path": "/work/tree", "worktree": true });
        let saved = json!({ "name": "parser", "path": "/work/parser", "worktree": false });
        w.host.answer(cmd::OPEN_PANE_FOLDER, json!({ "folder": worktree }));
        click(&mut w, "pane-1-folder");
        assert!(w.host.resolve(cmd::PANE_REPOSITORY, Ok(saved.clone())));
        w.cx.run_until_parked();
        assert_eq!(tip(&mut w), ["parser", "/work/tree"]);
        w.host.answer(cmd::OPEN_PANE_FOLDER, json!({ "folder": saved }));
        click(&mut w, "pane-1-folder");
        assert_eq!(tip(&mut w), ["parser", "/work/parser"]);
        assert!(w.host.desktop.notices.lock().unwrap().iter().any(|n| n.body == "Opened /work/parser"));
    }

    #[gpui::test]
    fn a_pane_folder_can_be_opened_with_the_keyboard_when_its_chip_is_hidden(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.ws(|w, cx| w.set_auto_tile(false, cx));
        w.cx.simulate_resize(gpui::size(gpui::px(683.), gpui::px(500.)));
        w.cx.run_until_parked();
        assert!(w.cx.debug_bounds("pane-1-folder").is_none());
        let activate = |w: &mut W<'_>, key: &'static str| {
            let keystroke = gpui::Keystroke::parse(key).unwrap();
            w.cx.simulate_event(gpui::KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false });
            w.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        };
        w.keys("shift-f6");
        activate(&mut w, "enter");
        assert!(w.cx.debug_bounds("menu-folder").is_some());
        activate(&mut w, "space");
        assert_eq!(w.host.calls_of(cmd::OPEN_PANE_FOLDER), [json!({ "id": "c-parser" })]);
        assert!(w.cx.debug_bounds("menu-folder").is_none());
        activate(&mut w, "enter");
        assert!(w.cx.debug_bounds("menu-folder").is_some(), "focus returned to the opener");
        w.keys("tab");
        activate(&mut w, "enter");
        assert_eq!(w.seats(), [None, s("c-codex")]);
    }

    #[gpui::test]
    fn a_pane_lookup_stays_in_flight_across_board_switches_and_leaves_one_slot_when_answered(cx: &mut TestAppContext) {
        let mut state = demo::chats_state(4, true);
        state.find_mut("c-old").unwrap().board = 1;
        state.set_board(1);
        state.put(0, "c-old");
        state.set_board(0);
        let mut w = open_as(cx, demo::kept(&state), up(), demo::looks(), |host| host.defer(cmd::PANE_REPOSITORY));
        let first = w.host.calls_of(cmd::PANE_REPOSITORY);
        assert_eq!(first.len(), 2);
        w.ws(|w, cx| w.set_board(1, cx));
        w.ws(|w, cx| w.set_board(0, cx));
        w.ws(|w, cx| w.set_board(1, cx));
        assert_eq!(w.host.calls_of(cmd::PANE_REPOSITORY), first);
        assert!(w.host.resolve(cmd::PANE_REPOSITORY, Ok(Value::Null)));
        w.cx.run_until_parked();
        assert_eq!(w.host.calls_of(cmd::PANE_REPOSITORY).last(), Some(&json!({ "id": "c-old" })));
        assert_eq!(w.host.calls_of(cmd::PANE_REPOSITORY).len(), 3);
    }

    #[gpui::test]
    fn the_import_notices_ok_dismisses_it(cx: &mut TestAppContext) {
        let mut w = open(cx, json!({ "saved": null, "oldError": "x" }));
        click(&mut w, "import-notice-ok");
        assert!(w.cx.debug_bounds("import-notice").is_none());
    }
}

/// The host's offer to turn G-SYNC off in the NVIDIA profile that holds
/// luna.exe (desktop::event::GSYNC_OFFER) is a notice with three choices,
/// asked once the preferences settle and only while they say to: Not now
/// for this run, Don't ask again kept in the preferences, and Turn off
/// asks the host for that profile and nothing else.
/// Where the host could not, why takes its place.
#[gpui::test]
fn the_gsync_offer_asks_until_answered(cx: &mut TestAppContext) {
    let prefs = json!({ "sound": true, "newChat": { "worktree": true, "tools": false }, "gsyncAsk": true });
    let mut w = open_as(cx, json!({ "saved": null }), up(), json!([]), |h| h.answer(panels_cmd::WINDOW_PREFS, prefs));
    let offer = json!({ "profile": "Luna", "exe": "luna.exe", "apps": { "kind": "count", "value": 20 } });
    assert!(w.mailbox.event(crate::desktop::event::GSYNC_OFFER, offer.clone()));
    w.cx.run_until_parked();
    let notice = |w: &mut W| w.models.workspace.read_with(w.cx, |w, _| w.notices().into_iter().find(|n| n.key == "gsync"));
    let up = notice(&mut w).expect("the offer is up");
    assert_eq!(
        up.text,
        "NVIDIA's \"Luna\" profile holds luna.exe. Turn G-SYNC off in that profile? Turning it off affects every program in the \
         NVIDIA profile \"Luna\" (20 programs)."
    );
    assert_eq!(up.choices, [("turn-off", "Turn off"), ("not-now", "Not now"), ("never", "Don't ask again")]);
    assert!(!up.ok && !up.retry);
    // Not now: gone for this run, a second word from the host included.
    w.ws(|w, cx| w.choose("gsync", "not-now", cx));
    assert!(notice(&mut w).is_none());
    assert!(w.mailbox.event(crate::desktop::event::GSYNC_OFFER, offer.clone()));
    w.cx.run_until_parked();
    assert!(notice(&mut w).is_none(), "not asked again this run");
    // Don't ask again: kept by the host.
    w.ws(|w, _| w.gsync_later = false);
    assert!(notice(&mut w).is_some());
    w.ws(|w, cx| w.choose("gsync", "never", cx));
    assert!(notice(&mut w).is_none());
    assert_eq!(w.host.sends_of(panels_cmd::SET_WINDOW_PREFS).last().map(|a| a["prefs"]["gsyncAsk"].clone()), Some(json!(false)));
    let kept = w.models.workspace.read_with(w.cx, |w, _| w.prefs().clone());
    w.ws(|w, cx| w.take_prefs(Prefs { gsync_ask: true, ..kept }, cx));
    assert!(notice(&mut w).is_some(), "asked when preferences allow it");
    // Turn off: the host is asked for that profile; refused, why is said.
    w.host.fail(crate::desktop::cmd::GSYNC_TURN_OFF, Some("the NVIDIA driver asks for administrator rights"));
    w.ws(|w, cx| w.choose("gsync", "turn-off", cx));
    assert_eq!(w.host.calls_of(crate::desktop::cmd::GSYNC_TURN_OFF), [json!({ "profile": "Luna" })]);
    assert!(notice(&mut w).is_none());
    let hint = w.models.workspace.read_with(w.cx, |w, _| w.notices().into_iter().find(|n| n.key == "gpu")).expect("why is said");
    assert!(hint.text.contains("administrator rights") && hint.text.contains("Fixed Refresh"), "{}", hint.text);
    // Done: the notice goes and nothing else is said.
    w.host.fail(crate::desktop::cmd::GSYNC_TURN_OFF, None);
    w.ws(|w, cx| w.dismiss("gpu", cx));
    assert!(w.mailbox.event(crate::desktop::event::GSYNC_OFFER, offer));
    w.cx.run_until_parked();
    w.ws(|w, cx| w.choose("gsync", "turn-off", cx));
    assert!(w.models.workspace.read_with(w.cx, |w, _| w.notices().iter().all(|n| n.key != "gsync" && n.key != "gpu")));
}

/// The core's word on the worktrees Claude Code is removing shows as a
/// notice naming the chats, until it says none is. A word from a core since
/// replaced says nothing of now, and a core gone takes its notice along.
#[gpui::test]
fn the_worktrees_being_removed_show_until_done(cx: &mut TestAppContext) {
    let mut w = chats(cx, 1);
    let removing = |w: &mut W<'_>, mut rows: Value, up: u64| {
        crate::status::event::stamp(event::PTY_REMOVING, &mut rows, up);
        w.event(event::PTY_REMOVING, rows);
    };
    removing(&mut w, json!([{ "id": "c-gone", "name": "fix the build" }]), 1);
    let text = w.notice_of("removing").expect("shown");
    assert!(text.contains("\"fix the build\""), "{text}");
    removing(&mut w, json!([]), 1);
    assert_eq!(w.notice_of("removing"), None, "done");
    removing(&mut w, json!([{ "id": "c-gone", "name": null }]), 7);
    assert_eq!(w.notice_of("removing"), None, "another core's word");
    removing(&mut w, json!([{ "id": "c-gone", "name": null }]), 1);
    assert!(w.notice_of("removing").is_some_and(|t| t.contains("c-gone")), "named by its id where it has no name");
    w.core(down(2));
    assert_eq!(w.notice_of("removing"), None, "gone with its core");
}

/// A window that comes to a core while Claude Code removes a worktree (one
/// opened then, or one finding its core again) heard none of the core's
/// events before it: it asks the core as it comes up, and shows the notice
/// at once. An answer older than the core's word since it was asked is
/// dropped, and so is one from a core since replaced.
#[gpui::test]
fn a_window_coming_to_a_core_mid_removal_asks_what_it_removes(cx: &mut TestAppContext) {
    let removal = json!([{ "id": "c-gone", "name": "fix the build" }]);
    let asked = removal.clone();
    let mut w = open_as(cx, demo::kept(&demo::chats_state(1, true)), up(), json!([]), move |host| {
        host.answer(cmd::WORKTREE_REMOVALS, asked);
    });
    assert_eq!(w.host.calls_of(cmd::WORKTREE_REMOVALS).len(), 1, "asked as the core came up");
    let text = w.notice_of("removing").expect("shown from the answer, no event heard");
    assert!(text.contains("\"fix the build\""), "{text}");

    let up_at = |revision: u64| {
        serde_json::to_value(CoreState { state: LinkState::Up, core: Some(demo::core()), error: None, revision, ..Default::default() })
            .unwrap()
    };
    w.core(down(2));
    assert_eq!(w.notice_of("removing"), None, "gone with its core");
    w.host.defer(cmd::WORKTREE_REMOVALS);
    w.core(up_at(3));
    assert_eq!(w.host.calls_of(cmd::WORKTREE_REMOVALS).len(), 2, "asked again as it came back");
    let mut done = json!([]);
    crate::status::event::stamp(event::PTY_REMOVING, &mut done, 3);
    w.event(event::PTY_REMOVING, done);
    assert!(w.host.resolve(cmd::WORKTREE_REMOVALS, Ok(removal.clone())));
    w.cx.run_until_parked();
    assert_eq!(w.notice_of("removing"), None, "the answer is older than the core's word since");

    w.core(down(4));
    w.core(up_at(5));
    w.core(down(6));
    w.core(up_at(7));
    assert!(w.host.resolve(cmd::WORKTREE_REMOVALS, Ok(removal.clone())));
    w.cx.run_until_parked();
    assert_eq!(w.notice_of("removing"), None, "asked of a core since replaced");
    assert!(w.host.resolve(cmd::WORKTREE_REMOVALS, Ok(removal)));
    w.cx.run_until_parked();
    assert!(w.notice_of("removing").is_some(), "the core up now answered");
}

/// A board left for others comes back with a terminal built again once more
/// than `WARM` others were shown since: its reattach clears the viewport and
/// relies on the repaint nudge, whose row less must stand for its time.
#[gpui::test]
fn a_board_switched_back_to_nudges_its_rebuilt_terminal_for_the_whole_time(cx: &mut TestAppContext) {
    let mut state = demo::chats_state(1, true);
    let parser = state.find("c-parser").unwrap().clone();
    let folder = state.folders.iter().position(|f| f.chats.iter().any(|c| c.id == "c-parser")).unwrap();
    for i in 0..5 {
        let mut chat = parser.clone();
        (chat.id, chat.session_id) = (format!("c-x{i}"), Some(format!("s-x{i}")));
        state.folders[folder].chats.push(chat);
    }
    let mut w = open(cx, demo::kept(&state));
    let first = w.terminal_of("c-parser").unwrap();
    for (board, chats) in [(1, 0..4), (2, 4..5)] {
        w.ws(|w, cx| w.set_board(board, cx));
        w.ws(|w, cx| w.set_layout(chats.len(), cx));
        for (pane, i) in chats.enumerate() {
            w.ws(|w, cx| w.put(pane, format!("c-x{i}").as_str(), cx));
        }
    }
    assert!(w.terminal_of("c-parser").is_none(), "four others are out of sight: it was let go");

    w.host.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached_at("OLD SCREEN", 1, 100, ""));
    let sizes = |w: &W| {
        let sent = w.host.sends_of(cmd::RESIZE_SESSION).into_iter().filter(|a| a["id"] == "c-parser");
        sent.map(|a| a["rows"].as_u64().unwrap()).collect::<Vec<_>>()
    };
    let before = sizes(&w).len();
    w.ws(|w, cx| w.set_board(0, cx));
    let board = w.view.read_with(w.cx, |v, _| v.board.clone());
    let pane = board.read_with(w.cx, |b, _| b.terminal_of("c-parser")).unwrap();
    assert_ne!(pane.entity_id(), first, "built again");
    pane.read_with(w.cx, |p, _| p.parser().settle());
    w.cx.run_until_parked();
    let sent = sizes(&w)[before..].to_vec();
    let full = sent[0];
    assert_eq!(sent, [full, full - 1], "the row went back with the next frame, not after the nudge's 60 ms");
}

/// A chat sent to a pane: from its row's menu, and carried there with the
/// mouse (carry.rs). Selectors are recorded only in builds with debug
/// assertions.
#[cfg(debug_assertions)]
mod sent {
    use super::*;
    use gpui::{Modifiers, MouseButton, Pixels, Point, point, px};

    fn at(w: &mut W<'_>, selector: &'static str) -> Point<Pixels> {
        w.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).center()
    }

    fn drawn(w: &mut W<'_>, selector: &'static str) -> bool {
        w.cx.debug_bounds(selector).is_some()
    }

    fn click(w: &mut W<'_>, selector: &'static str) {
        let at = at(w, selector);
        w.cx.simulate_click(at, Modifiers::none());
        w.cx.run_until_parked();
    }

    fn row_menu(w: &mut W<'_>, row: &'static str) {
        let at = at(w, row);
        w.cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        w.cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        w.cx.run_until_parked();
    }

    fn press(w: &mut W<'_>, at: Point<Pixels>) {
        w.cx.simulate_mouse_move(at, None, Modifiers::none());
        w.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        w.cx.run_until_parked();
    }

    fn pull(w: &mut W<'_>, at: Point<Pixels>) {
        w.cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        w.cx.run_until_parked();
    }

    fn release(w: &mut W<'_>, at: Point<Pixels>) {
        w.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        w.cx.run_until_parked();
    }

    /// The pane marked as where the chat would land, by its place.
    fn landing(w: &mut W<'_>, pane: &'static str) -> bool {
        let pane = w.cx.debug_bounds(pane).unwrap();
        w.cx.debug_bounds("landing").is_some_and(|mark| pane.contains(&mark.center()))
    }

    #[gpui::test]
    fn the_row_menus_panes_put_swap_and_add(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        // Off the board: it takes the pane, whose chat stays listed.
        row_menu(&mut w, "row-c-notes");
        assert!(drawn(&mut w, "sidebar-menu-pane-2") && !drawn(&mut w, "sidebar-menu-pane-3"), "the panes there are");
        click(&mut w, "sidebar-menu-pane-2");
        assert!(!drawn(&mut w, "sidebar-menu"));
        assert_eq!(w.seats(), [s("c-parser"), s("c-notes")]);
        assert!(w.state().find("c-codex").is_some());
        assert_eq!(w.focused_terminal().as_deref(), Some("c-notes"), "with the keyboard");
        // On it: the two swap.
        row_menu(&mut w, "row-c-notes");
        click(&mut w, "sidebar-menu-pane-1");
        assert_eq!(w.seats(), [s("c-notes"), s("c-parser")]);
        // Its own pane does nothing, and the menu stays.
        row_menu(&mut w, "row-c-notes");
        click(&mut w, "sidebar-menu-pane-1");
        assert!(drawn(&mut w, "sidebar-menu"));
        assert_eq!(w.seats(), [s("c-notes"), s("c-parser")]);
        w.keys("escape");
        // "+" up to four.
        row_menu(&mut w, "row-c-codex");
        click(&mut w, "sidebar-menu-pane-add");
        assert_eq!(w.seats(), [s("c-notes"), s("c-parser"), s("c-codex")]);
        w.ws(|w, cx| w.set_layout(4, cx));
        row_menu(&mut w, "row-c-codex");
        assert!(drawn(&mut w, "sidebar-menu-pane-4") && !drawn(&mut w, "sidebar-menu-pane-add"));
    }

    #[gpui::test]
    fn the_row_menus_panes_say_what_they_do(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.ws(|w, cx| {
            w.state.auto_tile = false;
            w.unseat(1, cx);
        });
        let says = |w: &mut W<'_>, row: &'static str, button: &'static str| {
            row_menu(w, row);
            let over = at(w, button);
            w.cx.simulate_mouse_move(over, None, Modifiers::none());
            w.cx.executor().advance_clock(Duration::from_secs(1));
            w.cx.run_until_parked();
            assert!(drawn(w, "tip"), "{row} {button}");
            let said = crate::kit::tip::SHOWN_TIP.with(|lines| lines.borrow()[0].to_string());
            w.keys("escape");
            said
        };
        assert_eq!(says(&mut w, "row-c-parser", "sidebar-menu-pane-1"), "In pane 1 now");
        assert_eq!(says(&mut w, "row-c-parser", "sidebar-menu-pane-2"), "Move to pane 2");
        assert_eq!(says(&mut w, "row-c-notes", "sidebar-menu-pane-2"), "Put in pane 2");
        assert_eq!(says(&mut w, "row-c-notes", "sidebar-menu-pane-1"), "Put in pane 1. The chat there leaves the board and runs on");
        assert_eq!(says(&mut w, "row-c-notes", "sidebar-menu-pane-add"), "Add a pane and put the chat there");
        w.ws(|w, cx| w.put(1, "c-notes", cx));
        assert_eq!(says(&mut w, "row-c-notes", "sidebar-menu-pane-1"), "Swap with pane 1");
    }

    #[gpui::test]
    fn the_keyboard_goes_along_the_row_menus_panes(cx: &mut TestAppContext) {
        let mut w = chats(cx, 3);
        // c-parser, in pane 1: its buttons are 2, 3 and "+".
        sidebar_keys(&mut w, "f6 tab shift-f10 down down down down enter");
        assert_eq!(w.seats(), [s("c-codex"), s("c-parser"), s("c-notes")], "the first that does something");
        assert_eq!(w.focused_terminal().as_deref(), Some("c-parser"));
        // In pane 2 now: 1, 3, "+", and round again; Up and Down leave the row.
        sidebar_keys(&mut w, "f6 tab shift-f10 down down down down right right right right enter");
        assert_eq!(w.seats(), [s("c-codex"), s("c-notes"), s("c-parser")]);
        sidebar_keys(&mut w, "f6 tab shift-f10 up up left enter");
        assert_eq!(w.state().layout(), 4, "Left from the first is the last, \"+\"");
        assert_eq!(w.state().pane_of("c-parser"), Some(2));
        sidebar_keys(&mut w, "f6 tab shift-f10 down down down down down enter");
        assert!(drawn(&mut w, "delete"), "one step down leaves the row for Delete");
    }

    #[gpui::test]
    fn a_row_carried_to_a_pane_is_seated_there(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let (row, pane) = (at(&mut w, "row-c-notes"), at(&mut w, "pane-2"));
        press(&mut w, row);
        pull(&mut w, row + point(px(2.), px(0.)));
        assert!(!drawn(&mut w, "landing"));
        pull(&mut w, pane);
        assert!(landing(&mut w, "pane-2"));
        let other = at(&mut w, "pane-1");
        pull(&mut w, other);
        assert!(landing(&mut w, "pane-1"), "marked while over it");
        pull(&mut w, pane);
        release(&mut w, pane);
        assert!(!drawn(&mut w, "landing"));
        assert_eq!(w.seats(), [s("c-parser"), s("c-notes")]);
        assert_eq!(w.state().peek, None, "no click of the row's");
        assert_eq!(w.focused_terminal().as_deref(), Some("c-notes"));
        // One on the board swaps; a press, one move's worth and the release.
        let row = at(&mut w, "row-c-notes");
        press(&mut w, row);
        release(&mut w, other);
        assert_eq!(w.seats(), [s("c-notes"), s("c-parser")]);
        // Its own pane is no place to land.
        let row = at(&mut w, "row-c-notes");
        press(&mut w, row);
        pull(&mut w, other);
        assert!(!drawn(&mut w, "landing"));
        release(&mut w, other);
        assert_eq!((w.seats(), w.state().peek), (vec![s("c-notes"), s("c-parser")], None));
    }

    #[gpui::test]
    fn a_title_bar_carried_to_another_pane_swaps_the_two(cx: &mut TestAppContext) {
        let mut w = chats(cx, 3);
        let (bar, to) = (at(&mut w, "pane-1-name"), at(&mut w, "pane-3"));
        press(&mut w, bar);
        pull(&mut w, to);
        assert!(landing(&mut w, "pane-3"));
        release(&mut w, to);
        assert_eq!(w.seats(), [s("c-notes"), s("c-codex"), s("c-parser")]);
        // Into an empty pane it moves.
        w.ws(|w, cx| {
            w.state.auto_tile = false;
            w.unseat(1, cx);
        });
        let (bar, to) = (at(&mut w, "pane-1-name"), at(&mut w, "pane-2"));
        press(&mut w, bar);
        pull(&mut w, to);
        release(&mut w, to);
        assert_eq!(w.seats(), [None, s("c-notes"), s("c-parser")]);
        // A button on the bar is not a handle.
        let (menu, to) = (at(&mut w, "pane-2-menu"), at(&mut w, "pane-3"));
        press(&mut w, menu);
        pull(&mut w, to);
        assert!(!drawn(&mut w, "landing"));
        release(&mut w, to);
        assert_eq!(w.seats(), [None, s("c-notes"), s("c-parser")]);
    }

    /// A press that does not move is what it was: the row's click, a button,
    /// a rename; and one after a carry too.
    #[gpui::test]
    fn a_press_that_does_not_move_stays_a_click(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let (row, off) = (at(&mut w, "row-c-notes"), at(&mut w, "sidebar-pin"));
        press(&mut w, row);
        pull(&mut w, off);
        release(&mut w, off);
        assert_eq!(w.state().peek, None);
        press(&mut w, row);
        pull(&mut w, row + point(px(1.), px(1.)));
        release(&mut w, row + point(px(1.), px(1.)));
        assert_eq!(w.state().peek, Some(Peek::Chat("c-notes".into())));
        w.keys("escape");
        click(&mut w, "row-rename-c-parser");
        assert!(drawn(&mut w, "rename-input"));
        // The name being typed takes the mouse for its text.
        let (input, pane) = (at(&mut w, "rename-input"), at(&mut w, "pane-2"));
        press(&mut w, input);
        pull(&mut w, pane);
        assert!(!drawn(&mut w, "landing"));
        release(&mut w, pane);
        assert_eq!(w.seats(), [s("c-parser"), s("c-codex")]);
    }

    /// Esc, a release where no pane is, a button up the window did not hear
    /// of, another board: nothing changes, and the keyboard is where it was.
    #[gpui::test]
    fn a_carry_called_off_changes_nothing(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.focus("c-parser");
        let (row, pane, off) = (at(&mut w, "row-c-notes"), at(&mut w, "pane-2"), at(&mut w, "status-power"));
        let same = |w: &mut W<'_>, why: &str| {
            assert!(!drawn(w, "landing"), "{why}");
            assert_eq!((w.seats(), w.state().peek), (vec![s("c-parser"), s("c-codex")], None), "{why}");
            assert_eq!(w.focused_terminal().as_deref(), Some("c-parser"), "{why}");
        };
        press(&mut w, row);
        pull(&mut w, pane);
        w.keys("escape");
        same(&mut w, "Esc");
        pull(&mut w, pane);
        assert!(!drawn(&mut w, "landing"), "off until the next press");
        // Let go over the row it came from: no click of it.
        release(&mut w, row);
        same(&mut w, "the release after Esc");
        assert!(w.typed("c-parser").is_empty(), "the Esc is not the CLI's");
        w.keys("escape");
        assert_eq!(w.typed("c-parser"), ["\u{1b}"], "the next one is");

        press(&mut w, row);
        pull(&mut w, pane);
        pull(&mut w, off);
        release(&mut w, off);
        same(&mut w, "let go off the board");

        press(&mut w, row);
        pull(&mut w, pane);
        w.cx.simulate_mouse_move(pane, None, Modifiers::none());
        w.cx.run_until_parked();
        same(&mut w, "a release not heard of");
        release(&mut w, pane);
        same(&mut w, "nor made up for");

        press(&mut w, row);
        pull(&mut w, pane);
        w.ws(|w, cx| w.set_layout(3, cx));
        assert!(!drawn(&mut w, "landing"), "another layout");
        let before = w.seats();
        release(&mut w, pane);
        assert_eq!(w.seats(), before);
    }

    #[gpui::test]
    fn a_dialog_coming_up_calls_a_carry_off(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let (row, pane) = (at(&mut w, "row-c-notes"), at(&mut w, "pane-2"));
        press(&mut w, row);
        pull(&mut w, pane);
        assert!(drawn(&mut w, "landing"));
        w.keys("ctrl-n");
        assert!(w.cx.update(|_, cx| crate::dialogs::showing(cx)));
        assert!(!drawn(&mut w, "landing"));
        release(&mut w, pane);
        assert_eq!(w.seats(), [s("c-parser"), s("c-codex")]);
    }

    /// The keyboard stays the dialog's, not what had it before the press.
    #[gpui::test]
    fn a_dialog_that_calls_a_carry_off_keeps_the_keyboard(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.focus("c-parser");
        let (row, pane) = (at(&mut w, "row-c-notes"), at(&mut w, "pane-2"));
        press(&mut w, row);
        pull(&mut w, pane);
        w.keys("ctrl-n");
        assert!(w.cx.update(|_, cx| crate::dialogs::showing(cx)));
        assert_eq!(w.focused_terminal(), None);
        release(&mut w, pane);
        assert_eq!(w.focused_terminal(), None);
    }

    /// A panel open at the release, with no frame drawn since: the panes of
    /// the last one are not asked.
    #[gpui::test]
    fn a_panel_opened_since_the_last_frame_takes_no_drop(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let (row, pane) = (at(&mut w, "row-c-notes"), at(&mut w, "pane-2"));
        press(&mut w, row);
        pull(&mut w, pane);
        assert!(landing(&mut w, "pane-2"));
        let panels = w.view.read_with(w.cx, |v, _| v.panels.clone());
        w.cx.update(|window, cx| {
            panels.update(cx, |l, cx| l.open(crate::panels::Panel::Settings, window, cx));
            let up = gpui::MouseUpEvent { button: MouseButton::Left, position: pane, modifiers: Modifiers::none(), click_count: 1 };
            window.dispatch_event(gpui::PlatformInput::MouseUp(up), cx);
        });
        w.cx.run_until_parked();
        assert!(panels.read_with(w.cx, |l, _| l.shown().is_some()));
        assert_eq!(w.seats(), [s("c-parser"), s("c-codex")]);
    }

    /// A press not moved yet when a dialog comes up is no carry after it.
    #[gpui::test]
    fn a_dialog_drops_a_press_that_has_not_moved(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let (row, pane) = (at(&mut w, "row-c-notes"), at(&mut w, "pane-2"));
        press(&mut w, row);
        w.keys("ctrl-n");
        assert!(w.cx.update(|_, cx| crate::dialogs::showing(cx)));
        w.keys("escape");
        assert!(!w.cx.update(|_, cx| crate::dialogs::showing(cx)));
        pull(&mut w, pane);
        assert!(!drawn(&mut w, "landing"));
        release(&mut w, pane);
        assert_eq!((w.seats(), w.state().peek), (vec![s("c-parser"), s("c-codex")], None));
    }

    /// The window left with the button down: the release that may still come
    /// puts nothing anywhere and clicks nothing, moved or not.
    #[gpui::test]
    fn a_window_left_calls_a_carry_off(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.cx.update(|window, _| window.activate_window());
        w.cx.run_until_parked();
        let (row, pane) = (at(&mut w, "row-c-notes"), at(&mut w, "pane-2"));
        press(&mut w, row);
        pull(&mut w, pane);
        assert!(landing(&mut w, "pane-2"));
        w.cx.deactivate_window();
        w.cx.run_until_parked();
        assert!(!drawn(&mut w, "landing"));
        release(&mut w, pane);
        assert_eq!((w.seats(), w.state().peek), (vec![s("c-parser"), s("c-codex")], None));

        w.cx.update(|window, _| window.activate_window());
        w.cx.run_until_parked();
        press(&mut w, row);
        w.cx.deactivate_window();
        w.cx.run_until_parked();
        release(&mut w, row);
        assert_eq!(w.state().peek, None, "no click either");

        w.cx.update(|window, _| window.activate_window());
        w.cx.run_until_parked();
        click(&mut w, "row-c-notes");
        assert_eq!(w.state().peek, Some(Peek::Chat("c-notes".into())), "the next press is one of its own");
    }

    /// An ended chat off the board starts anew where it is sent, as a click
    /// on its row does; one on the board only changes places.
    #[gpui::test]
    fn an_ended_chat_sent_to_a_pane_starts_anew_as_its_row_does(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        let first = w.terminal_of("c-codex").unwrap();
        assert!(w.mailbox.event(event::PTY_EXIT, json!({ "id": "c-codex", "code": 0, "generation": 1 })));
        w.cx.run_until_parked();
        w.ws(|w, cx| w.send(0, "c-codex".into(), cx));
        assert_eq!(w.seats(), [s("c-codex"), s("c-parser")]);
        assert_eq!(w.terminal_of("c-codex"), Some(first), "it still says it exited");
        w.ws(|w, cx| w.send(0, "c-notes".into(), cx));
        w.ws(|w, cx| w.send(0, "c-codex".into(), cx));
        assert_eq!(w.seats(), [s("c-codex"), s("c-parser")]);
        assert_ne!(w.terminal_of("c-codex"), Some(first));
    }

    /// A CLI that asks for every motion of the mouse hears none of a carry
    /// over its terminal, nor its release; it does before and after.
    #[gpui::test]
    fn the_terminal_under_a_carry_gets_nothing_of_it(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        assert!(w.host.output("c-codex", b"\x1b[?1003h\x1b[?1006h"));
        w.settle("c-codex");
        let (row, pane) = (at(&mut w, "row-c-notes"), at(&mut w, "pane-2"));
        let step = |n: f32| pane + point(px(30. * n), px(0.));
        w.cx.simulate_mouse_move(step(0.), None, Modifiers::none());
        w.cx.run_until_parked();
        let before = w.typed("c-codex").len();
        assert!(before > 0, "it does ask");
        press(&mut w, row);
        for n in [0., 1., 2.] {
            pull(&mut w, step(n));
        }
        w.keys("escape");
        pull(&mut w, step(1.));
        release(&mut w, step(1.));
        assert_eq!(w.typed("c-codex").len(), before);
        w.cx.simulate_mouse_move(step(3.), None, Modifiers::none());
        w.cx.run_until_parked();
        assert!(w.typed("c-codex").len() > before);
    }

    /// The list open over the board stands before the pane under it, and
    /// goes back as the chat is taken out onto the board.
    #[gpui::test]
    fn a_row_is_carried_out_of_a_sidebar_open_over_the_board(cx: &mut TestAppContext) {
        let mut w = open(cx, demo::kept(&demo::chats_state(2, false)));
        let pin = at(&mut w, "sidebar-pin");
        w.cx.simulate_mouse_move(pin, None, Modifiers::none());
        w.cx.run_until_parked();
        let row = at(&mut w, "row-c-notes");
        assert!(w.cx.debug_bounds("pane-1").unwrap().contains(&row), "the list covers pane 1");
        press(&mut w, row);
        pull(&mut w, row + point(px(10.), px(0.)));
        assert!(!drawn(&mut w, "landing"));
        let pane = at(&mut w, "pane-2");
        pull(&mut w, pane);
        assert!(landing(&mut w, "pane-2"));
        assert_eq!(w.cx.debug_bounds("sidebar-frame").unwrap().size.width, px(26.));
        pull(&mut w, row);
        assert!(landing(&mut w, "pane-1"), "the pane is in reach where the list was");
        release(&mut w, row);
        assert_eq!(w.seats(), [s("c-notes"), s("c-codex")]);
    }

    /// The peek stands before the board: nothing lands under it, and its own
    /// title bar carries nothing.
    #[gpui::test]
    fn nothing_is_carried_from_or_under_the_peek(cx: &mut TestAppContext) {
        let mut w = chats(cx, 2);
        w.ws(|w, cx| w.show_chat("c-codex", cx));
        let (row, pane, bar) = (at(&mut w, "row-c-notes"), at(&mut w, "pane-1"), at(&mut w, "peek-name"));
        for from in [row, bar] {
            press(&mut w, from);
            pull(&mut w, pane);
            assert!(!drawn(&mut w, "landing"));
            release(&mut w, pane);
            assert_eq!((w.seats(), w.state().peek), (vec![s("c-parser"), s("c-codex")], Some(Peek::Pane(1))));
        }
    }

    /// A chat of an environment goes as one of This PC does, and the same ID
    /// on This PC stays where it is.
    #[gpui::test]
    fn an_environments_chat_goes_to_a_pane_the_same_way(cx: &mut TestAppContext) {
        use crate::state::Place;
        const ROW: &str = "env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-row-c-parser";
        let mut w = chats(cx, 2);
        w.cx.simulate_resize(gpui::size(px(1280.), px(1000.)));
        let (guest, _) = attach_catalog(&mut w, &demo::chats_state(1, true), up());
        let place = Place::new(&guest.host.binding().target, "c-parser");
        w.ws(|w, cx| {
            w.clear_board(cx);
            w.set_layout(2, cx);
            w.put(0, "c-parser", cx);
        });
        let (row, pane) = (at(&mut w, ROW), at(&mut w, "pane-2"));
        press(&mut w, row);
        pull(&mut w, pane);
        release(&mut w, pane);
        assert_eq!((w.state().seat(0).cloned(), w.state().seat(1).cloned()), (Some("c-parser".into()), Some(place.clone())));
        row_menu(&mut w, ROW);
        click(&mut w, "sidebar-menu-pane-1");
        assert_eq!((w.state().seat(0).cloned(), w.state().seat(1).cloned()), (Some(place), Some("c-parser".into())));
    }
}
