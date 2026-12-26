//! The pane on GPUI's test platform, over a fake host: every way into the
//! session (keys, Ctrl+C both ways, AltGr, paste with bracketed paste off and
//! on and in order with the keys around it, files pasted and dropped, a
//! bitmap, the mouse, the wheel, the IME, the size and a size refused), the
//! replies to the program's queries, the start and the reattach, the exit and
//! the refused input, the wait for the core and a core replaced under it,
//! output past the pane's bound and synchronized updates left open. Driven through gpui's own dispatch and the input
//! handler the element registers; asserts what the host was sent and what
//! the grid shows. Output goes through the real seam: the fake host hands it
//! to the pane's sink, which its parser thread parses; the test waits for the
//! parse (`settle`) before it lets the window's thread run, so the wake from
//! that thread is always there to take (gpui's test scheduler is told to
//! expect a thread of the pane's own: `allow_parking`).

use super::paste::{Provider, Quoting, quote};
use super::{CodexDefaults, Phase, SessionSpec, TermPane, choice, retry_approval};
use crate::demo::{self, FakeHost};
use crate::desktop::Clip;
use crate::dto::{CoreState, LinkState, ThemePref};
use crate::host::{Host, Mailbox, cmd, event, mailbox};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use gpui::{
    Bounds, ElementInputHandler, Entity, ExternalPaths, FileDropEvent, Focusable, InputHandler, KeyDownEvent, Keystroke, Modifiers,
    MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size,
};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

struct Pane<'a> {
    host: Arc<FakeHost>,
    mailbox: Mailbox,
    view: Entity<TermPane>,
    cx: &'a mut VisualTestContext,
    /// Writes taken so far (`take`).
    seen: usize,
    revision: u64,
}

fn spec(provider: Provider) -> SessionSpec {
    let start = match provider {
        Provider::Claude => cmd::ENSURE_CLAUDE_SESSION,
        Provider::Codex => cmd::ENSURE_CODEX_SESSION,
    };
    let folder = if cfg!(windows) { "C:/work" } else { "/work" };
    SessionSpec { id: "s1".into(), provider, start, args: json!({ "id": "s1", "folder": folder }) }
}

fn link(state: LinkState, revision: u64) -> Value {
    serde_json::to_value(CoreState { state, core: (state == LinkState::Up).then(demo::core), error: None, revision, ..Default::default() })
        .unwrap()
}

/// `up`, a core of `pid`.
fn up_as(pid: u32, revision: u64) -> Value {
    let core = crate::dto::Core { pid, ..demo::core() };
    serde_json::to_value(CoreState { state: LinkState::Up, core: Some(core), error: None, revision, ..Default::default() }).unwrap()
}

/// A pane on a session of `provider`, the core first answered as `first`,
/// the start answered with `attached`.
fn open_with(cx: &mut TestAppContext, provider: Provider, first: LinkState, attached: Value) -> Pane<'_> {
    open_on(cx, FakeHost::new(), provider, first, attached)
}

fn models_on(
    cx: &mut TestAppContext,
    host: &Arc<FakeHost>,
    provider: Provider,
    first: LinkState,
    attached: Value,
) -> (Mailbox, crate::Models) {
    cx.executor().allow_parking();
    host.answer(cmd::CORE_STATE, link(first, 1));
    host.answer(spec(provider).start, attached);
    let mut state = demo::term_state();
    if host.session_paths().is_guest() {
        state.folders[0].path = "/home/agent/projects/parser".into();
    }
    let chat = &mut state.folders[0].chats[0];
    chat.id = "s1".into();
    chat.provider = provider;
    state.put(0, "s1");
    host.answer(cmd::WINDOW_STATE, demo::kept(&state));
    let (mailbox, inbox) = mailbox();
    (mailbox, cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx)))
}

fn open_on(cx: &mut TestAppContext, host: Arc<FakeHost>, provider: Provider, first: LinkState, attached: Value) -> Pane<'_> {
    let (mailbox, pane_models) = models_on(cx, &host, provider, first, attached);
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let pane = TermPane::new(pane_models, spec(provider), window, cx);
        pane.focus(window, cx);
        pane
    });
    cx.run_until_parked();
    Pane { host, mailbox, view, cx, seen: 0, revision: 1 }
}

fn open(cx: &mut TestAppContext) -> Pane<'_> {
    open_with(cx, Provider::Claude, LinkState::Up, demo::attached("", 1))
}

mod osc_copy {
    use super::*;

    const OFFER: &[u8] = b"\x1b]52;c;c2VsZWN0aW9u\x07";

    fn guest(cx: &mut TestAppContext, provider: Provider) -> Pane<'_> {
        let host = FakeHost::new();
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        host.reconnect(1);
        let mut p = open_on(cx, host, provider, LinkState::Up, demo::attached("", 1));
        p.cx.update(|window, _| window.activate_window());
        p.settle();
        p
    }

    fn select_for_cli(p: &mut Pane<'_>) {
        p.output(b"\x1b[?1002h\x1b[?1006h");
        let (from, to) = (p.at(0.0, 0.0), p.at(4.0, 0.0));
        let none = Modifiers::none();
        p.cx.simulate_mouse_down(from, MouseButton::Left, none);
        p.cx.simulate_mouse_move(to, MouseButton::Left, none);
        p.cx.simulate_mouse_up(to, MouseButton::Left, none);
    }

    #[gpui::test]
    fn osc_copy_requires_a_local_copy_gesture_and_cannot_answer_a_query(cx: &mut TestAppContext) {
        use crate::host::Host as _;

        let mut p = guest(cx, Provider::Claude);
        p.output(OFFER);
        p.host.send(cmd::WRITE_SESSION, json!({"id": "s1", "generation": 1, "data": "\x03"})).unwrap();
        p.output(OFFER);
        assert_eq!(p.take(), "\x03");
        assert!(p.clipboard_text().is_none(), "input routed by the core does not grant clipboard access");
        p.cx.simulate_input("type");
        p.clipboard(Clip::Text("paste".into()));
        p.cx.simulate_keystrokes("ctrl-v enter");
        p.output(OFFER);
        assert_eq!(p.take(), "typepaste\r");
        assert!(p.clipboard_text().is_none());
        p.cx.simulate_keystrokes("ctrl-c");
        p.output(OFFER);
        assert_eq!(p.take(), "\x03");
        assert!(p.clipboard_text().is_none(), "an interrupt cannot open a grant");
        select_for_cli(&mut p);
        p.take();
        p.cx.simulate_keystrokes("ctrl-c");
        p.output(b"\x1b]52;c;?\x07");
        assert_eq!(p.take(), "\x03");
        p.output(OFFER);
        assert!(p.clipboard_text().is_none());
        select_for_cli(&mut p);
        p.cx.simulate_keystrokes("ctrl-c");
        p.output(OFFER);
        assert_eq!(p.clipboard_text().as_deref(), Some("selection"));
        assert_eq!(
            p.view.read_with(p.cx, |view, _| view.copy_said().map(str::to_owned)).as_deref(),
            Some("Copied 9 characters, 1 line · selection")
        );
        p.output(OFFER);
        assert_eq!(p.host.desktop.written.lock().unwrap().len(), 1);
    }

    #[gpui::test]
    fn osc_copy_only_the_first_offer_in_the_codex_gesture_window_can_win(cx: &mut TestAppContext) {
        let mut p = guest(cx, Provider::Codex);
        p.cx.simulate_keystrokes("ctrl-o");
        assert_eq!(p.take(), "\x0f");
        p.output(OFFER);
        assert!(p.clipboard_text().is_none());
        select_for_cli(&mut p);
        p.cx.simulate_input("type");
        p.cx.simulate_keystrokes("ctrl-o");
        p.output(OFFER);
        assert!(p.clipboard_text().is_none(), "intervening input invalidates the remembered selection");
        select_for_cli(&mut p);
        p.cx.simulate_keystrokes("ctrl-o");
        // PTY bytes have no producer identity. A tool can win the single
        // write while a genuine gesture is outstanding.
        p.output(b"tool output\x1b]52;c;Zm9yZ2Vk\x1b\\");
        p.output(OFFER);
        assert_eq!(*p.host.desktop.written.lock().unwrap(), ["forged"]);
    }

    /// Ctrl+C is the interrupt too, pressed often and with no wish to copy:
    /// it opens a grant only straight after a selection made in this pane,
    /// and only once. It reaches the CLI every time.
    #[gpui::test]
    fn osc_copy_ctrl_c_grants_once_and_only_straight_after_a_selection(cx: &mut TestAppContext) {
        for provider in [Provider::Claude, Provider::Codex] {
            let mut p = guest(cx, provider);
            let copies = |p: &mut Pane<'_>| p.host.desktop.written.lock().unwrap().len();
            let press = |p: &mut Pane<'_>, why: &str, granted: bool| {
                let before = copies(p);
                p.take();
                p.cx.simulate_keystrokes("ctrl-c");
                assert_eq!(p.take(), "\x03", "{why}: the CLI gets the key");
                p.output(OFFER);
                assert_eq!(copies(p) - before, usize::from(granted), "{why}");
            };
            press(&mut p, "nothing selected", false);

            select_for_cli(&mut p);
            // The release's own grant runs out unused, as with copy on
            // select off.
            p.output(b"\x1b]52;c;?\x07");
            press(&mut p, "after a drag", true);
            press(&mut p, "a second press", false);

            select_for_cli(&mut p);
            p.output(b"\x1b]52;c;?\x07");
            p.cx.simulate_input("x");
            press(&mut p, "typed since", false);

            select_for_cli(&mut p);
            p.output(b"\x1b]52;c;?\x07");
            let elsewhere = p.at(2.0, 1.0);
            p.cx.simulate_click(elsewhere, Modifiers::none());
            press(&mut p, "clicked since", false);

            // Under mode 1003, as both CLIs ask, a pointer moved with no
            // button is reported too, and takes nothing back.
            select_for_cli(&mut p);
            p.output(b"\x1b[?1003h\x1b]52;c;?\x07");
            p.take();
            for col in [6.0, 5.0, 3.0] {
                let aside = p.at(col, 2.0);
                p.cx.simulate_mouse_move(aside, None, Modifiers::none());
            }
            assert!(!p.take().is_empty(), "the CLI hears of the motion");
            press(&mut p, "pointer moved since", true);
            let aside = p.at(6.0, 2.0);
            p.cx.simulate_mouse_move(aside, None, Modifiers::none());
            press(&mut p, "moved and pressed again", false);

            // Nor does it grant anything of its own.
            let elsewhere = p.at(2.0, 1.0);
            p.cx.simulate_click(elsewhere, Modifiers::none());
            p.cx.simulate_mouse_move(aside, None, Modifiers::none());
            press(&mut p, "motion with no drag before it", false);

            // A button held since somewhere else is another gesture.
            select_for_cli(&mut p);
            p.output(b"\x1b[?1003h\x1b]52;c;?\x07");
            p.cx.simulate_mouse_move(aside, MouseButton::Left, Modifiers::none());
            press(&mut p, "a drag from elsewhere passed over", false);

            // The same under mode 1002, where the CLI is not told of it: no
            // button is held as far as this pane knows.
            select_for_cli(&mut p);
            p.output(b"\x1b]52;c;?\x07");
            p.take();
            p.cx.simulate_mouse_move(aside, MouseButton::Left, Modifiers::none());
            assert_eq!(p.take(), "", "the CLI hears nothing of it");
            press(&mut p, "a drag from elsewhere passed over, mode 1002", false);

            select_for_cli(&mut p);
            p.output(b"\x1b]52;c;?\x07");
            p.scroll(1.0, Modifiers::none());
            press(&mut p, "the wheel turned since", false);

            // Another pane had the keyboard in between.
            select_for_cli(&mut p);
            p.output(b"\x1b]52;c;?\x07");
            p.cx.update(|window, cx| window.blur(cx));
            p.settle();
            let view = p.view.clone();
            p.cx.update(|window, cx| window.focus(&view.read(cx).focus_handle(cx), cx));
            p.settle();
            press(&mut p, "the keyboard was elsewhere", false);

            // The CLI's answer comes at once or not at all.
            select_for_cli(&mut p);
            p.output(b"\x1b]52;c;?\x07");
            p.cx.simulate_mouse_move(aside, None, Modifiers::none());
            p.cx.simulate_keystrokes("ctrl-c");
            let before = copies(&mut p);
            std::thread::sleep(std::time::Duration::from_millis(300));
            p.output(OFFER);
            assert_eq!(copies(&mut p), before, "too late");

            // A key held down repeats: only its first press was one.
            select_for_cli(&mut p);
            p.output(b"\x1b]52;c;?\x07");
            let before = copies(&mut p);
            p.cx.simulate_event(KeyDownEvent {
                keystroke: Keystroke::parse("ctrl-c").unwrap(),
                is_held: true,
                prefer_character_input: false,
            });
            p.output(OFFER);
            assert_eq!(copies(&mut p), before, "a repeat");
        }
    }

    #[gpui::test]
    fn osc_copy_arms_on_a_cli_drag_release_and_preserves_shift_copy(cx: &mut TestAppContext) {
        let mut p = guest(cx, Provider::Claude);
        p.output(b"\x1b[?1002h\x1b[?1006hhello world");
        let (from, to) = (p.at(-0.3, 0.0), p.at(4.3, 0.0));
        let none = Modifiers::none();
        p.cx.simulate_mouse_down(from, MouseButton::Left, none);
        p.cx.simulate_mouse_up(from, MouseButton::Left, none);
        p.output(OFFER);
        assert!(p.clipboard_text().is_none());
        p.cx.simulate_mouse_down(from, MouseButton::Left, none);
        p.cx.simulate_mouse_up(to, MouseButton::Left, none);
        p.output(OFFER);
        assert!(p.clipboard_text().is_none(), "press and release alone are not a reported drag");
        p.cx.simulate_mouse_down(from, MouseButton::Left, none);
        p.cx.simulate_mouse_move(to, MouseButton::Left, none);
        p.output(OFFER);
        assert!(p.clipboard_text().is_none());
        p.cx.simulate_mouse_up(to, MouseButton::Left, none);
        p.output(OFFER);
        assert_eq!(p.clipboard_text().as_deref(), Some("selection"));
        let shift = Modifiers::shift();
        p.cx.simulate_mouse_down(from, MouseButton::Left, shift);
        p.cx.simulate_mouse_move(to, MouseButton::Left, shift);
        p.cx.simulate_mouse_up(to, MouseButton::Left, shift);
        p.output(OFFER);
        assert_eq!(p.host.desktop.written.lock().unwrap().len(), 1);
        p.cx.simulate_keystrokes("ctrl-c");
        assert_eq!(p.clipboard_text().as_deref(), Some("hello"));
    }

    #[gpui::test]
    fn osc_copy_double_click_requires_cli_mouse_reporting(cx: &mut TestAppContext) {
        let mut p = guest(cx, Provider::Claude);
        p.output(b"hello world");
        let position = p.at(2.0, 0.0);
        for reporting in [false, true] {
            if reporting {
                p.output(b"\x1b[?1002h\x1b[?1006h");
            }
            p.cx.simulate_event(gpui::MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::none(),
                click_count: 2,
                first_mouse: false,
            });
            p.cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
            p.output(OFFER);
            assert_eq!(p.clipboard_text().as_deref(), reporting.then_some("selection"));
        }
    }

    #[gpui::test]
    fn osc_copy_is_revoked_on_focus_loss_before_receipt_or_publication(cx: &mut TestAppContext) {
        let mut p = guest(cx, Provider::Claude);
        select_for_cli(&mut p);
        p.cx.deactivate_window();
        p.output(OFFER);
        assert!(p.clipboard_text().is_none());
        p.cx.update(|window, _| window.activate_window());
        p.settle();
        p.output(OFFER);
        assert!(p.clipboard_text().is_none(), "activation alone grants nothing");

        select_for_cli(&mut p);
        let host = p.host.clone();
        p.cx.update(|window, cx| {
            host.output("s1", OFFER);
            window.blur(cx);
        });
        p.settle();
        p.output(OFFER);
        assert!(p.clipboard_text().is_none());

        let view = p.view.clone();
        p.cx.update(|window, cx| window.focus(&view.read(cx).focus_handle(cx), cx));
        p.settle();
        // The pane can approve the launch and lose focus before the
        // clipboard worker asks for publication.
        let now = std::time::Instant::now();
        let mut input = super::super::osc_copy::CopyInput::default();
        input.arm(now);
        let (permit, text) = input.receive(OFFER, now).unwrap();
        p.cx.update(|window, cx| {
            view.update(cx, |pane, cx| {
                assert!(pane.can_osc_copy(window, cx));
                pane.copy_from_guest(permit, text, window, cx);
            });
            window.blur(cx);
        });
        p.settle();
        assert!(p.clipboard_text().is_none());
    }

    #[gpui::test]
    fn osc_copy_ignores_this_pc_and_guest_backlogs(cx: &mut TestAppContext) {
        {
            let mut p = open(cx);
            p.cx.update(|window, _| window.activate_window());
            select_for_cli(&mut p);
            p.cx.simulate_keystrokes("ctrl-c");
            p.output(OFFER);
            assert!(p.clipboard_text().is_none());
        }
        let mut p = guest(cx, Provider::Claude);
        select_for_cli(&mut p);
        p.reattach(demo::attached_at(std::str::from_utf8(OFFER).unwrap(), 1, OFFER.len() as u64, ""));
        assert!(p.clipboard_text().is_none());
        p.output(OFFER);
        assert!(p.clipboard_text().is_none(), "reattach revoked the old grant");
    }
}

mod attachments {
    use super::*;
    use crate::guest_attachment::{CHUNK, COMMAND, Item, UNUSABLE_PASTED, short_ids, short_paths};

    fn guest(cx: &mut TestAppContext) -> Pane<'_> {
        let host = FakeHost::new();
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        host.reconnect(1);
        host.defer(COMMAND);
        open_on(cx, host, Provider::Claude, LinkState::Up, demo::attached("", 1))
    }

    impl Pane<'_> {
        fn paste_picture(&mut self, size: usize) {
            self.clipboard(Clip::Png(vec![0; size]));
            self.cx.simulate_keystrokes("ctrl-v");
            self.cx.run_until_parked();
        }

        fn attachment_notice(&mut self) -> Option<String> {
            self.view.read_with(self.cx, |pane, _| pane.attachment.as_ref().map(super::super::attachment::Status::message))
        }

        fn attachment_ops(&self) -> Vec<String> {
            self.host.calls_of(COMMAND).into_iter().map(|args| args["op"].as_str().unwrap().into()).collect()
        }

        fn attachment_reply(&mut self, value: Value) {
            assert!(self.host.resolve(COMMAND, Ok(value)));
            self.cx.run_until_parked();
        }

        fn ticket(&self) -> String {
            self.host.calls_of(COMMAND).into_iter().rev().find(|call| call["op"] == "begin_short").unwrap()["ticket"]
                .as_str()
                .unwrap()
                .into()
        }

        fn begin_reply(&mut self) {
            self.attachment_reply(json!({"ticket": self.ticket()}));
        }

        fn photo_paths(&self, size: u64) -> Value {
            let ticket = self.ticket();
            let folder = short_ids(&ticket).next().unwrap();
            json!({"paths": short_paths(folder, &[Item { name: "image.png".into(), size }])})
        }

        fn upload_one_byte(&mut self) {
            self.paste_picture(1);
            assert_eq!(self.attachment_ops(), ["begin_short"]);
            self.begin_reply();
            assert_eq!(self.attachment_ops(), ["begin_short", "chunk"]);
            self.attachment_reply(Value::Null);
            assert_eq!(self.attachment_ops(), ["begin_short", "chunk", "publish"]);
        }
    }

    #[gpui::test]
    fn guest_attachment_shows_an_unusable_pasted_folder_before_sending_bytes(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        p.paste_picture(1);
        assert!(p.host.resolve(COMMAND, Err(UNUSABLE_PASTED.into())));
        p.cx.run_until_parked();
        assert_eq!(p.attachment_ops(), ["begin_short", "cancel"]);
        assert_eq!(p.attachment_notice().as_deref(), Some(UNUSABLE_PASTED));
        assert!(p.take().is_empty());
    }

    #[gpui::test]
    fn guest_attachment_progress_refuses_a_second_action_and_allows_text(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        p.output(b"\x1b[?2004h");
        p.paste_picture(2 * CHUNK);
        let begin = &p.host.calls_of(COMMAND)[0];
        assert_eq!(begin["chat"], "s1");
        assert_eq!(begin["generation"], 1);
        assert_eq!(begin["files"], json!([{"name":"image.png","size":2 * CHUNK}]));
        p.begin_reply();
        p.attachment_reply(Value::Null);
        assert!(p.attachment_notice().unwrap().contains("50%"));
        p.paste_picture(1);
        assert!(p.attachment_notice().unwrap().contains("already in progress"));
        p.view.update(p.cx, |pane, cx| pane.paste_paths(&[PathBuf::from("a drop")], cx));
        assert!(p.attachment_notice().unwrap().contains("already in progress"));
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "chunk"]);
        p.clipboard(Clip::Text("typing stays live".into()));
        p.cx.simulate_keystrokes("ctrl-v");
        p.cx.run_until_parked();
        assert_eq!(p.take(), "\x1b[200~typing stays live\x1b[201~");
        p.attachment_reply(Value::Null);
        p.cx.simulate_keystrokes("enter");
        assert!(p.take().is_empty(), "Enter waits for publication");
        let published = p.photo_paths(2 * CHUNK as u64);
        p.attachment_reply(published.clone());
        let keys = p.take_all();
        assert_eq!(keys[0]["generation"], 1);
        let path = published["paths"][0].as_str().unwrap();
        assert_eq!(keys[0]["data"], format!("\x1b[200~{path}\x1b[201~ "));
        assert_eq!(keys[1]["data"], "\r");
        assert!(p.attachment_notice().is_none());
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn guest_attachment_cancel_closes_before_a_late_answer(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        p.upload_one_byte();
        let cancel = p.cx.debug_bounds("term-attachment-action").unwrap().center();
        p.cx.simulate_click(cancel, Modifiers::none());
        p.cx.run_until_parked();
        assert!(p.attachment_notice().is_none());
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "publish", "cancel"]);
        p.attachment_reply(p.photo_paths(1));
        assert!(p.attachment_notice().is_none());
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "publish", "cancel"]);
        p.attachment_reply(Value::Null);
    }

    #[gpui::test]
    fn guest_attachment_cancels_an_unanswered_begin(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        p.paste_picture(1);
        p.view.update(p.cx, |pane, _| pane.cancel_attachment("user"));
        p.cx.executor().advance_clock(std::time::Duration::from_secs(1));
        p.cx.run_until_parked();
        assert!(p.attachment_notice().is_none());
        assert_eq!(p.attachment_ops(), ["begin_short", "cancel"]);
        assert_eq!(p.host.calls_of(COMMAND)[1]["ticket"], p.ticket());
    }

    #[gpui::test]
    fn guest_attachment_revokes_a_begin_that_times_out(cx: &mut TestAppContext) {
        use crate::guest_attachment::BEGIN_WAIT;

        let mut p = guest(cx);
        p.paste_picture(1);
        assert_eq!(p.attachment_ops(), ["begin_short"]);
        assert_eq!(p.host.calls_of(COMMAND)[0]["remaining_ms"].as_u64(), Some(BEGIN_WAIT.as_millis() as u64));
        p.cx.executor().advance_clock(BEGIN_WAIT);
        p.cx.run_until_parked();
        assert_eq!(p.attachment_ops(), ["begin_short", "cancel"]);
        assert_eq!(p.host.calls_of(COMMAND)[1]["ticket"], p.ticket());
        assert!(p.take().is_empty());
    }

    #[gpui::test]
    fn guest_attachment_cancels_on_generation_change_and_leaving_the_board(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        p.upload_one_byte();
        p.reattach(demo::attached("", 2));
        assert_eq!(p.phase(), Phase::Live(2));
        assert!(p.attachment_notice().is_none());
        p.attachment_reply(p.photo_paths(1));
        p.attachment_reply(Value::Null); // Cancel
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "publish", "cancel"]);

        p.paste_picture(1);
        p.begin_reply();
        p.view.update(p.cx, |pane, cx| pane.set_shown(false, cx));
        p.cx.run_until_parked();
        assert!(p.attachment_notice().is_none());
        p.attachment_reply(Value::Null); // Chunk
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "publish", "cancel", "begin_short", "chunk", "cancel"]);
        p.view.update(p.cx, |pane, cx| pane.set_shown(true, cx));
        assert_eq!(p.attachment_notice().as_deref(), Some("Attachment canceled because the chat left the board."));
        assert!(
            p.host
                .desktop
                .notices
                .lock()
                .unwrap()
                .iter()
                .any(|notice| notice.title.contains("Attachment canceled because the chat left the board."))
        );
    }

    #[gpui::test]
    fn guest_attachment_never_follows_a_reconnect(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        p.upload_one_byte();
        p.host.disconnect();
        p.core(LinkState::Down);
        p.host.reconnect(3);
        p.core(LinkState::Up);
        p.attachment_reply(p.photo_paths(1));
        assert!(p.attachment_notice().is_none());
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "publish"]);
    }

    #[gpui::test]
    fn guest_attachment_clipboard_lock_outlives_timeout_and_repeat_does_not_read(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        *p.host.desktop.reads.lock().unwrap() = Some(Vec::new());
        let keystroke = Keystroke::parse("ctrl-v").unwrap();
        p.cx.simulate_event(KeyDownEvent { keystroke, is_held: true, prefer_character_input: false });
        assert!(p.host.desktop.reads.lock().unwrap().as_ref().unwrap().is_empty());
        p.cx.simulate_keystrokes("ctrl-v");
        let original = p.host.desktop.reads.lock().unwrap().as_mut().unwrap().pop().unwrap();
        p.cx.executor().advance_clock(super::super::CLIPBOARD_WAIT);
        p.cx.run_until_parked();

        p.cx.simulate_keystrokes("ctrl-v");
        let other = p.host.desktop.reads.lock().unwrap().as_mut().unwrap().pop().unwrap();
        other.send(Clip::Png(vec![0])).unwrap();
        p.cx.run_until_parked();
        assert!(p.attachment_notice().unwrap().contains("already in progress"));
        assert!(p.attachment_ops().is_empty());

        p.cx.simulate_keystrokes("ctrl-v");
        let text = p.host.desktop.reads.lock().unwrap().as_mut().unwrap().pop().unwrap();
        text.send(Clip::Text("text still works".into())).unwrap();
        p.cx.run_until_parked();
        assert_eq!(p.take(), "text still works");
        original.send(Clip::Png(vec![0])).unwrap();
        p.cx.run_until_parked();
        p.host.desktop.reads.lock().unwrap().take();
        p.paste_picture(1);
        assert_eq!(p.attachment_ops(), ["begin_short"]);
    }

    #[gpui::test]
    fn guest_attachment_survives_replaying_the_same_generation(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        p.upload_one_byte();
        p.host.defer(cmd::ENSURE_CLAUDE_SESSION);
        p.view.update(p.cx, |pane, cx| pane.start(cx));
        let published = p.photo_paths(1);
        p.attachment_reply(published.clone());
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "publish"]);
        assert!(p.attachment_notice().is_some());
        assert!(p.host.resolve(cmd::ENSURE_CLAUDE_SESSION, Ok(demo::attached("", 1))));
        p.cx.run_until_parked();
        p.cx.executor().advance_clock(std::time::Duration::from_secs(1));
        p.cx.run_until_parked();
        assert!(p.take().contains(published["paths"][0].as_str().unwrap()));
        assert!(p.attachment_notice().is_none());
    }

    #[gpui::test]
    fn guest_attachment_and_queued_text_survive_focus_loss(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        p.upload_one_byte();
        *p.host.desktop.reads.lock().unwrap() = Some(Vec::new());
        p.cx.simulate_keystrokes("ctrl-v x");
        let elsewhere = p.cx.update(|window, cx| {
            let handle = cx.focus_handle();
            window.focus(&handle, cx);
            handle
        });
        p.cx.run_until_parked();
        let text = p.host.desktop.reads.lock().unwrap().take().unwrap().pop().unwrap();
        text.send(Clip::Text("queued".into())).unwrap();
        p.cx.run_until_parked();
        assert!(p.take().is_empty());
        p.attachment_reply(p.photo_paths(1));
        assert!(p.take().ends_with("queuedx"));
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "publish"]);
        drop(elsewhere);
    }

    #[gpui::test]
    fn guest_attachment_refuses_a_forged_path(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        p.upload_one_byte();
        p.attachment_reply(json!({"paths":[format!("/home/agent/.luna/attachments/other/{}/1-image.png", p.ticket())]}));
        assert!(p.attachment_notice().unwrap().contains("could not receive"));
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "publish", "cancel"]);
        assert!(p.take().is_empty());
    }

    #[gpui::test]
    fn guest_attachment_refuses_a_file_that_grows_after_open(cx: &mut TestAppContext) {
        let mut p = guest(cx);
        let fixture = tempfile::tempdir().unwrap();
        let file = fixture.path().join("selected.txt");
        std::fs::write(&file, b"first").unwrap();
        p.clipboard(Clip::Files(vec![file.clone()]));
        p.cx.simulate_keystrokes("ctrl-v");
        p.cx.run_until_parked();
        assert_eq!(p.host.calls_of(COMMAND)[0]["files"], json!([{"name":"selected.txt","size":5}]));
        std::fs::write(file, b"first and longer").unwrap();
        p.begin_reply();
        assert_eq!(p.host.calls_of(COMMAND)[1]["data"], "Zmlyc3Q=");
        p.attachment_reply(Value::Null);
        assert_eq!(p.attachment_ops(), ["begin_short", "chunk", "cancel"]);
        assert!(p.attachment_notice().unwrap().contains("changed while Luna was reading"));
    }
}

#[gpui::test]
fn terminal_file_links_read_only_on_a_completed_modified_click(cx: &mut TestAppContext) {
    let mut p = open(cx);
    let file = if cfg!(windows) { "C:/work/notes.txt" } else { "/work/notes.txt" };
    let path: PathBuf = std::path::Path::new(file).components().collect();
    let url = if cfg!(windows) { "file:///C:/work/notes.txt" } else { "file:///work/notes.txt" };
    p.host.defer(cmd::READ_TEXT_FILE);
    let viewer = p.view.read_with(p.cx, |view, _| view.models.viewer.clone());
    // Luna runs Claude Code's full-screen renderer on the alternate screen.
    p.output(format!("\x1b[?1049h\x1b]8;;{url}\x07notes\x1b]8;;\x07\r\n").as_bytes());
    let position = p.at(2., 0.);
    let modifier = link_modifier();
    p.cx.simulate_event(gpui::MouseMoveEvent { position, modifiers: Modifiers::none(), pressed_button: None });
    assert!(p.host.calls_of(cmd::READ_TEXT_FILE).is_empty());
    p.cx.simulate_event(gpui::ModifiersChangedEvent { modifiers: modifier, ..Default::default() });
    assert!(p.host.calls_of(cmd::READ_TEXT_FILE).is_empty());
    p.cx.run_until_parked();
    assert!(p.host.calls_of(cmd::READ_TEXT_FILE).is_empty());
    p.cx.simulate_mouse_down(position, MouseButton::Left, modifier);
    assert!(viewer.read_with(p.cx, |viewer, _| viewer.opened().is_none()));
    let away = p.at(8., 0.);
    p.cx.simulate_mouse_up(away, MouseButton::Left, modifier);
    assert!(viewer.read_with(p.cx, |viewer, _| viewer.opened().is_none()));
    assert!(p.host.calls_of(cmd::READ_TEXT_FILE).is_empty());
    p.cx.simulate_mouse_down(position, MouseButton::Left, modifier);
    p.cx.simulate_mouse_up(position, MouseButton::Left, modifier);
    assert_eq!(p.host.calls_of(cmd::READ_TEXT_FILE), vec![json!({"path": path})]);
    assert!(p.host.resolve(cmd::READ_TEXT_FILE, Ok(json!({"text": "notes"}))));
    p.cx.run_until_parked();
    viewer.read_with(p.cx, |viewer, _| assert_eq!(viewer.opened(), Some((path.to_str().unwrap(), None, None))));
    assert!(p.host.calls_of("open_file").is_empty());

    let reads = p.host.calls_of(cmd::READ_TEXT_FILE).len();
    p.output(format!("{file}:77\r\n").as_bytes());
    let missing = p.at(3., 1.);
    p.cx.simulate_event(gpui::MouseMoveEvent { position: missing, modifiers: modifier, pressed_button: None });
    p.cx.run_until_parked();
    assert_eq!(p.host.calls_of(cmd::READ_TEXT_FILE).len(), reads);
    p.cx.simulate_mouse_down(missing, MouseButton::Left, modifier);
    p.cx.simulate_mouse_up(missing, MouseButton::Left, modifier);
    assert_eq!(p.host.calls_of(cmd::READ_TEXT_FILE).len(), reads + 1);
    assert!(p.host.resolve(cmd::READ_TEXT_FILE, Err("file does not exist".into())));
    p.cx.run_until_parked();
    viewer.read_with(p.cx, |viewer, _| assert_eq!(viewer.opened(), Some((path.to_str().unwrap(), Some(77), Some("file does not exist")))));
}

#[gpui::test]
fn a_guest_panes_file_links_are_read_by_the_guest(cx: &mut TestAppContext) {
    let host = FakeHost::new();
    host.session_paths_as(crate::SessionPaths::GuestLinux(1));
    host.reconnect(1);
    let mut p = open_on(cx, host, Provider::Codex, LinkState::Up, demo::attached("", 1));
    p.cx.update(|_, cx| p.view.update(cx, |pane, _| pane.link_start_folder = "/home/agent/projects/parser".into()));
    p.host.answer(cmd::READ_GUEST_TEXT_FILE, json!({"text": "notes"}));
    p.output(b"src/main.rs:7\r\n\x1b]8;;file:///home/agent/a%20b.txt\x07notes\x1b]8;;\x07\r\n");
    let modifiers = link_modifier();
    for (row, path) in [(0., "/home/agent/projects/parser/src/main.rs"), (1., "/home/agent/a b.txt")] {
        let position = p.at(2., row);
        let target = p.view.read_with(p.cx, |view, _| view.file_at(position, modifiers).unwrap());
        assert_eq!(target.path, path);
        p.cx.simulate_event(gpui::MouseMoveEvent { position, modifiers, pressed_button: None });
        p.cx.run_until_parked();
        assert!(crate::selector::clips::hitbox("terminal-link-target").is_some(), "the target is shown");
        p.cx.simulate_mouse_down(position, MouseButton::Left, modifiers);
        p.cx.simulate_mouse_up(position, MouseButton::Left, modifiers);
        p.cx.run_until_parked();
        assert_eq!(p.host.calls_of(cmd::READ_GUEST_TEXT_FILE).last(), Some(&json!({ "path": path })));
    }
    assert!(p.host.calls_of(cmd::READ_TEXT_FILE).is_empty());
}

/// The strip follows the link under a resting pointer though the text and its
/// style stay the same, and a click opens what the strip shows.
#[gpui::test]
fn the_link_strip_follows_a_target_that_changes_under_the_same_text(cx: &mut TestAppContext) {
    let root = if cfg!(windows) { "C:/work" } else { "/work" };
    let slash = if cfg!(windows) { "/" } else { "" };
    let linked = |name: &str| format!("\x1b[H\x1b]8;;file://{slash}{root}/{name}\x07notes\x1b]8;;\x07");
    let mut p = open(cx);
    let modifiers = link_modifier();
    p.host.answer(cmd::READ_TEXT_FILE, json!({"text": "notes"}));
    p.output(linked("a.txt").as_bytes());
    let position = p.at(2., 0.);
    p.cx.simulate_event(gpui::MouseMoveEvent { position, modifiers, pressed_button: None });
    p.cx.run_until_parked();
    let strip = |p: &mut Pane<'_>| p.view.read_with(p.cx, |v, _| v.drawn.borrow().link.clone());
    // Another target, the link taken off, and one put on again.
    for (output, file) in [(linked("b.txt"), Some("b.txt")), ("\x1b[Hnotes".to_owned(), None), (linked("c.txt"), Some("c.txt"))] {
        p.output(output.as_bytes());
        let shown = strip(&mut p);
        assert_eq!(shown.is_some(), file.is_some(), "{file:?}: {shown:?}");
        let before = p.host.calls_of(cmd::READ_TEXT_FILE).len();
        p.cx.simulate_mouse_down(position, MouseButton::Left, modifiers);
        p.cx.simulate_mouse_up(position, MouseButton::Left, modifiers);
        p.cx.run_until_parked();
        let opened = p.host.calls_of(cmd::READ_TEXT_FILE).split_off(before);
        let Some(file) = file else {
            assert!(opened.is_empty(), "{opened:?}");
            continue;
        };
        let path: PathBuf = std::path::Path::new(&format!("{root}/{file}")).components().collect();
        assert_eq!(opened, vec![json!({ "path": path })]);
        assert!(shown.unwrap().ends_with(file));
    }
}

fn link_modifier() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers { platform: true, ..Modifiers::none() }
    } else {
        Modifiers { control: true, ..Modifiers::none() }
    }
}

#[gpui::test]
fn terminal_file_links_resolve_relative_paths_against_the_start_folder(cx: &mut TestAppContext) {
    let mut p = open(cx);
    // The active pane has already captured its start folder.
    let view = p.view.clone();
    p.cx.update(|_, cx| view.update(cx, |pane, _| pane.spec.args["folder"] = json!("/elsewhere")));
    p.output(b"reference.txt:25:7\r\n");
    p.host.answer(cmd::READ_TEXT_FILE, json!({"text": "line"}));
    let modifiers = link_modifier();
    let position = p.at(3., 0.);
    let spec = spec(Provider::Claude);
    let root = std::path::Path::new(spec.args["folder"].as_str().unwrap());
    let expected: PathBuf = root.join("reference.txt").components().collect();
    let target = p.view.read_with(p.cx, |view, _| view.file_at(position, modifiers).unwrap());
    assert_eq!(target.path, expected.to_str().unwrap());
    assert_eq!(target.line, Some(25));
    p.cx.simulate_mouse_down(position, MouseButton::Left, modifiers);
    p.cx.simulate_mouse_up(position, MouseButton::Left, modifiers);
    p.cx.run_until_parked();
    assert_eq!(p.host.calls_of(cmd::READ_TEXT_FILE), vec![json!({ "path": expected })]);
}

#[gpui::test]
fn terminal_file_links_wrap_and_scroll_the_full_target_in_a_narrow_pane(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.cx.simulate_resize(size(px(150.), px(130.)));
    let base = if cfg!(windows) { "file:///C:/work" } else { "file:///work" };
    let name = "long".repeat(35);
    p.output(format!("\x1b]8;;{base}/{name}%E2%80%AE.txt\x07label\x1b]8;;\x07").as_bytes());
    let position = p.at(2., 0.);
    let modifiers = link_modifier();
    p.cx.simulate_event(gpui::MouseMoveEvent { position, modifiers, pressed_button: None });
    p.cx.run_until_parked();
    let strip = crate::selector::clips::hitbox("terminal-link-target").expect("target preview painted").bounds;
    let clip = crate::selector::clips::of("terminal-link-target").unwrap();
    assert!(strip.left() >= clip.left() && strip.right() <= clip.right());
    assert!(strip.top() >= clip.top() && strip.bottom() <= clip.bottom());
    let (shown, shape) =
        p.view.read_with(p.cx, |view, _| (view.file_at(position, modifiers).unwrap().preview_text(), view.geom().link_preview_size(0)));
    assert!(shown.contains(&name) && shown.ends_with(r"\u{202e}.txt"));
    let (cols, rows) = shape;
    assert!(shown.len() > cols * rows);
    let first = super::element::link_preview_lines(&shown, shape, 0).collect::<String>();
    assert_eq!(first, shown[..cols * rows]);
    p.cx.simulate_event(ScrollEvent { position, delta: ScrollDelta::Lines(point(0., -500.)), modifiers, ..Default::default() });
    p.cx.run_until_parked();
    let offset = p.view.read_with(p.cx, |view, _| view.link_preview_offset(&view.file_at(position, modifiers).unwrap()));
    assert_eq!(offset, shown.len().div_ceil(cols) - rows);
    let last = super::element::link_preview_lines(&shown, shape, offset).collect::<String>();
    assert_eq!(last, shown[offset * cols..]);
    assert!(p.host.calls_of(cmd::READ_TEXT_FILE).is_empty());
}

impl Pane<'_> {
    /// The session prints `bytes`; the pane has parsed and drawn them after.
    fn output(&mut self, bytes: &[u8]) {
        self.host.output("s1", bytes);
        self.settle();
    }

    fn settle(&mut self) {
        self.view.read_with(self.cx, |p, _| p.parser().settle());
        self.cx.run_until_parked();
    }

    /// Everything written to the session since the last take, joined.
    fn take(&mut self) -> String {
        self.take_all().into_iter().map(|a| a["data"].as_str().unwrap().to_owned()).collect()
    }

    /// The writes since the last take, as sent.
    fn take_all(&mut self) -> Vec<Value> {
        let all = self.host.sends_of(cmd::WRITE_SESSION);
        let new = all[self.seen..].to_vec();
        self.seen = all.len();
        new
    }

    fn resizes(&self) -> Vec<Value> {
        self.host.sends_of(cmd::RESIZE_SESSION)
    }

    fn mode(&mut self) -> TermMode {
        self.view.read_with(self.cx, |p, _| *p.parser().term.lock().mode())
    }

    /// The screen's text, row by row, trailing blanks dropped.
    fn screen(&mut self) -> Vec<String> {
        self.view.read_with(self.cx, |p, _| {
            let term = p.parser().term.lock();
            let grid = term.grid();
            (0..grid.screen_lines())
                .map(|r| (0..grid.columns()).map(|c| grid[Line(r as i32)][Column(c)].c).collect::<String>().trim_end().to_owned())
                .collect()
        })
    }

    fn shows(&mut self, text: &str) -> bool {
        self.screen().iter().any(|l| l.contains(text))
    }

    fn history(&mut self) -> Vec<String> {
        self.view.read_with(self.cx, |p, _| {
            let term = p.parser().term.lock();
            let grid = term.grid();
            (-(grid.history_size() as i32)..0)
                .map(|r| (0..grid.columns()).map(|c| grid[Line(r)][Column(c)].c).collect::<String>().trim_end().to_owned())
                .collect()
        })
    }

    /// Attached again, its repaint nudge (`NUDGE`) over too.
    fn reattach(&mut self, attached: Value) {
        self.attach(attached);
        self.wait(super::NUDGE);
    }

    fn wait(&mut self, time: std::time::Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    fn attach(&mut self, attached: Value) {
        self.view.update(self.cx, |pane, cx| {
            self.host.answer(pane.spec.start, attached);
            pane.start(cx);
        });
        self.cx.run_until_parked();
        self.settle();
    }

    fn phase(&mut self) -> Phase {
        self.view.read_with(self.cx, |p, _| p.phase())
    }

    fn tell(&mut self, name: &str, payload: Value) {
        assert!(self.mailbox.event(name, payload));
        self.cx.run_until_parked();
    }

    fn core(&mut self, state: LinkState) {
        self.revision += 1;
        let revision = self.revision;
        self.tell(event::CORE_STATE, link(state, revision));
    }

    /// The middle of cell (col, row), in the window.
    fn at(&mut self, col: f32, row: f32) -> gpui::Point<gpui::Pixels> {
        let g = self.view.read_with(self.cx, |p, _| p.geom());
        point(g.origin.x + g.cell_w * (col + 0.5), g.origin.y + g.line_h * (row + 0.5))
    }

    /// What the host's clipboard holds from now on.
    fn clipboard(&mut self, clip: Clip) {
        *self.host.desktop.clip.lock().unwrap() = clip;
    }

    /// The text last copied to the host's clipboard.
    fn clipboard_text(&mut self) -> Option<String> {
        self.host.desktop.written.lock().unwrap().last().cloned()
    }

    fn display_offset(&mut self) -> usize {
        self.view.read_with(self.cx, |p, _| p.parser().term.lock().grid().display_offset())
    }

    fn renders(&mut self) -> usize {
        self.cx.run_until_parked();
        self.view.read_with(self.cx, |v, _| v.renders)
    }

    fn scroll(&mut self, lines: f32, modifiers: Modifiers) {
        let position = self.at(2.0, 2.0);
        self.cx.simulate_event(ScrollEvent { position, delta: ScrollDelta::Lines(point(0., lines)), modifiers, ..Default::default() });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn keys_with_modifiers_and_cursor_modes(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.cx.simulate_keystrokes("up enter tab shift-tab backspace escape f5 ctrl-left alt-b");
    assert_eq!(p.take(), "\x1b[A\r\t\x1b[Z\x7f\x1b\x1b[15~\x1b[1;5D\x1bb");
    // Alt+Left as the page sends it: a word left.
    p.cx.simulate_keystrokes("alt-left");
    assert_eq!(p.take(), if cfg!(target_os = "macos") { "\x1bb" } else { "\x1b[1;5D" });

    // DECCKM on: cursor keys switch to SS3, modified ones stay CSI.
    p.output(b"\x1b[?1h");
    p.cx.simulate_keystrokes("up home shift-up");
    assert_eq!(p.take(), "\x1bOA\x1bOH\x1b[1;2A");
    p.output(b"\x1b[?1l");
    p.cx.simulate_keystrokes("down");
    assert_eq!(p.take(), "\x1b[B");

    // Printable keys go through the input handler as text.
    p.cx.simulate_keystrokes("a shift-b 1");
    assert_eq!(p.take(), "aB1");
}

fn guest_undo(cx: &mut TestAppContext, provider: Provider) {
    let host = FakeHost::new();
    host.session_paths_as(crate::SessionPaths::GuestLinux(1));
    host.reconnect(1);
    let p = open_on(cx, host, provider, LinkState::Up, demo::attached("", 1));
    p.cx.simulate_keystrokes("ctrl-z ctrl-shift-z ctrl-alt-z");
    let writes = p.host.sends_of(cmd::WRITE_SESSION);
    assert_eq!(writes, vec![json!({"id": "s1", "data": "", "undo": true}); 2]);
}

#[gpui::test]
fn ctrl_z_requests_claude_undo_in_a_linux_guest(cx: &mut TestAppContext) {
    guest_undo(cx, Provider::Claude);
}

#[gpui::test]
fn ctrl_z_requests_codex_undo_in_a_linux_guest(cx: &mut TestAppContext) {
    guest_undo(cx, Provider::Codex);
}

#[gpui::test]
fn ctrl_z_on_this_pc_follows_its_terminal_system(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.cx.simulate_keystrokes("ctrl-z ctrl-shift-z");
    assert_eq!(p.take(), if cfg!(windows) { "\x1a\x1a" } else { "" });
    let writes = p.host.sends_of(cmd::WRITE_SESSION);
    assert_eq!(writes.len(), 2);
    assert!(writes.iter().all(|w| w["undo"].as_bool().unwrap_or(false) == cfg!(unix)));
}

#[gpui::test]
fn ctrl_c_copies_a_selection_and_interrupts_without_one(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.cx.simulate_keystrokes("ctrl-c");
    assert_eq!(p.take(), "\x03", "nothing selected: ^C");

    p.output(b"hello world\r\n");
    // From the left half of the first cell to the right half of the fifth.
    let (from, to) = (p.at(-0.3, 0.0), p.at(4.0, 0.0));
    p.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    p.cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    p.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    p.cx.simulate_keystrokes("ctrl-c");
    assert_eq!(p.take(), "", "a selection is copied, not sent");
    assert_eq!(p.clipboard_text().as_deref(), Some("hello"));
    // And cleared: the next Ctrl+C interrupts again.
    p.cx.simulate_keystrokes("ctrl-c");
    assert_eq!(p.take(), "\x03");
}

/// Shift+drag over a screen the CLI draws copies its rows, one the terminal
/// wrapped too, says so and names the way to copy a line whole, by what the
/// chat was started with; Shift+drag within one row says nothing.
#[gpui::test]
fn shift_drag_over_a_cli_screen_copies_rows_and_says_so(cx: &mut TestAppContext) {
    let shift = Modifiers::shift();
    let copy = |p: &mut Pane<'_>, to: (f32, f32)| {
        let (from, to) = (p.at(-0.3, 0.0), p.at(to.0, to.1));
        p.cx.simulate_mouse_down(from, MouseButton::Left, shift);
        p.cx.simulate_mouse_move(to, MouseButton::Left, shift);
        p.cx.simulate_mouse_up(to, MouseButton::Left, shift);
        p.cx.simulate_keystrokes("ctrl-c");
        p.cx.run_until_parked();
        let said = p.view.read_with(p.cx, |view, _| view.copy_said().map(str::to_owned));
        (p.clipboard_text().unwrap(), said)
    };
    let with_key = "Copied 2 rows as drawn. In Claude Code and Codex, drag without Shift, then Ctrl+C, to copy a wrapped line whole.";
    let without = "Copied 2 rows as drawn. In Claude Code and Codex, drag without Shift to copy a wrapped line whole.";
    let either = "Copied 2 rows as drawn. In Claude Code and Codex, drag without Shift, then Ctrl+C if nothing was copied, to copy a wrapped line whole.";
    let started = |value: &str| {
        let applied = json!([{"key": "copy-on-select", "group": "runtime", "value": value, "why": ""}]);
        json!({"children": [], "constraints": [], "launch": {"command": "", "applied": applied}})
    };
    let draw = |p: &mut Pane<'_>| {
        let full = "x".repeat(p.view.read_with(p.cx, |p, _| p.parser().term.lock().columns()));
        p.output(format!("\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[1;1H{full}tail").as_bytes());
        format!("{full}\ntail")
    };
    // A Codex chat keeps what it was started with, whatever the setting is now.
    let mut p = open_with(cx, Provider::Codex, LinkState::Up, demo::attached("", 1));
    let rows = draw(&mut p);
    for (value, today, said) in [("Off", "on", with_key), ("On", "off", without), ("[redacted]", "on", either)] {
        p.host.answer(cmd::SESSION_PROPERTIES, started(value));
        p.host.answer(crate::panels::cmd::COPY_ON_SELECT, json!(today));
        assert_eq!(copy(&mut p, (3.0, 1.0)), (rows.clone(), Some(said.into())), "Codex: {value}, now {today}");
    }

    let mut p = open(cx);
    let rows = draw(&mut p);
    assert_eq!(copy(&mut p, (3.0, 0.0)), ("xxxx".into(), None));
    for (value, today, said) in [
        ("Off", "off", with_key),
        ("On", "on", without),
        ("Off", "on", either),
        ("On", "off", either),
        ("Off", "account", either),
        ("Not written into the account", "off", either),
    ] {
        p.host.answer(cmd::SESSION_PROPERTIES, started(value));
        p.host.answer(crate::panels::cmd::COPY_ON_SELECT, json!(today));
        assert_eq!(copy(&mut p, (3.0, 1.0)), (rows.clone(), Some(said.into())), "Claude: {value}, now {today}");
    }
    p.host.answer(cmd::SESSION_PROPERTIES, json!({"children": [], "constraints": [], "launch": {"command": "", "applied": []}}));
    assert_eq!(copy(&mut p, (3.0, 1.0)), (rows.clone(), Some(either.into())), "as the account has it");
    p.host.fail(cmd::SESSION_PROPERTIES, Some("the core is away"));
    assert_eq!(copy(&mut p, (3.0, 1.0)), (rows, Some(either.into())), "not known");
    assert_eq!(p.take(), "", "neither the drag nor the copy reaches the CLI");

    // A triple-click keeps its line end.
    let line = p.at(1.0, 1.0);
    p.cx.simulate_event(gpui::MouseDownEvent {
        position: line,
        modifiers: shift,
        button: MouseButton::Left,
        click_count: 3,
        first_mouse: false,
    });
    p.cx.simulate_mouse_up(line, MouseButton::Left, shift);
    p.cx.simulate_keystrokes("ctrl-shift-c");
    assert!(p.clipboard_text().unwrap().ends_with("tail\n"));
}

#[gpui::test]
fn selection_by_drag_word_and_line_and_copy(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"alpha beta gamma\r\nsecond line\r\n");
    let none = Modifiers::none();
    let word = p.at(7.0, 0.0);
    p.cx.simulate_event(gpui::MouseDownEvent {
        position: word,
        modifiers: none,
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    p.cx.simulate_mouse_up(word, MouseButton::Left, none);
    p.cx.simulate_keystrokes("ctrl-shift-c");
    assert_eq!(p.clipboard_text().as_deref(), Some("beta"));
    assert!(p.view.read_with(p.cx, |p, _| p.selection().is_none()), "cleared, so the next Ctrl+C is the CLI's");
    let line = p.at(1.0, 1.0);
    p.cx.simulate_event(gpui::MouseDownEvent {
        position: line,
        modifiers: none,
        button: MouseButton::Left,
        click_count: 3,
        first_mouse: false,
    });
    p.cx.simulate_mouse_up(line, MouseButton::Left, none);
    p.cx.simulate_keystrokes("ctrl-insert");
    assert_eq!(p.clipboard_text().as_deref(), Some("second line\n"));
    assert_eq!(p.take(), "", "copying sends nothing");
    // A click alone selects nothing.
    p.cx.simulate_click(word, none);
    p.cx.simulate_keystrokes("ctrl-c");
    assert_eq!(p.take(), "\x03");
}

#[cfg(luna_test)]
#[gpui::test]
fn probe_signin_reports_dropped_input(cx: &mut TestAppContext) {
    let p = open(cx);
    p.host.refuse(cmd::WRITE_SESSION, 1);
    p.view.update(p.cx, |pane, cx| {
        assert_eq!(pane.probe_reply("fixture", cx), "dropped");
        assert_eq!(pane.probe_reply("fixture", cx), "entered");
        pane.io.set_typing(false);
        assert_eq!(pane.probe_reply("fixture", cx), "dropped");
    });
}

#[gpui::test]
fn paste_is_bracketed_when_the_program_asks(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.clipboard(Clip::Text("echo hi\x1b[201~\nrm -rf x\x03\r\n".into()));
    // Mode 2004 off: line ends as CR, and no control character but those:
    // an ESC would type keys of its own, a ^C would interrupt.
    p.cx.simulate_keystrokes("ctrl-v");
    assert_eq!(p.take(), "echo hi[201~\rrm -rf x\r");
    // On: framed, every ESC and ETX removed, so the paste cannot end early.
    p.output(b"\x1b[?2004h");
    for keys in ["ctrl-v", "ctrl-shift-v", "shift-insert"] {
        p.cx.simulate_keystrokes(keys);
        assert_eq!(p.take(), "\x1b[200~echo hi[201~\rrm -rf x\r\x1b[201~", "{keys}");
    }
}

#[gpui::test]
fn files_pasted_or_dropped_are_typed_as_quoted_paths(cx: &mut TestAppContext) {
    let mut p = open(cx);
    let (a, b) = if cfg!(windows) { (r"C:\shots\a b.png", r"C:\notes.txt") } else { ("/shots/a b.png", "/notes.txt") };
    let paths = vec![PathBuf::from(a), PathBuf::from(b)];
    let typed = format!("{} {}", quote(&paths[0], Quoting::HERE).unwrap(), quote(&paths[1], Quoting::HERE).unwrap());
    p.clipboard(Clip::Files(paths.clone()));
    p.cx.simulate_keystrokes("ctrl-v");
    assert_eq!(p.take(), typed);
    // Dropped from outside the window, with the program taking pastes framed.
    p.output(b"\x1b[?2004h");
    let at = p.at(3.0, 3.0);
    // After a key press, as a person would drop one after typing.
    p.cx.simulate_keystrokes("x");
    assert_eq!(p.take(), "x");
    p.cx.simulate_event(FileDropEvent::Entered { position: at, paths: ExternalPaths(paths.clone().into()) });
    p.cx.simulate_event(FileDropEvent::Submit { position: at });
    p.cx.run_until_parked();
    assert_eq!(p.take(), format!("\x1b[200~{typed}\x1b[201~"));
    // Dragged over it and away out of the window: nothing, then or later.
    p.cx.simulate_event(FileDropEvent::Entered { position: at, paths: ExternalPaths(paths.into()) });
    p.cx.simulate_event(FileDropEvent::Exited);
    p.cx.simulate_click(at, Modifiers::none());
    assert_eq!(p.take(), "");
}

/// An image, or no text and no file at all (a bitmap in a format the window
/// does not know), presses the CLI's own image key, as the page does: the
/// CLI reads the clipboard itself.
#[gpui::test]
fn a_bitmap_presses_the_clis_own_image_key(cx: &mut TestAppContext) {
    for (provider, key) in [(Provider::Claude, "\x1bv"), (Provider::Codex, "\x16")] {
        let mut p = open_with(cx, provider, LinkState::Up, demo::attached("", 1));
        p.clipboard(Clip::Image);
        p.cx.simulate_keystrokes("ctrl-v");
        assert_eq!(p.take(), key, "{provider:?}");
        p.clipboard(Clip::Empty);
        p.cx.simulate_keystrokes("ctrl-v");
        assert_eq!(p.take(), key, "{provider:?}: nothing the window reads");
    }
}

/// A paste waits for the clipboard off the window's thread: what is typed
/// meanwhile goes after it, and two pastes keep their order whichever read
/// comes back first.
#[gpui::test]
fn keys_typed_while_a_paste_reads_the_clipboard_go_after_it(cx: &mut TestAppContext) {
    let mut p = open(cx);
    *p.host.desktop.reads.lock().unwrap() = Some(Vec::new());
    p.cx.simulate_keystrokes("ctrl-v");
    p.cx.simulate_input("x");
    p.cx.simulate_keystrokes("ctrl-v enter");
    assert_eq!(p.take(), "", "held behind the paste");
    let reads = p.host.desktop.reads.lock().unwrap().take().unwrap();
    let mut reads = reads.into_iter();
    let (first, second) = (reads.next().unwrap(), reads.next().unwrap());
    // The second read answers first: it waits for the first.
    second.send(Clip::Text("two".into())).unwrap();
    p.cx.run_until_parked();
    assert_eq!(p.take(), "");
    first.send(Clip::Text("one".into())).unwrap();
    p.cx.run_until_parked();
    assert_eq!(p.take(), "onextwo\r");
    // Nothing pending: keys go at once again.
    p.cx.simulate_input("y");
    assert_eq!(p.take(), "y");
}

/// A key waiting behind a paste is encoded as it goes, by the modes the
/// program has by then.
#[gpui::test]
fn a_key_behind_a_paste_is_encoded_by_the_modes_it_goes_with(cx: &mut TestAppContext) {
    let mut p = open(cx);
    *p.host.desktop.reads.lock().unwrap() = Some(Vec::new());
    p.cx.simulate_keystrokes("ctrl-v up");
    p.output(b"\x1b[?1h");
    let read = p.host.desktop.reads.lock().unwrap().take().unwrap().pop().unwrap();
    read.send(Clip::Text("one".into())).unwrap();
    p.cx.run_until_parked();
    assert_eq!(p.take(), "one\x1bOA");
}

/// A clipboard that does not answer holds nothing up for good: past the
/// wait the paste is dropped, said in the pane, and what waited behind it
/// goes; the answer, if it comes after, is dropped. What waits is bounded,
/// and what goes past the bound is dropped and said once.
#[gpui::test]
fn a_clipboard_that_does_not_answer_drops_the_paste_and_lets_keys_go(cx: &mut TestAppContext) {
    let mut p = open(cx);
    *p.host.desktop.reads.lock().unwrap() = Some(Vec::new());
    p.cx.simulate_keystrokes("ctrl-v");
    for _ in 0..super::QUEUE_MAX + 5 {
        p.cx.simulate_input("x");
    }
    assert_eq!(p.take(), "");
    p.settle();
    assert!(p.shows("[input dropped: too much typed while a paste waits]"));
    p.cx.executor().advance_clock(super::CLIPBOARD_WAIT);
    p.cx.run_until_parked();
    assert_eq!(p.take(), "x".repeat(super::QUEUE_MAX - 1), "the paste and what fit behind it");
    p.settle();
    assert!(p.shows("[paste dropped: the clipboard did not answer in 5 s]"));
    let late = p.host.desktop.reads.lock().unwrap().take().unwrap().pop().unwrap();
    assert!(late.send(Clip::Text("late".into())).is_err(), "nobody waits for it");
    p.cx.run_until_parked();
    assert_eq!(p.take(), "");
    p.cx.simulate_input("y");
    assert_eq!(p.take(), "y");
}

#[gpui::test]
fn sgr_mouse_reports_overlapping_buttons_each_released(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"\x1b[?1002h\x1b[?1006h");
    let none = Modifiers::none();
    let (a, b, c, d) = (p.at(0.0, 0.0), p.at(1.0, 0.0), p.at(2.0, 0.0), p.at(3.0, 1.0));
    p.cx.simulate_mouse_down(a, MouseButton::Left, none);
    p.cx.simulate_mouse_down(b, MouseButton::Right, none);
    p.cx.simulate_mouse_up(c, MouseButton::Left, none);
    p.cx.simulate_mouse_up(d, MouseButton::Right, none);
    assert_eq!(p.take(), "\x1b[<0;1;1M\x1b[<2;2;1M\x1b[<0;3;1m\x1b[<2;4;2m", "each release names its button");
    // A release of a button never pressed reports nothing.
    p.cx.simulate_mouse_up(a, MouseButton::Middle, none);
    assert_eq!(p.take(), "");
    // Drag reports motion with the button held (1002).
    p.cx.simulate_mouse_down(a, MouseButton::Left, none);
    p.cx.simulate_mouse_move(b, MouseButton::Left, none);
    p.cx.simulate_mouse_up(b, MouseButton::Left, none);
    assert_eq!(p.take(), "\x1b[<0;1;1M\x1b[<32;2;1M\x1b[<0;2;1m");
    // Shift bypasses it, for selecting.
    p.cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::shift());
    p.cx.simulate_mouse_up(a, MouseButton::Left, Modifiers::shift());
    assert_eq!(p.take(), "");
}

#[gpui::test]
fn the_wheel_scrolls_back_reports_or_sends_arrows(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output("line\r\n".repeat(200).as_bytes());
    p.scroll(3.0, Modifiers::none());
    assert_eq!(p.display_offset(), 3);
    assert_eq!(p.take(), "", "scrolling back sends nothing");
    p.cx.simulate_keystrokes("shift-pageup");
    assert!(p.display_offset() > 3);
    p.cx.simulate_keystrokes("shift-pagedown shift-pagedown");
    assert_eq!(p.display_offset(), 0);
    // The alternate screen with 1007: arrows, in the cursor keys' mode.
    p.output(b"\x1b[?1049h\x1b[?1007h");
    p.scroll(2.0, Modifiers::none());
    assert_eq!(p.take(), "\x1b[A\x1b[A");
    p.output(b"\x1b[?1h");
    p.scroll(-1.0, Modifiers::none());
    assert_eq!(p.take(), "\x1bOB");
    // A program that reports the mouse gets the wheel as buttons 64 and 65.
    p.output(b"\x1b[?1000h\x1b[?1006h");
    p.scroll(1.0, Modifiers::none());
    p.scroll(-1.0, Modifiers::none());
    assert_eq!(p.take(), "\x1b[<64;3;3M\x1b[<65;3;3M");
}

#[gpui::test]
fn keyboard_scrolling_and_input_draw_only_when_the_view_changes(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.cx.simulate_keystrokes("shift-pageup");
    let before = p.renders();
    p.cx.simulate_keystrokes("shift-pageup shift-pagedown");
    assert_eq!(p.renders(), before, "no scrollback");

    p.output("line\r\n".repeat(200).as_bytes());
    let bottom = p.renders();
    p.cx.simulate_keystrokes("shift-pagedown");
    assert_eq!(p.renders(), bottom, "already at the bottom");
    p.cx.simulate_keystrokes("shift-pageup");
    assert!(p.display_offset() > 0);
    assert!(p.renders() > bottom, "scrolling changes the screen");
    p.scroll(1_000.0, Modifiers::none());
    let top = p.renders();
    let offset = p.display_offset();
    p.cx.simulate_keystrokes("shift-pageup");
    assert_eq!(p.display_offset(), offset);
    assert_eq!(p.renders(), top, "already at the top");

    p.cx.simulate_input("z");
    assert_eq!(p.take(), "z");
    assert_eq!(p.display_offset(), 0);
    assert!(p.renders() > top, "typing returns the viewport to the bottom before any echo");

    p.output(b"hello world\r\n");
    let from = p.at(-0.3, 0.0);
    let to = p.at(3.0, 0.0);
    p.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    p.cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    p.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert!(p.view.read_with(p.cx, |v, _| v.selection().is_some()));
    let selected = p.renders();
    p.cx.simulate_input("z");
    assert_eq!(p.take(), "z");
    assert!(p.view.read_with(p.cx, |v, _| v.selection().is_none()));
    assert!(p.renders() > selected, "typing clears the selection before any echo");
}

#[gpui::test]
fn ime_composition_is_marked_then_committed(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"abc");
    p.cx.simulate_input("x");
    assert_eq!(p.take(), "x", "plain typing reaches the session through the registered input handler");
    let view = p.view.clone();
    p.cx.update(|window, cx| {
        let mut ime = ElementInputHandler::new(Bounds::default(), view.clone());
        ime.replace_and_mark_text_in_range(None, "に", Some(1..1), window, cx); // lang-check: allow
        assert_eq!(ime.marked_text_range(window, cx), Some(0..1));
        ime.replace_and_mark_text_in_range(None, "日本", Some(2..2), window, cx); // lang-check: allow
        assert_eq!(ime.marked_text_range(window, cx), Some(0..2));
        assert_eq!(ime.selected_text_range(false, window, cx).map(|s| s.range), Some(2..2));
        let mut adjusted = None;
        assert_eq!(ime.text_for_range(1..9, &mut adjusted, window, cx).as_deref(), Some("本")); // lang-check: allow
        assert_eq!(adjusted, Some(1..2));
    });
    assert_eq!(p.view.read_with(p.cx, |v, _| v.marked_text().map(str::to_string)), Some("日本".into())); // lang-check: allow
    assert_eq!(p.take(), "", "nothing is sent while composing");
    p.cx.run_until_parked();
    // The candidate window: the cursor's cell, then one cell per column of
    // the composition before the range.
    let g = p.view.read_with(p.cx, |v, _| v.geom());
    // Typed text is the session's to echo: the cursor is where "abc" left it.
    assert_eq!(g.cursor, Some((3, 0)));
    p.cx.update(|window, cx| {
        let mut ime = ElementInputHandler::new(Bounds::default(), view.clone());
        let at0 = ime.bounds_for_range(0..0, window, cx).unwrap();
        assert_eq!(at0.origin.x, g.origin.x + g.cell_w * 3.0);
        assert_eq!(at0.size.height, g.line_h);
        let at1 = ime.bounds_for_range(1..1, window, cx).unwrap();
        assert_eq!(at1.origin.x, g.origin.x + g.cell_w * 5.0, "日 is two columns"); // lang-check: allow
        ime.replace_text_in_range(None, "日本語", window, cx); // lang-check: allow
        assert_eq!(ime.marked_text_range(window, cx), None);
        // A surrogate pair is never split.
        ime.replace_and_mark_text_in_range(None, "a😀b", None, window, cx);
        let mut adjusted = None;
        assert_eq!(ime.text_for_range(2..4, &mut adjusted, window, cx).as_deref(), Some("😀b"));
        assert_eq!(adjusted, Some(1..4));
        // Ending the composition keeps it: it is sent.
        ime.unmark_text(window, cx);
    });
    assert_eq!(p.take(), "日本語a😀b"); // lang-check: allow
}

#[gpui::test]
fn committing_or_canceling_composition_draws_before_any_echo(cx: &mut TestAppContext) {
    let mut p = open(cx);
    let view = p.view.clone();
    for (commit, sent) in [(true, "final"), (false, "")] {
        p.cx.update(|window, cx| {
            let mut ime = ElementInputHandler::new(Bounds::default(), view.clone());
            ime.replace_and_mark_text_in_range(None, "draft", None, window, cx);
        });
        let before = p.renders();
        p.cx.update(|window, cx| {
            let mut ime = ElementInputHandler::new(Bounds::default(), view.clone());
            ime.replace_text_in_range(None, sent, window, cx);
            assert_eq!(ime.marked_text_range(window, cx), None);
        });
        assert_eq!(p.take(), sent);
        assert!(p.renders() > before, "composition cleared, commit={commit}");
    }
}

#[gpui::test]
fn the_pty_is_told_cells_and_pixels_and_again_on_a_resize(cx: &mut TestAppContext) {
    let mut p = open(cx);
    let first = p.resizes();
    assert_eq!(first.len(), 1, "the first size, as the session starts: {first:?}");
    let g = p.view.read_with(p.cx, |v, _| v.geom());
    let (cols, rows) = (first[0]["cols"].as_u64().unwrap(), first[0]["rows"].as_u64().unwrap());
    assert_eq!((cols as usize, rows as usize), (g.cols, g.rows));
    let cell_w = (g.cell_w.as_f32() * g.scale).round() as u64;
    assert_eq!(first[0]["pixelWidth"].as_u64(), Some(cols * cell_w));
    assert!(first[0]["pixelHeight"].as_u64().unwrap() >= rows);
    // Nothing changed, nothing sent.
    p.output(b"x");
    assert_eq!(p.resizes().len(), 1);
    p.cx.simulate_resize(size(px(500.), px(300.)));
    p.cx.run_until_parked();
    let after = p.resizes();
    assert_eq!(after.len(), 2);
    assert!(after[1]["cols"].as_u64().unwrap() < cols);
    // A scale change resizes the cells in pixels.
    p.cx.simulate_scale_factor_change(p.view.read_with(p.cx, |v, _| v.geom().scale) * 2.0);
    p.cx.update(|window, _| window.refresh());
    p.cx.run_until_parked();
    let scaled = p.resizes();
    assert_eq!(scaled.len(), 3, "{scaled:?}");
    assert!(scaled[2]["pixelWidth"].as_u64() > after[1]["pixelWidth"].as_u64());
}

#[test]
fn pty_sizes_are_exact_device_pixels() {
    let s = super::element::pty_size(97, 29, px(8.203), px(17.0), 1.5);
    // 8.203 * 1.5 = 12.3 -> 12 per cell and 17 * 1.5 = 25.5 -> 26.
    assert_eq!((s.cols, s.rows, s.width, s.height), (97, 29, 97 * 12, 29 * 26));
}

/// A fresh session: what it prints before its start answers is held, then
/// shown, and the first size goes out.
#[gpui::test]
fn a_new_session_shows_what_it_printed_while_starting(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Claude, LinkState::Starting, demo::attached("", 3));
    assert_eq!(p.phase(), Phase::Waiting);
    assert!(p.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).is_empty());
    p.core(LinkState::Up);
    assert_eq!(p.phase(), Phase::Live(3));
    assert_eq!(p.host.calls_of(cmd::ENSURE_CLAUDE_SESSION), vec![spec(Provider::Claude).args]);
    p.output(b"hello\x1b[c");
    assert!(p.shows("hello"));
    // A live query is answered (DA1).
    assert!(p.take().starts_with("\x1b[?"));
    assert_eq!(p.resizes().len(), 1);
}

/// A reattach: the backlog first, with no old query answered again, viewport cleared
/// and the session's modes put back; what came while the start was asked is
/// dropped, as some of it is in the backlog already and the modes may be
/// newer than the rest; the CLI is asked to repaint (a row less, and back),
/// and only then does the session take keys, framed by the modes put back.
#[gpui::test]
fn a_reattach_replays_the_backlog_and_drops_what_came_meanwhile(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Claude, LinkState::Starting, demo::attached("OLD SCREEN\x1b[c\r\n", 7));
    p.host.answer(cmd::SESSION_MODES, json!("\x1b[?2004h\x1b[?1h"));
    // Output arrives after the start is asked and before its answer is
    // taken: the backlog may hold it already. Keys meanwhile go nowhere.
    p.view.update(p.cx, |v, cx| v.start(cx));
    assert!(p.host.output("s1", b"OLD SCREEN\x1b[?2004l"));
    p.cx.simulate_input("early");
    p.cx.run_until_parked();
    p.settle();
    assert_eq!(p.phase(), Phase::Live(7));
    assert_eq!(p.host.calls_of(cmd::SESSION_MODES), vec![json!({ "id": "s1" })]);
    assert!(!p.shows("OLD SCREEN"), "the old viewport was cleared: {:?}", p.screen());
    assert_eq!(p.take(), "", "the backlog's query was answered when it was new; keys before the modes went nowhere");
    assert!(
        p.mode().contains(TermMode::BRACKETED_PASTE | TermMode::APP_CURSOR),
        "the session's modes are back, not undone by stale output"
    );
    // The repaint and everything after it is live.
    p.output(b"\x1b[2J\x1b[HREPAINTED");
    p.wait(super::NUDGE);
    let rows: Vec<u64> = p.resizes().iter().map(|r| r["rows"].as_u64().unwrap()).collect();
    let n = rows.len();
    assert!(n >= 2 && rows[n - 2] + 1 == rows[n - 1], "a row less, then back: {rows:?}");
    assert_eq!(p.screen()[0], "REPAINTED");
    p.clipboard(Clip::Text("hi".into()));
    p.cx.simulate_keystrokes("ctrl-v");
    assert_eq!(p.take(), "\x1b[200~hi\x1b[201~");
}

/// A reattach to a core that numbers its output: the viewport is cleared,
/// the modes it came with put back, and the output from its end on
/// goes after it exactly: held before the answer or come after it, what the
/// backlog has is dropped, a chunk across its end is cut there, and a query
/// past it is answered once, the backlog's never. The backlog's last escape,
/// left unfinished, is finished by what comes after. Input goes once the
/// modes are parsed, and no SESSION_MODES is asked.
#[gpui::test]
fn an_exact_reattach_takes_the_output_from_the_backlogs_end_once(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Claude, LinkState::Starting, demo::attached_at("OLD SCREEN\x1b[c\r\n\x1b[?20", 7, 100, "\x1b[?1h"));
    p.view.update(p.cx, |v, cx| v.start(cx));
    // In the backlog; across its end, with the rest of its last escape; a
    // query past it.
    assert!(p.host.output_at("s1", b"OLD", Some(90)));
    assert!(p.host.output_at("s1", b"2004hA", Some(98)));
    assert!(p.host.output_at("s1", b"\x1b[c", Some(104)));
    p.cx.run_until_parked();
    p.settle();
    assert_eq!(p.phase(), Phase::Live(7));
    assert!(p.host.output_at("s1", b"B", Some(107)));
    p.settle();
    assert_eq!(p.screen()[0], "AB", "{:?}", p.screen());
    assert!(p.mode().contains(TermMode::BRACKETED_PASTE | TermMode::APP_CURSOR), "the modes, and the escape finished");
    assert_eq!(p.take_all(), vec![json!({ "id": "s1", "data": "\x1b[?6c", "reply": true })], "the live query, once");
    assert!(p.host.calls_of(cmd::SESSION_MODES).is_empty());
    assert_eq!(p.view.read_with(p.cx, |v, cx| v.waiting(cx)), None);
    p.cx.simulate_input("k");
    assert_eq!(p.take(), "k");

    // Again, with nothing held: the first chunk after the answer crosses the
    // backlog's end, and is cut there.
    p.host.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached_at("", 8, 200, ""));
    p.view.update(p.cx, |v, cx| v.start(cx));
    p.cx.run_until_parked();
    p.settle();
    assert!(p.host.output_at("s1", b"OLDNEW", Some(197)));
    p.settle();
    assert_eq!(p.screen()[0], "NEW", "{:?}", p.screen());
}

fn check_replayed_history(p: &mut Pane, exact: bool) {
    let rows = p.screen().len();
    let backlog = format!("\x1b[1mfirst\x1b[m\r\nsecond{}repaint\x1b[c", "\r\n".repeat(rows));
    let modes = "\x1b[?2004h";
    let attached = if exact {
        demo::attached_at(&format!("{backlog}\x1b["), 1, 10000, modes)
    } else {
        p.host.answer(cmd::SESSION_MODES, json!(modes));
        demo::attached(&backlog, 1)
    };
    for _ in 0..2 {
        p.reattach(attached.clone());
        assert_eq!(p.history(), ["first", "second"]);
        p.view.read_with(p.cx, |pane, _| {
            assert!(pane.parser().term.lock().grid()[Line(-2)][Column(0)].flags.contains(Flags::BOLD));
        });
        assert!(p.screen().iter().all(String::is_empty));
        assert!(p.mode().contains(TermMode::BRACKETED_PASTE));
        assert_eq!(p.take(), "");
        if exact {
            assert!(p.host.output_at("s1", b"crepaint", Some(10000)));
            p.settle();
        } else {
            p.output(b"\x1b[crepaint");
        }
        assert_eq!(p.take(), "\x1b[?6c");
        assert_eq!(p.screen()[0], "repaint");
        assert_eq!(p.history(), ["first", "second"]);
    }
}

#[gpui::test]
fn legacy_replay_preserves_history(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Up, demo::attached("", 1));
    check_replayed_history(&mut p, false);
}

#[gpui::test]
fn exact_replay_preserves_history(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Up, demo::attached("", 1));
    check_replayed_history(&mut p, true);
    p.output(b"\x1b[2J\x1b[3J");
    assert!(p.history().is_empty(), "Codex can purge history on reflow");
}

#[gpui::test]
fn codex_reflow_on_both_reattach_resizes_leaves_one_copy(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Up, demo::attached("", 1));
    let rows = p.screen().len();
    let mut text = format!("history{}old", "\r\n".repeat(rows));
    let cut = text.len();
    p.reattach(demo::attached_at(&text, 7, cut as u64, ""));
    let sizes = p.resizes();
    let nudges = &sizes[sizes.len() - 2..];
    assert_eq!(nudges[0]["rows"], rows - 1);
    assert_eq!(nudges[1]["rows"], rows);
    for (size, frame) in nudges.iter().zip(["short", "full"]) {
        let height = size["rows"].as_u64().unwrap() as usize;
        let repaint = format!("\x1b[2J\x1b[3J\x1b[Hhistory{}{frame}", "\r\n".repeat(height));
        p.output(repaint.as_bytes());
        text.push_str(&repaint);
    }
    assert_eq!(p.history(), ["history"]);
    assert_eq!(p.screen().join(""), "full");

    let mut next = demo::attached_at(&text, 7, text.len() as u64, "");
    next["parts"] = json!([{"end": cut, "cols": 80, "rows": rows}, {"end": text.len(), "cols": 80, "rows": rows}]);
    p.reattach(next);
    assert_eq!(p.history(), ["history"]);
    assert!(p.screen().iter().all(String::is_empty));
}

#[gpui::test]
fn each_repaint_starts_at_a_blank_viewport_in_the_next_snapshot(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Up, demo::attached("", 1));
    let mut text = "A\r\nB\r\nC\r\nD".to_owned();
    let mut parts = Vec::new();
    for (repaint, expected) in [("", vec!["A"]), ("\x1b[2J\x1b[HB\r\nC\r\nD", vec!["A"]), ("\x1b[2J\x1b[3J\x1b[HB\r\nC\r\nD", vec![])] {
        p.output(repaint.as_bytes());
        text.push_str(repaint);
        let end = 100 + text.len() as u64;
        parts.push(json!({"end": end, "cols": 10, "rows": 3}));
        let mut attached = demo::attached_at(&text, 7, end, "");
        attached["alternate"] = json!([false, false]);
        attached["parts"] = json!(parts);
        p.reattach(attached);
        assert_eq!(p.history(), expected);
        assert!(p.screen().iter().all(String::is_empty));
        assert!(p.resizes().iter().any(|args| args["reattach"] == json!([7, end])));
    }
}

#[gpui::test]
fn fullscreen_replay_without_screen_metadata_drops_unidentified_frames(cx: &mut TestAppContext) {
    let mut p = open(cx);
    let frames = "frame\r\n\x1b[2J\x1b[H".repeat(100);
    p.host.answer(cmd::SESSION_MODES, json!(""));
    p.reattach(demo::attached(&frames, 1));
    assert!(p.history().is_empty());
    p.reattach(demo::attached_at(&frames, 1, 10000, ""));
    assert!(p.history().is_empty());
    let mut attached = demo::attached_at(&frames, 1, 10000, "");
    attached["alternate"] = json!([false, false]);
    p.reattach(attached);
    assert!(p.history().iter().any(|row| row == "frame"));
}

#[gpui::test]
fn alternate_replay_keeps_primary_history(cx: &mut TestAppContext) {
    let mut p = open(cx);
    let scroll = "\r\n".repeat(p.screen().len());
    let backlog = format!("primary{scroll}old\x1b[?1049halt{scroll}");
    p.reattach(demo::attached_at(&backlog, 1, 10000, ""));
    assert!(p.mode().contains(TermMode::ALT_SCREEN));
    assert!(p.screen().iter().all(String::is_empty));
    p.output(b"repaint");
    assert!(p.shows("repaint"));
    p.output(b"\x1b[?1049l");
    assert_eq!(p.history(), ["primary"]);
    assert!(p.screen().iter().all(String::is_empty));

    // The entry was trimmed, and the CLI returned to the primary grid.
    let mut attached = demo::attached_at(&format!("alt{scroll}\x1b[?1049lprimary{scroll}old"), 1, 10000, "");
    attached["alternate"] = json!([true, false]);
    p.reattach(attached);
    assert!(!p.mode().contains(TermMode::ALT_SCREEN));
    assert_eq!(p.history(), ["primary"]);

    let mut attached = demo::attached_at(&format!("alt{scroll}\x1b[2Jmore{scroll}"), 1, 10000, "");
    attached["alternate"] = json!([true, true]);
    p.reattach(attached);
    assert!(p.mode().contains(TermMode::ALT_SCREEN));
    p.output(b"\x1b[?1049l");
    assert!(p.history().is_empty());
}

#[gpui::test]
fn replay_resets_private_state(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.host.answer(cmd::SESSION_MODES, json!("\x1b[?1h"));
    let backlog = "\x1b[?2026h\x1b[c\x1b[?2004h\x1b[2;3r\x1b[3;4H\x1b[1m\x1b(0\x1b7\x1b]0;unfinished";
    p.reattach(demo::attached(backlog, 1));
    assert_eq!(p.take(), "");
    assert!(p.mode().contains(TermMode::APP_CURSOR));
    assert!(!p.mode().contains(TermMode::BRACKETED_PASTE));
    p.output(b"\x1b8qq\r\n2\r\n3\r\n4");
    assert_eq!(p.screen()[..4], ["qq", "2", "3", "4"]);
    p.view.read_with(p.cx, |pane, _| {
        assert!(!pane.parser().term.lock().grid()[Line(0)][Column(0)].flags.contains(Flags::BOLD));
    });
}

#[gpui::test]
fn replay_cuts_wrapped_wide_boundary(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Up, demo::attached("", 1));
    let cols = p.view.read_with(p.cx, |pane, _| pane.parser().term.lock().columns());
    let prefix = "x".repeat(cols - 1);
    let rows = p.screen().len();
    let backlog = format!("{prefix}\u{754c}{}", "\r\n".repeat(rows - 1));
    p.reattach(demo::attached_at(&backlog, 1, 10000, ""));
    assert_eq!(p.history(), [prefix]);
    p.view.read_with(p.cx, |pane, _| {
        let term = pane.parser().term.lock();
        let edge = &term.grid()[Line(-1)][Column(cols - 1)];
        assert!(!edge.flags.intersects(Flags::WRAPLINE | Flags::LEADING_WIDE_CHAR_SPACER));
    });
    p.output(b"new");
    p.view.read_with(p.cx, |pane, _| {
        let mut term = pane.parser().term.lock();
        term.resize(alacritty_terminal::term::test::TermSize::new(cols + 8, rows));
    });
    assert_eq!(p.screen()[0], "new");
}

/// Output that starts past where the backlog ended means some was missed:
/// held before the answer, or come after it, the pane starts over and shows
/// none of it.
#[gpui::test]
fn output_missed_after_the_backlog_starts_the_session_over(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Claude, LinkState::Up, demo::attached_at("OLD\r\n", 3, 50, ""));
    let starts = |p: &mut Pane| p.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).len();
    assert_eq!((starts(&mut p), p.phase()), (1, Phase::Live(3)));
    p.view.update(p.cx, |v, cx| v.start(cx));
    assert!(p.host.output_at("s1", b"LOST", Some(60)));
    p.cx.run_until_parked();
    p.settle();
    assert_eq!((starts(&mut p), p.phase()), (3, Phase::Live(3)), "started over once, then attached");
    assert!(!p.shows("LOST"));
    assert!(p.host.output_at("s1", b"GAP", Some(70)));
    p.settle();
    assert_eq!(starts(&mut p), 4);
    assert!(p.host.output_at("s1", b"NEXT", Some(50)));
    p.settle();
    assert!(!p.shows("GAP") && p.shows("NEXT"), "{:?}", p.screen());
}

/// A reattach waits for the modes, saying so, and takes no key meanwhile,
/// not even to encode; one that does not get them in time, or gets an error,
/// starts over rather than take input without them; and one whose answer
/// comes after the pane has gone back to waiting for the core unlocks
/// nothing.
#[gpui::test]
fn a_reattach_is_bounded_and_a_late_answer_unlocks_nothing(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Claude, LinkState::Starting, demo::attached("OLD\r\n", 4));
    p.host.defer(cmd::SESSION_MODES);
    let starts = |p: &mut Pane| p.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).len();
    let said = |p: &mut Pane| p.view.read_with(p.cx, |v, cx| v.waiting(cx));
    p.core(LinkState::Up);
    assert_eq!((starts(&mut p), p.phase()), (1, Phase::Live(4)));
    assert_eq!(said(&mut p), Some("Reattaching to the session..."));
    p.cx.simulate_keystrokes("up a");
    p.cx.simulate_input("b");
    assert_eq!(p.take(), "", "no input before the modes");
    // Past the bound: started over. The first attach's answer, come late,
    // unlocks nothing.
    p.cx.executor().advance_clock(super::REATTACH_WAIT);
    p.cx.run_until_parked();
    assert_eq!(starts(&mut p), 2);
    assert!(p.host.resolve(cmd::SESSION_MODES, Ok(json!("\x1b[?2004h"))));
    p.cx.run_until_parked();
    p.settle();
    assert_eq!(said(&mut p), Some("Reattaching to the session..."));
    p.cx.simulate_input("x");
    assert_eq!(p.take(), "");
    // An error: started over too, never live with no modes.
    assert!(p.host.resolve(cmd::SESSION_MODES, Err("broken".into())));
    p.cx.run_until_parked();
    assert_eq!(starts(&mut p), 3);
    // The core goes away; the answer comes after.
    p.core(LinkState::Starting);
    assert_eq!(p.phase(), Phase::Waiting);
    assert!(p.host.resolve(cmd::SESSION_MODES, Ok(json!("\x1b[?2004h"))));
    p.cx.run_until_parked();
    p.settle();
    assert_eq!(p.phase(), Phase::Waiting);
    p.cx.simulate_input("c");
    assert_eq!(p.take(), "");
    assert!(!p.mode().contains(TermMode::BRACKETED_PASTE), "nothing of the late answer was parsed");
    // Up again: this one goes through.
    p.core(LinkState::Up);
    assert_eq!(starts(&mut p), 4);
    assert!(p.host.resolve(cmd::SESSION_MODES, Ok(json!("\x1b[?2004h"))));
    p.cx.run_until_parked();
    p.settle();
    assert_eq!(said(&mut p), None);
    p.cx.simulate_input("d");
    assert_eq!(p.take(), "d");
}

/// The core replaced under the pane, its `starting` folded into the `up`
/// after it in the inbox: a new core (pid) or the same one found again (a
/// newer revision) starts the session over, as the page's epoch does; the
/// same state taken again does not.
#[gpui::test]
fn a_core_replaced_between_two_states_starts_the_session_over(cx: &mut TestAppContext) {
    let mut p = open(cx);
    assert_eq!(p.phase(), Phase::Live(1));
    p.output(b"before");
    let starts = |p: &mut Pane| p.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).len();
    assert_eq!(starts(&mut p), 1);
    // The same `up` again (the answer to `core_state` after the event).
    p.tell(event::CORE_STATE, link(LinkState::Up, 1));
    assert_eq!(starts(&mut p), 1);
    // Another core, nothing in between.
    p.host.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 2));
    p.tell(event::CORE_STATE, up_as(5151, 3));
    p.settle();
    assert_eq!((starts(&mut p), p.phase()), (2, Phase::Live(2)));
    assert!(!p.shows("before"), "started over on a clean grid");
    // The same core found again: only its revision tells.
    p.host.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 3));
    p.tell(event::CORE_STATE, up_as(5151, 6));
    assert_eq!((starts(&mut p), p.phase()), (3, Phase::Live(3)));
}

/// `pty://start-over` (a shutdown taken back closed every session): every
/// pane starts its session again, an ended one too.
#[gpui::test]
fn the_cores_start_over_starts_every_pane_again(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.tell(event::PTY_EXIT, json!({ "id": "s1", "code": 0, "generation": 1 }));
    assert_eq!(p.phase(), Phase::Ended);
    p.host.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 2));
    p.tell(event::START_OVER, json!({ "why": "the shutdown was taken back" }));
    assert_eq!(p.phase(), Phase::Live(2));
    assert_eq!(p.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).len(), 2);
    // While the core is not up, it waits for it.
    p.core(LinkState::Starting);
    p.tell(event::START_OVER, json!({ "why": "again" }));
    assert_eq!(p.phase(), Phase::Waiting);
}

#[gpui::test]
fn the_sessions_exit_and_refused_input_are_said_in_the_pane(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.tell(event::PTY_INPUT_REFUSED, json!({ "id": "s1", "waitingKb": 12 }));
    p.settle();
    assert!(p.shows("[keys not delivered: the session is not taking input, 12 KB waiting]"));
    p.tell(event::PTY_INPUT_REFUSED, json!({"id":"s1","closing":true,"powerCanceled":true}));
    p.settle();
    assert!(p.shows("[Power-off cancellation requested by input. Type again.]"));
    p.tell(event::PTY_INPUT_REFUSED, json!({"id":"s1","closing":true,"powerCommitted":true}));
    p.settle();
    assert!(p.shows("[The PC is shutting down. Keys were not delivered.]"));
    // Another session's exit, or an older spawn's of this one, is not its own.
    p.tell(event::PTY_EXIT, json!({ "id": "other", "code": 0, "generation": 1 }));
    p.tell(event::PTY_EXIT, json!({ "id": "s1", "code": 0, "generation": 0 }));
    assert_eq!(p.phase(), Phase::Live(1));
    p.tell(event::PTY_EXIT, json!({ "id": "s1", "code": 0, "generation": 1 }));
    p.settle();
    assert_eq!(p.phase(), Phase::Ended);
    assert!(p.shows("[session exited]"));
    // Nothing goes to a session that is gone.
    p.cx.simulate_input("x");
    assert_eq!(p.take(), "");
}

fn disabled_device_code_pane(cx: &mut TestAppContext, paths: crate::SessionPaths, login: bool, code: u32) -> Pane<'_> {
    let mut p = open_with(cx, Provider::Codex, LinkState::Up, demo::attached("", 1));
    p.host.session_paths_as(paths);
    p.view.update(p.cx, |v, _| {
        v.scope = crate::host::Attachment::capture(&v.models.host);
        v.spec.args["login"] = json!(login);
    });
    p.host.output("s1", b"Error: failed to request device code: device code login is ");
    p.host.output("s1", b"not enabled for this Codex server. Use the browser login or verify the server URL.\r\n");
    p.tell(event::PTY_EXIT, json!({ "id": "s1", "code": code, "generation": 1 }));
    p.settle();
    assert!(p.shows("[session exited]"));
    p
}

#[gpui::test]
fn failed_guest_codex_login_explains_disabled_device_codes(cx: &mut TestAppContext) {
    let mut p = disabled_device_code_pane(cx, crate::SessionPaths::GuestLinux(1), true, 1);
    assert!(p.shows("ChatGPT security settings"));
    assert!(p.shows("ask your workspace admin. Then choose Sign in again."));
}

#[gpui::test]
fn native_codex_login_omits_device_code_hint(cx: &mut TestAppContext) {
    assert!(!disabled_device_code_pane(cx, crate::SessionPaths::ThisPc, true, 1).shows("ChatGPT security settings"));
}

#[gpui::test]
fn guest_codex_chat_omits_device_code_hint(cx: &mut TestAppContext) {
    assert!(!disabled_device_code_pane(cx, crate::SessionPaths::GuestLinux(1), false, 1).shows("ChatGPT security settings"));
}

#[gpui::test]
fn successful_guest_codex_login_omits_device_code_hint(cx: &mut TestAppContext) {
    assert!(!disabled_device_code_pane(cx, crate::SessionPaths::GuestLinux(1), true, 0).shows("ChatGPT security settings"));
}

#[gpui::test]
fn an_exit_heard_before_the_start_answered_ends_it_after_its_backlog(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Starting, demo::attached("bye\r\n", 2));
    p.view.update(p.cx, |v, cx| {
        v.start(cx);
        v.on_exit(2, Some(0), false, cx);
    });
    p.cx.run_until_parked();
    p.settle();
    assert_eq!(p.phase(), Phase::Ended);
    assert!(p.shows("bye") && p.shows("[session exited]"));
}

#[gpui::test]
fn a_start_that_fails_is_said_unless_the_core_went_away(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Claude, LinkState::Up, json!("not an answer"));
    p.settle();
    assert_eq!(p.phase(), Phase::Ended);
    assert!(p.screen().iter().any(|l| l.starts_with("[failed to start session:")), "{:?}", p.screen());
}

/// Codex's status as its update pass publishes it.
fn cli(phase: &str, version: Option<&str>, got_mb: u64, error: Option<&str>) -> Value {
    cli_of("codex", phase, version, got_mb, error)
}

fn cli_of(provider: &str, phase: &str, version: Option<&str>, got_mb: u64, error: Option<&str>) -> Value {
    json!({ "provider": provider, "phase": phase, "version": version, "got": got_mb << 20, "total": 100u64 << 20, "error": error })
}

/// A pane whose start the core refuses for want of the CLI, with the CLI's
/// status answered as `status`.
fn refused_for_cli_of(cx: &mut TestAppContext, provider: Provider, status: Value) -> Pane<'_> {
    let mut p = open_with(cx, provider, LinkState::Starting, demo::attached("", 1));
    p.host.fail(spec(provider).start, Some("not started: Luna has not installed this CLI yet"));
    p.host.answer(crate::status::cmd::CLI_STATUS, status);
    p.core(LinkState::Up);
    p
}

fn refused_for_cli(cx: &mut TestAppContext, status: Value) -> Pane<'_> {
    refused_for_cli_of(cx, Provider::Codex, status)
}

fn cli_wait(p: &mut Pane) -> Option<(String, bool)> {
    p.view.read_with(p.cx, |v, cx| v.cli_wait(cx))
}

/// A chat started before Luna's first copy of its CLI is in: the pane waits
/// for the download, saying how far it has got, out of sight too, and starts
/// by itself once the copy is in.
#[gpui::test]
fn a_start_before_the_clis_first_download_waits_for_it_and_starts_once_it_is_in(cx: &mut TestAppContext) {
    let mut p = refused_for_cli(cx, cli("downloading", None, 50, None));
    assert_eq!(p.phase(), Phase::ForCli);
    assert_eq!(
        cli_wait(&mut p),
        Some(("Waiting for Luna to download Codex (50% of 100 MB): the chat starts once it is in.".into(), false))
    );
    assert!(!p.screen().iter().any(|l| l.contains("failed to start")), "{:?}", p.screen());
    p.tell(crate::status::event::CLI_STATUS, cli("downloading", None, 75, None));
    assert!(cli_wait(&mut p).unwrap().0.contains("(75% of 100 MB)"));
    // In while the pane is out of sight: it starts once it is shown.
    p.view.update(p.cx, |v, cx| v.set_shown(false, cx));
    p.host.fail(cmd::ENSURE_CODEX_SESSION, None);
    p.host.answer(cmd::ENSURE_CODEX_SESSION, demo::attached("", 2));
    p.tell(crate::status::event::CLI_STATUS, cli("idle", Some("0.130.0"), 0, None));
    assert_eq!(p.phase(), Phase::ForCli);
    assert_eq!(p.host.calls_of(cmd::ENSURE_CODEX_SESSION).len(), 1);
    p.view.update(p.cx, |v, cx| v.set_shown(true, cx));
    p.cx.run_until_parked();
    assert_eq!(p.phase(), Phase::Live(2));
    assert_eq!(p.host.calls_of(cmd::ENSURE_CODEX_SESSION).len(), 2);
    assert_eq!(cli_wait(&mut p), None);
}

/// The first download failed: the pane says why and offers Retry, which
/// asks for the pass again; once a copy is in, the chat starts.
#[gpui::test]
fn a_failed_first_download_is_said_with_retry_and_the_chat_starts_once_a_cli_is_there(cx: &mut TestAppContext) {
    let mut p = refused_for_cli_of(cx, Provider::Claude, cli_of("claude", "error", None, 0, Some("download: connection reset")));
    assert_eq!(p.phase(), Phase::ForCli);
    let (said, failed) = cli_wait(&mut p).unwrap();
    assert!(failed && said.contains("could not download Claude Code") && said.contains("connection reset"), "{said}");
    p.view.update(p.cx, |v, cx| v.retry_cli(cx));
    p.cx.run_until_parked();
    assert_eq!(p.host.calls_of(crate::status::cmd::CLI_UPDATE_NOW), [json!({ "provider": "claude" })]);
    p.tell(crate::status::event::CLI_STATUS, cli_of("claude", "checking", None, 0, None));
    assert_eq!(
        cli_wait(&mut p),
        Some(("Waiting for Luna to download Claude Code (looking up its latest version): the chat starts once it is in.".into(), false))
    );
    p.host.fail(cmd::ENSURE_CLAUDE_SESSION, None);
    p.host.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 3));
    p.tell(crate::status::event::CLI_STATUS, cli_of("claude", "idle", Some("2.1.330"), 0, None));
    assert_eq!(p.phase(), Phase::Live(3));
}

/// A start refused with a copy of the CLI there fails as any other; one
/// refused while the status had none, answered once a copy is in, is asked
/// again, once (below).
#[gpui::test]
fn a_refusal_with_the_cli_there_fails_as_any_other(cx: &mut TestAppContext) {
    let mut p = refused_for_cli(cx, cli("idle", Some("0.130.0"), 0, None));
    p.settle();
    assert_eq!(p.phase(), Phase::Ended);
    assert!(p.screen().iter().any(|l| l.starts_with("[failed to start session: not started")), "{:?}", p.screen());
}

#[gpui::test]
fn a_guest_codex_sandbox_refusal_leaves_the_chat_available_for_an_explicit_retry(cx: &mut TestAppContext) {
    let host = FakeHost::new();
    host.session_paths_as(crate::SessionPaths::GuestLinux(1));
    host.reconnect(1);
    host.answer(cmd::LIST_ACCOUNTS, json!([{ "provider": "codex", "name": "work", "path": "/home/agent/.luna/accounts/openai/work" }]));
    let mut p = open_on(cx, host, Provider::Codex, LinkState::Starting, demo::attached("", 2));
    p.host.fail(cmd::ENSURE_CODEX_SESSION, Some(crate::dto::CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE));
    p.core(LinkState::Up);
    assert_eq!(p.phase(), Phase::Ended);
    let starts = p.host.calls_of(cmd::ENSURE_CODEX_SESSION);
    assert_eq!(starts.len(), 1);
    assert_eq!((&starts[0]["approval"], &starts[0]["sandbox"]), (&json!(""), &json!("")), "nothing was picked");
    let with = p.view.read_with(p.cx, |v, _| v.retry_with.clone());
    assert_eq!(with.as_deref(), Some("the approval_policy saved with its conversation"));
    assert!(starts[0]["resume"].is_string());
    p.host.fail(cmd::ENSURE_CODEX_SESSION, None);
    p.view.update(p.cx, |v, cx| v.retry_full_access(cx));
    p.cx.run_until_parked();
    let starts = p.host.calls_of(cmd::ENSURE_CODEX_SESSION);
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[1]["sandbox"], "danger-full-access");
    assert_eq!(starts[1]["approval"], "", "only the sandbox was asked for");
    assert_eq!(starts[1]["resume"], starts[0]["resume"]);
    assert_eq!(starts[1]["accountPath"], starts[0]["accountPath"]);
    assert_eq!(p.phase(), Phase::Live(2));
}

/// The button passes the sandbox alone, so what goes with it is said first.
#[test]
fn the_full_access_retry_names_the_approval_that_goes_with_it() {
    let set = |value: &str, source: &str| Some(choice::Setting { value: value.into(), source: source.into(), key: None });
    let files = |approval| Some(Some(CodexDefaults { approval, ..Default::default() }));
    let new = json!({ "approval": "", "resume": null });
    for (args, said, want) in [
        (&new, None, None),
        (&new, files(set("never", "account")), Some("approval_policy never, from the account's config.toml")),
        (&new, files(set("never", "project")), Some("approval_policy never, from the project's .codex/config.toml")),
        (&new, files(None), Some("Codex's own approval_policy, as none is set")),
        (&new, Some(None), Some("an approval_policy Luna does not know")),
        (
            &new,
            Some(Some(CodexDefaults { unread: Some("/a/config.toml".into()), approval: set("never", "account"), ..Default::default() })),
            Some("an approval_policy Luna does not know: it cannot read /a/config.toml"),
        ),
        (&json!({ "approval": "on-request", "resume": "x" }), None, Some("approval_policy on-request, picked for this chat")),
        (&json!({ "approval": "", "resume": "x" }), None, Some("the approval_policy saved with its conversation")),
    ] {
        assert_eq!(retry_approval(args, said).as_deref(), want, "{args}");
    }
}

/// A new chat's comes from the files, asked with the trust it starts with.
#[gpui::test]
fn a_refused_new_codex_chat_asks_which_approval_goes_with_full_access(cx: &mut TestAppContext) {
    let host = FakeHost::new();
    host.session_paths_as(crate::SessionPaths::GuestLinux(1));
    host.reconnect(1);
    host.answer(cmd::LIST_ACCOUNTS, json!([{ "provider": "codex", "name": "work", "path": "/home/agent/.luna/accounts/openai/work" }]));
    let mut p = open_on(cx, host, Provider::Codex, LinkState::Starting, demo::attached("", 2));
    p.core(LinkState::Up);
    p.view.update(p.cx, |v, _| v.spec.args["resume"] = Value::Null);
    p.host.defer(crate::dialogs::cmd::CODEX_DEFAULTS);
    p.view.update(p.cx, |v, cx| v.on_exit(2, Some(1), true, cx));
    p.cx.run_until_parked();
    assert_eq!(p.view.read_with(p.cx, |v, _| v.retry_with.clone()), None);
    let asked = p.host.calls_of(crate::dialogs::cmd::CODEX_DEFAULTS);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["accountPath"], "/home/agent/.luna/accounts/openai/work");
    assert!(p.host.resolve(crate::dialogs::cmd::CODEX_DEFAULTS, Ok(json!({ "approval": { "value": "never", "source": "account" } }))));
    p.cx.run_until_parked();
    let with = p.view.read_with(p.cx, |v, _| v.retry_with.clone());
    assert_eq!(with.as_deref(), Some("approval_policy never, from the account's config.toml"));
}

#[gpui::test]
fn a_guest_codex_namespace_bootstrap_exit_offers_the_same_retry(cx: &mut TestAppContext) {
    let host = FakeHost::new();
    host.session_paths_as(crate::SessionPaths::GuestLinux(1));
    host.reconnect(1);
    host.answer(cmd::LIST_ACCOUNTS, json!([{ "provider": "codex", "name": "work", "path": "/home/agent/.luna/accounts/openai/work" }]));
    let mut p = open_on(cx, host, Provider::Codex, LinkState::Starting, demo::attached("", 2));
    p.core(LinkState::Up);
    assert_eq!(p.phase(), Phase::Live(2));
    p.view.update(p.cx, |view, cx| view.on_exit(1, Some(1), true, cx));
    assert_eq!(p.phase(), Phase::Live(2));
    p.view.update(p.cx, |view, cx| view.on_exit(2, Some(1), true, cx));
    assert_eq!(p.phase(), Phase::Ended);
    p.view.update(p.cx, |view, cx| view.retry_full_access(cx));
    p.cx.run_until_parked();
    let starts = p.host.calls_of(cmd::ENSURE_CODEX_SESSION);
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[1]["sandbox"], "danger-full-access");
    assert_eq!(starts[1]["resume"], starts[0]["resume"]);
}

#[gpui::test]
fn a_refusal_that_crossed_the_clis_install_starts_again_once(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Starting, demo::attached("", 1));
    p.tell(crate::status::event::CLI_STATUS, cli("downloading", None, 99, None));
    p.host.fail(cmd::ENSURE_CODEX_SESSION, Some("not started: Luna has not installed this CLI yet"));
    p.host.answer(crate::status::cmd::CLI_STATUS, cli("idle", Some("0.130.0"), 0, None));
    p.core(LinkState::Up);
    p.settle();
    assert_eq!(p.host.calls_of(cmd::ENSURE_CODEX_SESSION).len(), 2, "asked again once the copy was in");
    assert_eq!(p.phase(), Phase::Ended, "and not again after that");
}

/// The status asked on a refusal can be older than an install event the
/// status bar took while it was on its way: the event wins, and the pane
/// starts rather than wait for a download that is over.
#[gpui::test]
fn a_status_answer_older_than_the_install_event_does_not_hold_the_pane(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Starting, demo::attached("", 1));
    p.host.fail(cmd::ENSURE_CODEX_SESSION, Some("not started: Luna has not installed this CLI yet"));
    p.host.defer(crate::status::cmd::CLI_STATUS);
    p.core(LinkState::Up);
    p.host.fail(cmd::ENSURE_CODEX_SESSION, None);
    p.host.answer(cmd::ENSURE_CODEX_SESSION, demo::attached("", 2));
    p.tell(crate::status::event::CLI_STATUS, cli("idle", Some("0.130.0"), 0, None));
    assert!(p.host.resolve(crate::status::cmd::CLI_STATUS, Ok(cli("downloading", None, 99, None))));
    p.cx.run_until_parked();
    assert_eq!(p.phase(), Phase::Live(2));
    let bar = p.view.read_with(p.cx, |v, cx| v.cli(cx).and_then(|s| s.version.clone()));
    assert_eq!(bar.as_deref(), Some("0.130.0"), "the status bar keeps the newer status");
}

/// A pane put out of sight while its refusal was answered (a sign-in window
/// closed, a chat moved off the board) is not started out of sight, though
/// the copy came in meanwhile; shown again, it starts.
#[gpui::test]
fn a_pane_out_of_sight_when_its_refusal_is_answered_starts_only_once_shown(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Starting, demo::attached("", 1));
    p.host.fail(cmd::ENSURE_CODEX_SESSION, Some("not started: Luna has not installed this CLI yet"));
    p.host.defer(crate::status::cmd::CLI_STATUS);
    p.core(LinkState::Up);
    p.view.update(p.cx, |v, cx| v.set_shown(false, cx));
    p.host.fail(cmd::ENSURE_CODEX_SESSION, None);
    p.host.answer(cmd::ENSURE_CODEX_SESSION, demo::attached("", 2));
    assert!(p.host.resolve(crate::status::cmd::CLI_STATUS, Ok(cli("idle", Some("0.130.0"), 0, None))));
    p.cx.run_until_parked();
    assert_eq!((p.phase(), p.host.calls_of(cmd::ENSURE_CODEX_SESSION).len()), (Phase::ForCli, 1));
    p.view.update(p.cx, |v, cx| v.set_shown(true, cx));
    p.cx.run_until_parked();
    assert_eq!(p.phase(), Phase::Live(2));
}

/// The core refusing for want of a version while the status bar has one (a
/// copy damaged since its install) ends the pane after a bounded number of
/// starts, not in a loop of them.
#[gpui::test]
fn a_core_without_the_version_the_bar_shows_ends_the_pane_without_looping(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Codex, LinkState::Starting, demo::attached("", 1));
    p.tell(crate::status::event::CLI_STATUS, cli("idle", Some("0.130.0"), 0, None));
    p.host.fail(cmd::ENSURE_CODEX_SESSION, Some("not started: Luna's copy of this CLI is damaged"));
    p.host.answer(crate::status::cmd::CLI_STATUS, cli("idle", None, 0, None));
    p.core(LinkState::Up);
    p.settle();
    assert_eq!(p.phase(), Phase::Ended);
    assert_eq!(p.host.calls_of(cmd::ENSURE_CODEX_SESSION).len(), 3, "the first start and two more");
    assert!(p.screen().iter().any(|l| l.contains("is damaged")), "{:?}", p.screen());
}

/// The core is found, replaced, found again: the pane waits and says so,
/// never that the core is not running, and starts once it is up.
#[gpui::test]
fn the_pane_waits_for_the_core_and_starts_again_in_the_next(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Claude, LinkState::Starting, demo::attached("", 1));
    let said = |p: &mut Pane| p.view.read_with(p.cx, |v, cx| v.waiting(cx));
    assert!(said(&mut p).unwrap().starts_with("Waiting for Luna's core"));
    p.core(LinkState::Up);
    assert_eq!(p.phase(), Phase::Live(1));
    assert_eq!(said(&mut p), None);
    p.output(b"first run");
    // Replaced: it waits, and keys go nowhere meanwhile.
    p.core(LinkState::Starting);
    assert_eq!(p.phase(), Phase::Waiting);
    let replacing = said(&mut p).unwrap();
    assert!(replacing.contains("being replaced") && !replacing.contains("not running"), "{replacing}");
    p.cx.simulate_input("lost");
    assert_eq!(p.take(), "");
    p.host.answer(cmd::ENSURE_CLAUDE_SESSION, demo::attached("", 2));
    p.core(LinkState::Up);
    p.settle();
    assert_eq!(p.phase(), Phase::Live(2));
    assert_eq!(p.host.calls_of(cmd::ENSURE_CLAUDE_SESSION).len(), 2);
    assert!(!p.shows("first run"), "a start in the new core begins on a clean grid");
    // Down or of another build: it still waits.
    p.core(LinkState::Down);
    assert!(said(&mut p).unwrap().starts_with("Waiting for Luna's core"));
}

/// Focus follows the window's activation and the pane's own focus, as the
/// page's terminal does, each report a write of its own.
#[gpui::test]
fn focus_is_reported_to_a_program_that_asks(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.cx.deactivate_window();
    p.output(b"\x1b[?1004h");
    p.cx.update(|window, _| window.activate_window());
    p.cx.run_until_parked();
    p.cx.deactivate_window();
    p.cx.run_until_parked();
    p.cx.update(|window, _| window.activate_window());
    p.cx.run_until_parked();
    p.cx.update(|window, cx| window.blur(cx));
    p.cx.run_until_parked();
    let view = p.view.clone();
    p.cx.update(|window, cx| {
        let handle = view.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    p.cx.run_until_parked();
    let writes: Vec<Value> = p.host.sends_of(cmd::WRITE_SESSION);
    assert_eq!(writes.iter().map(|w| w["data"].as_str().unwrap()).collect::<Vec<_>>(), ["\x1b[I", "\x1b[O", "\x1b[I", "\x1b[O", "\x1b[I"]);
}

#[gpui::test]
fn color_queries_are_answered_from_the_theme(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"\x1b]11;?\x07");
    let reply = p.take();
    assert!(reply.contains("rgb:fbfb/f1f1/c7c7"), "the light ground: {reply:?}");
}

const DARK: &str = "\x1b[?997;1n";
const LIGHT: &str = "\x1b[?997;2n";

/// The theme's reports since the last take: each a write of its own on the
/// reply lane, with nothing else among them.
fn theme_reports(p: &mut Pane) -> Vec<String> {
    let sent = p.take_all();
    assert!(sent.iter().all(|w| w["reply"] == true && w["data"].as_str().unwrap().starts_with("\x1b[?997;")), "{sent:?}");
    sent.iter().map(|w| w["data"].as_str().unwrap().to_owned()).collect()
}

/// `f` on the window's theme, as the theme button and the system move it.
fn theme(p: &mut Pane, f: impl FnOnce(&mut crate::models::Shell, &mut gpui::Context<crate::models::Shell>)) {
    let shell = p.view.read_with(p.cx, |v, _| v.models.shell.clone());
    shell.update(p.cx, f);
    p.cx.run_until_parked();
}

fn cycle(p: &mut Pane) {
    theme(p, |s, cx| {
        s.cycle(cx);
    });
}

/// A program that asked (mode 2031) hears of each change of light and dark
/// once, whoever made it, and of nothing else; one that did not ask, or
/// asked no more, hears nothing.
fn follows_the_theme(cx: &mut TestAppContext, provider: Provider) {
    let mut p = open_with(cx, provider, LinkState::Up, demo::attached("", 1));
    cycle(&mut p); // Light to dark.
    assert!(theme_reports(&mut p).is_empty(), "never asked");
    p.output(b"\x1b[?2031h");
    assert!(theme_reports(&mut p).is_empty(), "nothing changed since: it asks for the colors itself");
    cycle(&mut p); // To the system's, which is light.
    assert_eq!(theme_reports(&mut p), [LIGHT]);
    theme(&mut p, |s, cx| s.set_system_dark(true, cx));
    assert_eq!(theme_reports(&mut p), [DARK]);
    theme(&mut p, |s, cx| {
        s.set_system_dark(true, cx);
        s.set_active(false, cx);
        s.set_active(true, cx);
        cx.notify();
    });
    assert!(theme_reports(&mut p).is_empty(), "the same theme");
    theme(&mut p, |s, cx| s.set_system_dark(false, cx));
    assert_eq!(theme_reports(&mut p), [LIGHT]);
    cycle(&mut p); // From the system's light to light.
    assert!(theme_reports(&mut p).is_empty(), "another choice, the same colors");
    // Off, as while an editor has the terminal, and by a full reset.
    for off in ["\x1b[?2031l", "\x1b[?2031h\x1bc"] {
        p.output(off.as_bytes());
        cycle(&mut p);
        theme(&mut p, |s, cx| s.set_system_dark(true, cx));
        theme(&mut p, |s, cx| s.set_system_dark(false, cx));
        assert!(theme_reports(&mut p).is_empty(), "{off:?}");
    }
}

#[gpui::test]
fn a_claude_chat_hears_of_each_theme_change_once_if_it_asked(cx: &mut TestAppContext) {
    follows_the_theme(cx, Provider::Claude);
}

/// Codex 0.179.0 does not ask in Luna (docs/cli-compatibility.md); one that
/// does is told the same way.
#[gpui::test]
fn a_codex_chat_hears_of_each_theme_change_once_if_it_asked(cx: &mut TestAppContext) {
    follows_the_theme(cx, Provider::Codex);
}

/// A theme changed while no pane was attached is told as one attaches, by the
/// modes the core kept; a session whose mode is off is told nothing.
#[gpui::test]
fn a_theme_changed_while_detached_is_told_once_at_the_attach(cx: &mut TestAppContext) {
    let mut p = open_with(cx, Provider::Claude, LinkState::Up, demo::attached_at("OLD", 1, 3, "\x1b[?2031h"));
    p.settle();
    assert_eq!(theme_reports(&mut p), [LIGHT], "attached: what it was told before is not known");
    p.core(LinkState::Starting);
    cycle(&mut p);
    cycle(&mut p);
    theme(&mut p, |s, cx| s.set_system_dark(true, cx));
    assert!(theme_reports(&mut p).is_empty(), "nobody to tell");
    p.core(LinkState::Up);
    p.settle();
    assert_eq!(theme_reports(&mut p), [DARK]);
    p.reattach(demo::attached_at("\x1b[?2031h", 1, 8, "\x1b[?2031l"));
    cycle(&mut p);
    assert_eq!(p.phase(), Phase::Live(1));
    assert!(theme_reports(&mut p).is_empty(), "off as of the backlog's end");
}

/// A core too old to keep the mode: the backlog's own word on it, if it still
/// has one.
#[gpui::test]
fn an_older_core_leaves_the_theme_mode_to_the_backlog(cx: &mut TestAppContext) {
    for (backlog, told) in [("\x1b[?2031hOLD", vec![LIGHT]), ("OLD", vec![]), ("\x1b[?2031hOLD\x1b[?2031l", vec![])] {
        let mut p = open_with(cx, Provider::Claude, LinkState::Starting, demo::attached(backlog, 7));
        p.host.answer(cmd::SESSION_MODES, json!("\x1b[?2004h"));
        p.core(LinkState::Up);
        p.settle();
        assert_eq!(p.phase(), Phase::Live(7));
        assert_eq!(theme_reports(&mut p), told, "{backlog:?}");
    }
}

/// The query (`CSI ? 996 n`) is answered with or without the mode, in its place
/// among the other answers; a replayed one is not, and one that crosses the
/// backlog's end is, once.
#[gpui::test]
fn the_theme_query_is_answered_live_and_never_from_a_backlog(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"\x1b[?996n\x1b[c\x1b[?9");
    p.output(b"96n");
    let replies = p.take_all();
    assert!(replies.iter().all(|r| r["reply"] == true), "{replies:?}");
    assert_eq!(replies.iter().map(|r| r["data"].as_str().unwrap()).collect::<Vec<_>>(), [LIGHT, "\x1b[?6c", LIGHT]);
    cycle(&mut p);
    p.output(b"\x1b[?996n");
    assert_eq!(theme_reports(&mut p), [DARK]);

    let backlog = "\x1b[?996nOLD\x1b[?99";
    p.reattach(demo::attached_at(backlog, 1, backlog.len() as u64, ""));
    assert!(theme_reports(&mut p).is_empty(), "answered when it was new");
    assert!(p.host.output_at("s1", b"6n", Some(backlog.len() as u64)));
    p.settle();
    assert_eq!(theme_reports(&mut p), [DARK]);
}

/// The next program in the same pane has asked for nothing yet.
#[gpui::test]
fn a_program_started_after_an_exit_hears_nothing_the_one_before_asked_for(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"\x1b[?2031h");
    p.tell(event::PTY_EXIT, json!({ "id": "s1", "code": 0, "generation": 1 }));
    assert_eq!(p.phase(), Phase::Ended);
    p.reattach(demo::attached("", 2));
    assert_eq!(p.phase(), Phase::Live(2));
    cycle(&mut p);
    assert!(theme_reports(&mut p).is_empty());
    p.output(b"\x1b[?2031h");
    cycle(&mut p);
    assert_eq!(theme_reports(&mut p), [LIGHT]);
}

/// Inside a synchronized update the theme's query and mode are taken as they
/// are read; the other queries wait until it is drawn.
#[gpui::test]
fn the_theme_query_and_mode_count_inside_a_synchronized_update(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"\x1b[?2026h\x1b[c\x1b[?996n\x1b[?2031h\x1b[?2026l");
    let replies: Vec<Value> = p.take_all().into_iter().map(|w| w["data"].clone()).collect();
    assert_eq!(replies, [LIGHT, "\x1b[?6c"]);
    cycle(&mut p);
    assert_eq!(theme_reports(&mut p), [DARK]);
}

/// A report the host refused goes with the window's next change of any kind.
#[gpui::test]
fn a_refused_theme_report_goes_again(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"\x1b[?2031h");
    p.host.refuse(cmd::WRITE_SESSION, 1);
    cycle(&mut p);
    assert!(theme_reports(&mut p).is_empty());
    theme(&mut p, |s, cx| s.set_active(false, cx));
    assert_eq!(theme_reports(&mut p), [DARK]);
    theme(&mut p, |s, cx| s.set_active(true, cx));
    assert!(theme_reports(&mut p).is_empty());
}

/// Replies to the program's queries go as replies, which the core does not
/// count as a person typing; keys do not.
#[gpui::test]
fn replies_go_on_their_own_lane(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"\x1b[c\x1b]10;?\x07\x1b[14t");
    let replies = p.take_all();
    assert_eq!(replies.len(), 3, "{replies:?}");
    assert!(replies.iter().all(|r| r["reply"] == true), "{replies:?}");
    p.cx.simulate_input("k");
    assert_eq!(p.take_all(), vec![json!({ "id": "s1", "data": "k" })]);
}

/// AltGr comes as Ctrl+Alt: its text is typed, never taken for a control
/// key (AltGr+Space as ESC NUL).
#[gpui::test]
fn altgr_text_is_typed_not_sent_as_ctrl_alt(cx: &mut TestAppContext) {
    let mut p = open(cx);
    let altgr = Modifiers { control: true, alt: true, ..Modifiers::default() };
    for (key, text) in [("space", "\u{a0}"), ("e", "\u{20ac}")] {
        let keystroke = Keystroke { modifiers: altgr, key: key.into(), key_char: Some(text.into()) };
        p.cx.simulate_event(KeyDownEvent { keystroke, is_held: false, prefer_character_input: true });
        assert_eq!(p.take(), "", "{key}: left to the text input");
        // Which then types it.
        p.cx.simulate_input(text);
        assert_eq!(p.take(), text);
    }
}

/// A size the host refused is not taken for sent: it goes again a moment
/// later.
#[gpui::test]
fn a_refused_size_is_sent_again(cx: &mut TestAppContext) {
    let p = open(cx);
    let before = p.resizes().len();
    p.host.refuse(cmd::RESIZE_SESSION, 1);
    p.cx.simulate_resize(size(px(500.), px(300.)));
    p.cx.run_until_parked();
    assert_eq!(p.resizes().len(), before, "refused, so not sent");
    p.cx.executor().advance_clock(super::RESIZE_RETRY);
    p.cx.run_until_parked();
    let after = p.resizes();
    assert_eq!(after.len(), before + 1, "{after:?}");
    let g = p.view.read_with(p.cx, |v, _| v.geom());
    assert_eq!(after.last().unwrap()["cols"].as_u64(), Some(g.cols as u64));
}

/// Output past the pane's bound is dropped rather than held, and the pane
/// says how much in a line of its own.
///
/// The parser says what it dropped as soon as it has caught up, so one that
/// outpaces the attach's sending would say it between two chunks, and the
/// chunks after would scroll it off the screen. The parser is held on its own
/// thread, by a job that tells when it has started and waits to be let go,
/// until the whole attach is queued behind it: it then parses all of it
/// without a moment of being caught up before the end.
#[gpui::test]
fn output_past_the_bound_is_dropped_and_said(cx: &mut TestAppContext) {
    use std::sync::mpsc::channel;
    let mut p = open_with(cx, Provider::Claude, LinkState::Starting, demo::attached("", 1));
    p.view.update(p.cx, |v, cx| v.start(cx));
    let (held, holding) = channel();
    let (go, gate) = channel::<()>();
    p.view.read_with(p.cx, |p, _| {
        p.parser().mark(move || {
            let _ = held.send(());
            let _ = gate.recv();
        })
    });
    // Past its own look at what was dropped, which is nothing yet.
    holding.recv().expect("the parser took the job");
    let chunk = "x".repeat(64 << 10);
    for _ in 0..(super::parser::OUTPUT_MAX / chunk.len() + 4) {
        assert!(p.host.output("s1", chunk.as_bytes()), "still routed");
    }
    p.cx.run_until_parked();
    go.send(()).expect("the parser waits");
    p.settle();
    assert_eq!(p.phase(), Phase::Live(1));
    assert!(p.shows("[dropped 256 KB of output: the pane fell behind]"), "{:?}", p.screen());
    // Parsed, so the room is back.
    p.output(b"\r\nafter");
    assert!(p.shows("after"));
}

/// A synchronized update (2026) left open is drawn at its deadline, and at
/// once before the pane's own notice; one that buffers too much is drawn
/// without waiting for its end.
#[gpui::test]
fn an_unfinished_synchronized_update_does_not_hold_the_pane(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"\x1b[?2026hHALF");
    assert!(!p.shows("HALF"), "held while the frame is open");
    std::thread::sleep(std::time::Duration::from_millis(300));
    p.settle();
    assert!(p.shows("HALF"), "drawn at the deadline");
    p.output(b"\x1b[?2026h\r\nPART");
    p.tell(event::PTY_EXIT, json!({ "id": "s1", "code": 0, "generation": 1 }));
    p.settle();
    assert!(p.shows("PART") && p.shows("[session exited]"), "{:?}", p.screen());
}

#[gpui::test]
fn a_synchronized_update_past_its_bound_is_drawn_without_its_end(cx: &mut TestAppContext) {
    let mut p = open(cx);
    let mut big = b"\x1b[?2026h".to_vec();
    big.extend(std::iter::repeat_n(b'y', super::parser::SYNC_MAX + 8192));
    p.output(&big);
    assert!(p.shows("yyyy"), "drawn past the bound without its end");
}

/// Until the frame that is owed has read the grid, output is not compared,
/// not even output that puts the screen back as the last frame shows it.
#[gpui::test]
fn output_is_not_compared_while_a_frame_is_owed(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"one");
    let view = p.view.clone();
    p.cx.update(|window, cx| {
        view.update(cx, |pane, cx| {
            for text in [b"\rtwo", b"\rone"] {
                pane.parser().feed(text);
                pane.parser().settle();
                pane.on_msgs(vec![super::parser::UiMsg::Wake], window, cx);
                assert!(pane.drawn.borrow().owed);
            }
        });
    });
}

#[gpui::test]
fn an_idle_pane_draws_nothing(cx: &mut TestAppContext) {
    let mut p = open(cx);
    p.output(b"$ ");
    let before = p.view.read_with(p.cx, |v, _| v.renders);
    p.cx.executor().advance_clock(std::time::Duration::from_secs(60));
    p.cx.run_until_parked();
    assert_eq!(p.view.read_with(p.cx, |v, _| v.renders), before, "no blink, no timer");
    p.output(b"x");
    assert!(p.view.read_with(p.cx, |v, _| v.renders) > before, "output draws");
}

/// The repaint nudge: a CLI that sees both of its sizes at once finds its own
/// unchanged and paints nothing, and the pane, its viewport just cleared,
/// stays blank.
mod nudge {
    use super::super::{NUDGE, REPAINT_WAIT};
    use super::*;
    use gpui::AppContext;
    use std::cell::RefCell;
    use std::time::Duration;

    thread_local! {
        /// The pane's own warnings, on a test's own thread, where it runs.
        static WARNED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    struct Warnings;

    impl log::Log for Warnings {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            metadata.level() == log::Level::Warn
        }
        fn log(&self, record: &log::Record) {
            if self.enabled(record.metadata()) && record.module_path() == Some("luna_window::term") {
                WARNED.with_borrow_mut(|w| w.push(record.args().to_string()));
            }
        }
        fn flush(&self) {}
    }

    /// A pane on a chat in an environment, attached again with `modes`, the
    /// clock not moved since; its rows and the sizes sent before.
    fn attached<'a>(cx: &'a mut TestAppContext, modes: &str) -> (Pane<'a>, usize, usize) {
        let host = guest();
        let mut p = open_on(cx, host, Provider::Claude, LinkState::Up, demo::attached("", 1));
        let (full, before) = (p.screen().len(), p.resizes().len());
        p.attach(demo::attached_at("OLD SCREEN", 7, 100, modes));
        assert!(p.screen().iter().all(String::is_empty), "blank until the CLI paints");
        WARNED.take();
        (p, full, before)
    }

    /// An environment's host; warnings are kept from here on.
    fn guest() -> Arc<FakeHost> {
        static LOGGER: std::sync::Once = std::sync::Once::new();
        LOGGER.call_once(|| {
            log::set_logger(&Warnings).expect("no other logger in the tests");
            log::set_max_level(log::LevelFilter::Warn);
        });
        let host = FakeHost::new();
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        host.reconnect(1);
        host
    }

    fn rows(host: &FakeHost, before: usize) -> Vec<usize> {
        host.sends_of(cmd::RESIZE_SESSION)[before..].iter().map(|r| r["rows"].as_u64().unwrap() as usize).collect()
    }

    /// With the terminal let go of (bracketed paste off), as for the person's
    /// editor, a screen left empty is no fault: the row goes back by time.
    #[gpui::test]
    fn the_frame_after_a_reattach_does_not_cut_it_short(cx: &mut TestAppContext) {
        let (mut p, full, before) = attached(cx, "");
        assert_eq!(rows(&p.host, before), [full, full - 1], "the row went back with the next frame");
        p.wait(NUDGE);
        assert_eq!(rows(&p.host, before), [full, full - 1, full]);
        p.wait(REPAINT_WAIT * 2);
        assert_eq!(rows(&p.host, before).len(), 3);
        assert!(WARNED.take().is_empty());
    }

    #[gpui::test]
    fn the_row_goes_back_once_the_cli_has_erased_its_screen(cx: &mut TestAppContext) {
        let (mut p, full, before) = attached(cx, "\x1b[?2004h");
        p.wait(NUDGE * 4);
        // A busy chat's small updates over a blank screen are no repaint.
        p.output(b"\x1b[5;1H\x1b[Kworking");
        p.wait(Duration::from_secs(1));
        assert_eq!(rows(&p.host, before), [full, full - 1], "held for a CLI yet to look");
        p.output(b"\x1b[2J");
        assert_eq!(rows(&p.host, before), [full, full - 1, full]);
        p.wait(REPAINT_WAIT * 2);
        assert_eq!(rows(&p.host, before).len(), 3);
        assert!(WARNED.take().is_empty());

        // One quick to erase does not cut the least time short.
        let before = p.resizes().len();
        p.attach(demo::attached_at("OLD SCREEN", 7, 200, "\x1b[?2004h"));
        p.output(b"\x1b[2J");
        assert_eq!(rows(&p.host, before), [full, full - 1]);
        p.wait(NUDGE);
        assert_eq!(rows(&p.host, before), [full, full - 1, full]);
    }

    #[gpui::test]
    fn a_cli_that_paints_nothing_gets_its_row_back_and_one_line_in_the_log(cx: &mut TestAppContext) {
        let (mut p, full, before) = attached(cx, "\x1b[?2004h");
        p.wait(NUDGE);
        p.wait(REPAINT_WAIT);
        assert_eq!(rows(&p.host, before), [full, full - 1, full]);
        p.wait(REPAINT_WAIT * 4);
        assert_eq!(rows(&p.host, before).len(), 3, "asked once");
        assert_eq!(WARNED.take(), ["ensure_claude_session s1: reattached, but no full repaint seen within 5s"]);
    }

    /// A board builds the pane it gives the keyboard before it draws it, so
    /// the attach may be through before the pane has a size to take a row of.
    #[gpui::test]
    fn a_pane_attached_before_it_was_ever_drawn_is_nudged_as_it_is(cx: &mut TestAppContext) {
        let host = guest();
        let answer = demo::attached_at("OLD SCREEN", 7, 100, "\x1b[?2004h");
        let (mailbox, models) = models_on(cx, &host, Provider::Claude, LinkState::Up, answer);
        let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
        let view = cx.update(|window, cx| cx.new(|cx| TermPane::new(models, spec(Provider::Claude), window, cx)));
        cx.run_until_parked();
        let mut p = Pane { host, mailbox, view, cx, seen: 0, revision: 1 };
        p.settle();
        assert_eq!(p.phase(), Phase::Live(7));
        p.wait(REPAINT_WAIT * 2);
        assert!(rows(&p.host, 0).is_empty(), "no size to send yet");
        assert!(WARNED.take().is_empty());

        let view = p.view.clone();
        p.cx.update(|window, cx| window.replace_root(cx, |_, _| Holder(view)));
        p.cx.run_until_parked();
        let full = p.screen().len();
        assert_eq!(rows(&p.host, 0), [full - 1], "the first size is a row less");
        assert_eq!(p.host.sends_of(cmd::RESIZE_SESSION)[0]["reattach"], json!([7, 100]));
        p.wait(NUDGE);
        assert_eq!(rows(&p.host, 0), [full - 1], "held for a CLI yet to look");
        p.output(b"\x1b[2J");
        assert_eq!(rows(&p.host, 0), [full - 1, full]);
    }

    struct Holder(Entity<TermPane>);

    impl gpui::Render for Holder {
        fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            use gpui::{ParentElement, Styled};
            gpui::div().size_full().child(self.0.clone())
        }
    }

    /// The window before may have gone with its row less still there.
    #[gpui::test]
    fn a_session_found_a_row_short_is_made_shorter_still(cx: &mut TestAppContext) {
        let (mut p, full, _) = attached(cx, "");
        p.wait(NUDGE);
        let before = p.resizes().len();
        let cols = p.resizes()[0]["cols"].clone();
        let mut answer = demo::attached_at("OLD SCREEN", 7, 200, "");
        answer["parts"] = json!([{ "end": 200, "rows": full - 1, "cols": cols }]);
        p.reattach(answer);
        assert_eq!(rows(&p.host, before), [full, full - 2, full]);
    }

    /// Another coordinator speaks for the same session: whether the row less
    /// got there is not known.
    #[gpui::test]
    fn a_nudge_cut_by_another_line_starts_again_on_it(cx: &mut TestAppContext) {
        let (mut p, full, before) = attached(cx, "\x1b[?2004h");
        *p.host.coordinator.lock().unwrap() = Some(("b".repeat(32), 1));
        p.view.update(p.cx, |pane, cx| pane.reconcile(cx));
        p.cx.run_until_parked();
        assert_eq!(rows(&p.host, before), [full, full - 1, full - 2]);
        p.wait(NUDGE);
        assert_eq!(rows(&p.host, before).len(), 3, "held for the CLI here too");
        p.output(b"\x1b[2J");
        assert_eq!(rows(&p.host, before), [full, full - 1, full - 2, full]);
        assert!(WARNED.take().is_empty());
    }

    #[gpui::test]
    fn no_erase_is_waited_for_in_a_windows_console_or_a_sign_in(cx: &mut TestAppContext) {
        let (p, ..) = attached(cx, "\x1b[?2004h");
        let mut waits = |f: fn(&mut TermPane)| {
            p.view.update(p.cx, |pane, _| {
                f(pane);
                pane.erases_on_resize()
            })
        };
        assert!(waits(|_| ()));
        assert!(!waits(|pane| pane.login_scope = Some(pane.scope.clone())));
        p.host.session_paths_as(crate::SessionPaths::ThisPc);
        let here = p.view.update(p.cx, |pane, _| {
            pane.login_scope = None;
            pane.scope = crate::host::Attachment::capture(&pane.models.host);
            pane.erases_on_resize()
        });
        assert_eq!(here, !cfg!(windows));
    }

    /// The board may let a pane go at any time.
    #[gpui::test]
    fn a_pane_let_go_of_gives_the_row_back(cx: &mut TestAppContext) {
        let (p, full, before) = attached(cx, "\x1b[?2004h");
        let Pane { host, view, cx, .. } = p;
        let gone = view.downgrade();
        drop(view);
        cx.update(|window, cx| window.replace_root(cx, |_, _| gpui::Empty));
        cx.run_until_parked();
        // The frame that held it is gone: its state goes with the next update.
        cx.update(|_, _| ());
        cx.run_until_parked();
        assert!(gone.upgrade().is_none());
        assert_eq!(rows(&host, before), [full, full - 1, full]);
        assert!(WARNED.take().is_empty());
    }
}
