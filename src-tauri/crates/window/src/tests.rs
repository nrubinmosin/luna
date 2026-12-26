//! The window over a fake host, on GPUI's test platform: what the host says
//! reaches the models and the views showing them, and only those redraw;
//! the theme follows the button and the system; the banner's Restart asks
//! the host.

use crate::demo::{self, FakeHost};
use crate::dto::{CoreState, LinkState, ThemePref};
use crate::host::{Mailbox, cmd, event, mailbox};
use crate::models::Models;
use crate::root::LunaWindow;
use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::json;
use std::sync::Arc;

struct Fixture<'a> {
    host: Arc<FakeHost>,
    mailbox: Mailbox,
    models: Models,
    view: Entity<LunaWindow>,
    cx: &'a mut VisualTestContext,
    /// The revision of the last state told.
    revision: u64,
}

/// The window as `run` makes it, on the test platform, its core first
/// answered as `first`.
fn open(cx: &mut TestAppContext, theme: ThemePref, first: CoreState) -> Fixture<'_> {
    let host = FakeHost::new();
    host.answer(cmd::CORE_STATE, serde_json::to_value(first).unwrap());
    let (mailbox, inbox) = mailbox();
    let models = cx.update(|cx| crate::start(host.clone(), inbox, theme, cx));
    let window_models = models.clone();
    let (view, cx) = cx.add_window_view(move |window, cx| LunaWindow::new(window_models, window, cx));
    cx.run_until_parked();
    Fixture { host, mailbox, models, view, cx, revision: 0 }
}

fn state(state: LinkState) -> CoreState {
    CoreState { state, core: (state != LinkState::Starting).then(demo::core), error: None, revision: 0, ..Default::default() }
}

fn at(link: LinkState, revision: u64) -> CoreState {
    CoreState { revision, ..state(link) }
}

impl Fixture<'_> {
    /// Tells the window a state, a revision newer than the last.
    fn tell(&mut self, link: CoreState) {
        self.revision += 1;
        self.tell_at(CoreState { revision: self.revision, ..link });
    }

    /// Tells the window a state with the revision it has.
    fn tell_at(&mut self, link: CoreState) {
        assert!(self.mailbox.event(event::CORE_STATE, serde_json::to_value(link).unwrap()));
        self.cx.run_until_parked();
    }

    fn link(&mut self) -> LinkState {
        self.models.core.read_with(self.cx, |c, _| c.link().state)
    }

    /// Renders so far of the title bar, the banner and the board.
    fn renders(&mut self) -> (usize, usize, usize) {
        self.view.read_with(self.cx, |v, cx| (v.title_bar.read(cx).renders, v.banner.read(cx).renders, v.board.read(cx).renders))
    }

    fn dark(&mut self) -> bool {
        self.models.shell.read_with(self.cx, |s, _| s.dark())
    }
}

#[gpui::test]
fn the_first_answer_and_every_event_reach_the_core_model(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::Light, state(LinkState::Starting));
    assert_eq!(f.host.calls_of(cmd::CORE_STATE).len(), 1, "the window asks once, at start");
    assert_eq!(f.link(), LinkState::Starting);

    f.tell(state(LinkState::Up));
    assert_eq!(f.link(), LinkState::Up);
    assert!(f.models.core.read_with(f.cx, |c, _| c.was_up()));

    // An event the window has no use for, or one it cannot read, changes
    // nothing and stops nothing.
    assert!(f.mailbox.event("pty://output", json!({ "id": "x" })));
    assert!(f.mailbox.event(event::CORE_STATE, json!({ "state": "sideways" })));
    f.cx.run_until_parked();
    assert_eq!(f.link(), LinkState::Up);
    f.tell(state(LinkState::Down));
    assert_eq!(f.link(), LinkState::Down);
}

/// The window busy while the core comes up: the answer to `core_state`,
/// asked at start, lands after the events that followed it, and must not
/// put the older state back.
#[gpui::test]
fn an_answer_older_than_an_event_is_dropped(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::Light, state(LinkState::Starting));
    f.host.answer(cmd::CORE_STATE, serde_json::to_value(at(LinkState::Starting, 1)).unwrap());
    f.cx.update(|_, cx| {
        f.models.ask_core_state(cx);
        // Taken before the answer's task gets to run.
        crate::models::on_event(&f.models, event::CORE_STATE, serde_json::to_value(at(LinkState::Up, 2)).unwrap(), cx);
    });
    f.cx.run_until_parked();
    assert_eq!(f.link(), LinkState::Up);
    // An answer newer than the last event stands.
    f.host.answer(cmd::CORE_STATE, serde_json::to_value(at(LinkState::Starting, 3)).unwrap());
    f.cx.update(|_, cx| f.models.ask_core_state(cx));
    f.cx.run_until_parked();
    assert_eq!(f.link(), LinkState::Starting);
}

/// A state sent before a newer one but come after it (corelink.rs emits
/// outside its lock) is dropped: the banner does not go back to `down` over
/// a core that is up.
#[gpui::test]
fn an_event_older_than_the_last_taken_is_dropped(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::Light, state(LinkState::Starting));
    f.tell_at(at(LinkState::Up, 5));
    let before = f.renders();
    f.tell_at(at(LinkState::Down, 4));
    assert_eq!(f.link(), LinkState::Up);
    assert_eq!(f.renders(), before, "nothing redraws for it");
    // A newer revision of what is shown already is no change to draw.
    f.tell_at(at(LinkState::Up, 6));
    assert_eq!(f.renders(), before);
    f.tell_at(at(LinkState::Down, 7));
    assert_eq!(f.link(), LinkState::Down);
}

#[gpui::test]
fn work_handed_to_the_window_runs_on_its_thread_in_order(cx: &mut TestAppContext) {
    let f = open(cx, ThemePref::Light, state(LinkState::Up));
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    for i in 0..3 {
        let seen = seen.clone();
        assert!(f.mailbox.run_on_ui(move || seen.lock().unwrap().push(i)));
    }
    f.cx.run_until_parked();
    assert_eq!(*seen.lock().unwrap(), vec![0, 1, 2]);
}

#[gpui::test]
fn a_core_state_redraws_the_banner_and_nothing_else(cx: &mut TestAppContext) {
    let down = |why: &str| CoreState { state: LinkState::Down, core: None, error: Some(why.into()), revision: 0, ..Default::default() };
    let mut f = open(cx, ThemePref::Light, down("pipe closed: a"));
    let (bar, banner, board) = f.renders();
    assert!(bar >= 1 && banner >= 1 && board >= 1, "drawn once at least");

    f.tell(down("pipe closed: b"));
    let after = f.renders();
    assert!(after.1 > banner, "the banner shows the change");
    assert_eq!((after.0, after.2), (bar, board), "the cached title bar and board are reused");

    // The same state again is no change at all.
    f.tell(down("pipe closed: b"));
    assert_eq!(f.renders(), after);

    // Up: the banner goes, and the board, given its room, lays out again;
    // the title bar still does not.
    f.tell(state(LinkState::Up));
    let up = f.renders();
    assert!(up.1 > after.1);
    assert_eq!(up.0, bar);
}

/// A frame that reuses the cached title bar still has its drag area and
/// window buttons as the window's control areas (title_bar.rs, `Controls`):
/// gpui carries none over from the frame that painted them, and Windows'
/// hit-test, finding none, sent a click on close to the client area, where
/// it only took the keyboard off the terminal.
#[gpui::test]
fn the_window_controls_stay_control_areas_in_a_frame_that_reuses_the_bar(cx: &mut TestAppContext) {
    use gpui::WindowControlArea::{Close, Drag, Max, Min};
    let down = |why: &str| CoreState { state: LinkState::Down, core: None, error: Some(why.into()), revision: 0, ..Default::default() };
    let mut f = open(cx, ThemePref::Light, down("pipe closed: a"));
    let controls = f.view.read_with(f.cx, |v, cx| v.title_bar.read(cx).controls.clone());
    let laid = controls.laid();
    let areas: Vec<_> = laid.iter().map(|&(area, _)| area).collect();
    assert_eq!(areas, if cfg!(target_os = "macos") { vec![Drag] } else { vec![Drag, Min, Max, Close] });
    // Where each button is drawn, as far as the build records it (selectors
    // are debug builds' only; CI's Windows tests run in release).
    #[cfg(debug_assertions)]
    for (selector, area) in [("window-min", Min), ("window-max", Max), ("window-close", Close)] {
        let at = laid.iter().find(|&&(a, _)| a == area).map(|&(_, b)| b);
        assert_eq!(at, f.cx.debug_bounds(selector), "{selector} is its button");
    }
    assert!(laid.iter().all(|(_, b)| b.size.width > gpui::px(0.) && b.size.height > gpui::px(0.)), "each laid out: {laid:?}");
    let (bar, banner, _) = f.renders();
    let painted = controls.painted.get();

    f.tell(down("pipe closed: b"));
    let after = f.renders();
    assert!(after.1 > banner, "a frame was drawn");
    assert_eq!(after.0, bar, "with the title bar reused");
    assert!(controls.painted.get() > painted, "the control areas were made so in it");
    assert_eq!(controls.laid(), laid);
}

/// Maximized, close answers up to the window's top right corner, its face
/// where it was; not maximized the corner is the frame's.
#[cfg(all(debug_assertions, not(target_os = "macos")))]
#[gpui::test]
fn close_answers_to_the_corner_of_a_maximized_window(cx: &mut TestAppContext) {
    use gpui::{WindowControlArea, point, px};
    let f = open(cx, ThemePref::Light, state(LinkState::Up));
    let controls = f.view.read_with(f.cx, |v, cx| v.title_bar.read(cx).controls.clone());
    let area = |of| controls.laid().into_iter().find(|&(area, _)| area == of).unwrap().1;
    let window = f.cx.update(|window, _| window.viewport_size());
    let rest = (area(WindowControlArea::Close), area(WindowControlArea::Max), f.cx.debug_bounds("theme"));
    let corner =
        [point(window.width - px(0.5), px(0.5)), point(rest.0.center().x, px(0.5)), point(window.width - px(0.5), rest.0.center().y)];
    assert!(corner.iter().all(|at| !rest.0.contains(at)));

    crate::title_bar::MAXIMIZED.with(|m| m.set(true));
    f.view.update(f.cx, |v, cx| v.title_bar.update(cx, |_, cx| cx.notify()));
    f.cx.run_until_parked();
    let close = area(WindowControlArea::Close);
    crate::title_bar::MAXIMIZED.with(|m| m.set(false));
    assert!(corner.iter().all(|at| close.contains(at)), "{close:?}");
    assert_eq!((close.left(), close.bottom()), (rest.0.left(), rest.0.bottom()), "it grew to the corner alone");
    assert_eq!((area(WindowControlArea::Max), f.cx.debug_bounds("theme")), (rest.1, rest.2), "and moved nothing");
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn custom_close_uses_the_desktop_close_handler(cx: &mut TestAppContext) {
    let f = open(cx, ThemePref::Light, state(LinkState::Up));
    f.host.desktop.tray.store(true, std::sync::atomic::Ordering::SeqCst);
    let close = f.view.read_with(f.cx, |v, cx| {
        let bar = v.title_bar.read(cx);
        bar.controls.laid().into_iter().find(|&(area, _)| area == gpui::WindowControlArea::Close).unwrap().1.center()
    });
    f.cx.simulate_click(close, gpui::Modifiers::none());
    f.cx.update(|_, cx| assert!(cx.global::<crate::desktop::Shown>().hidden));
}

#[gpui::test]
fn each_advertised_layout_and_scale_shortcut_is_bound(cx: &mut TestAppContext) {
    use crate::keys::*;
    let f = open(cx, ThemePref::Light, state(LinkState::Up));
    let layouts: [&dyn gpui::Action; 4] = [&Layout1, &Layout2, &Layout3, &Layout4];
    let scale: [(&str, &dyn gpui::Action); 3] = [("=", &ZoomIn), ("-", &ZoomOut), ("0", &ZoomReset)];
    f.cx.update(|window, cx| {
        let bound = |keys: &str, action: &dyn gpui::Action| {
            let typed = gpui::Keystroke::parse_with_os(keys, cx.platform_info().os).unwrap();
            window.bindings_for_action(action).iter().any(|binding| binding.match_keystrokes(std::slice::from_ref(&typed)) == Some(false))
        };
        let (want, layout) = if cfg!(target_os = "macos") { ("Cmd", "Option") } else { ("Ctrl", "Shift") };
        assert_eq!(primary_modifier(), want);
        for (i, action) in layouts.into_iter().enumerate() {
            let n = i + 1;
            let label = layout_shortcut(n);
            assert_eq!(label, format!("{want}+{layout}+{n}"));
            let keys = label.to_lowercase().replace("option", "alt").replace('+', "-");
            assert!(bound(&keys, action), "{label}");
        }
        for (key, action) in scale {
            assert!(bound(&format!("{}-{key}", want.to_lowercase()), action), "{want}+{key}");
        }
        if cfg!(target_os = "linux") {
            for (shifted, action) in ["!", "@", "#", "$"].into_iter().zip(layouts) {
                assert!(bound(&primary_chord(shifted), action), "{shifted}");
            }
        }
    });
}

/// The host's word that G-SYNC stays on for Luna (src/desktop/gsync.rs) is
/// a notice line until its OK.
#[gpui::test]
fn the_gsync_hint_is_a_notice_until_its_ok(cx: &mut TestAppContext) {
    let f = open(cx, ThemePref::Light, state(LinkState::Up));
    assert!(f.mailbox.event(crate::desktop::event::GPU_HINT, json!({ "text": "G-SYNC stays on" })));
    f.cx.run_until_parked();
    let ws = f.models.workspace.clone();
    let notice = ws.read_with(f.cx, |w, _| w.notices().into_iter().find(|n| n.key == "gpu")).expect("the hint is up");
    assert_eq!((notice.text.as_str(), notice.ok, notice.retry), ("G-SYNC stays on", true, false));
    ws.update(f.cx, |w, cx| w.dismiss("gpu", cx));
    assert!(ws.read_with(f.cx, |w, _| w.notices().iter().all(|n| n.key != "gpu")), "gone with its OK");
}

/// The core's list of helpers, as it comes up and with every change
/// (`agent://background`), is what a chat's pane says of its helpers.
#[gpui::test]
fn a_chats_helpers_reach_its_pane_from_the_cores_list(cx: &mut TestAppContext) {
    let f = open(cx, ThemePref::Light, state(LinkState::Up));
    let ws = f.models.workspace.clone();
    let row = |id: &str, parent: &str, state: &str| json!({ "id": id, "parent": parent, "name": id, "provider": "claude", "state": state });
    let rows = json!([row("h1", "chat-a", "working"), row("h2", "h1", "waiting"), row("h3", "chat-b", "idle")]);
    assert!(f.mailbox.event(event::HELPERS, rows));
    f.cx.run_until_parked();
    let counts = |id| ws.read_with(f.cx, |w, _| w.helper_counts(Some(id)));
    assert_eq!(counts("chat-a"), crate::dialogs::rows::HelperCounts { working: 1, waiting: 1 });
    assert_eq!(counts("chat-b"), crate::dialogs::rows::HelperCounts::default());
    assert!(f.mailbox.event(event::HELPERS, json!([])));
    f.cx.run_until_parked();
    assert_eq!(ws.read_with(f.cx, |w, _| w.helper_counts(Some("chat-a"))), crate::dialogs::rows::HelperCounts::default());
}

#[gpui::test]
fn nothing_redraws_while_nothing_happens(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::Light, state(LinkState::Up));
    let before = f.renders();
    f.cx.executor().advance_clock(std::time::Duration::from_secs(60));
    f.cx.run_until_parked();
    assert_eq!(f.renders(), before);
}

/// The core hears what the window shows as it comes up, and at each change of
/// light and dark, not of the choice alone; a core that is down hears it once
/// it is up.
#[gpui::test]
fn the_core_is_told_light_or_dark(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::System, state(LinkState::Up));
    let told = |f: &Fixture| f.host.sends_of(cmd::FOLLOW_THEME).iter().map(|a| a["dark"].as_bool().unwrap()).collect::<Vec<_>>();
    let cycle = |f: &mut Fixture| {
        f.cx.update(|_, cx| f.models.cycle_theme(cx));
        f.cx.run_until_parked();
    };
    assert_eq!(told(&f), [false]);
    cycle(&mut f); // Light, as the system is.
    assert_eq!(told(&f), [false]);
    cycle(&mut f); // Dark.
    assert_eq!(told(&f), [false, true]);
    f.tell(state(LinkState::Down));
    cycle(&mut f); // The system's light again.
    assert_eq!(told(&f), [false, true]);
    f.tell(state(LinkState::Up));
    assert_eq!(told(&f), [false, true, false]);
}

#[gpui::test]
fn the_theme_button_goes_round_and_the_host_keeps_each_choice(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::System, state(LinkState::Up));
    // The test platform's appearance is light.
    assert!(!f.dark());
    for (pref, dark) in [(ThemePref::Light, false), (ThemePref::Dark, true), (ThemePref::System, false)] {
        f.cx.update(|_, cx| f.models.cycle_theme(cx));
        f.cx.run_until_parked();
        assert_eq!(f.models.shell.read_with(f.cx, |s, _| s.pref()), pref);
        assert_eq!(f.dark(), dark, "{pref:?}");
        assert_eq!(f.host.sends_of(cmd::SET_WINDOW_THEME).last(), Some(&demo::theme_args(pref)));
    }
    // gpui-component's theme went along with it.
    f.cx.update(|_, cx| f.models.cycle_theme(cx));
    f.cx.update(|_, cx| f.models.cycle_theme(cx));
    f.cx.run_until_parked();
    assert!(f.dark());
    assert!(f.cx.update(|_, cx| gpui_component::Theme::global(cx).is_dark()));
}

#[gpui::test]
fn system_follows_the_windows_appearance_and_a_choice_does_not(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::System, state(LinkState::Up));
    f.models.shell.update(f.cx, |s, cx| s.set_system_dark(true, cx));
    f.cx.run_until_parked();
    assert!(f.dark());
    assert!(f.cx.update(|_, cx| gpui_component::Theme::global(cx).is_dark()));
    let (bar, _, board) = f.renders();
    f.models.shell.update(f.cx, |s, cx| s.set_system_dark(false, cx));
    f.cx.run_until_parked();
    assert!(!f.dark());
    let after = f.renders();
    assert!(after.0 > bar && after.2 > board, "every view shows the new theme");

    // A theme chosen outright stays whatever the system does.
    f.cx.update(|_, cx| f.models.cycle_theme(cx));
    f.cx.update(|_, cx| f.models.cycle_theme(cx));
    assert_eq!(f.models.shell.read_with(f.cx, |s, _| s.pref()), ThemePref::Dark);
    f.models.shell.update(f.cx, |s, cx| s.set_system_dark(false, cx));
    assert!(f.dark());
}

#[gpui::test]
fn restart_asks_the_host_once_and_the_state_tells_the_rest(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::Light, state(LinkState::Down));
    f.tell(state(LinkState::Down));
    f.cx.update(|_, cx| f.models.restart_core(cx));
    f.cx.run_until_parked();
    // For the state the banner shows, by its revision.
    assert_eq!(f.host.calls_of(cmd::CORE_RESTART), vec![json!({ "revision": 1 })]);
    // The model moves only on what the host says next.
    assert_eq!(f.link(), LinkState::Down);
    f.tell(state(LinkState::Starting));
    assert_eq!(f.link(), LinkState::Starting);
}

fn unread(f: &mut Fixture<'_>) -> Option<String> {
    f.view.read_with(f.cx, |v, cx| v.banner.read(cx).unread_text(cx))
}

/// Settings the core never read: said by themselves, once it is up, and gone
/// with the news that they read, which starts a new epoch for what it refused.
#[gpui::test]
fn unread_settings_are_said_until_they_read(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::Light, state(LinkState::Starting));
    assert_eq!(f.host.calls_of(cmd::SETTINGS_UNREAD).len(), 0, "no core to ask yet");
    f.host.answer(cmd::SETTINGS_UNREAD, demo::settings_unread());
    f.tell(state(LinkState::Up));
    let text = unread(&mut f).expect("said without a click");
    assert!(text.contains("settings.json") && text.contains("EOF"), "{text}");
    // Another reason, as the file is worked on.
    assert!(f.mailbox.event(event::SETTINGS_UNREAD, json!({ "path": "p", "why": "p: trailing comma" })));
    f.cx.run_until_parked();
    assert!(unread(&mut f).unwrap().contains("trailing comma"));
    // The core's own state comes first.
    f.tell(state(LinkState::Down));
    assert_eq!(unread(&mut f), None);
    f.tell(state(LinkState::Up));
    assert!(unread(&mut f).is_some());

    let epoch = f.models.core.read_with(f.cx, |c, _| c.epoch());
    f.host.answer(cmd::SETTINGS_UNREAD, json!(null));
    assert!(f.mailbox.event(event::SETTINGS_UNREAD, json!(null)));
    f.cx.run_until_parked();
    assert_eq!(unread(&mut f), None);
    assert_eq!(f.models.core.read_with(f.cx, |c, _| c.epoch()), epoch + 1);
}

/// The file repaired while the window's question was on its way: the older
/// answer does not put the banner back.
#[gpui::test]
fn an_answer_about_unread_settings_older_than_their_event_is_dropped(cx: &mut TestAppContext) {
    let mut f = open(cx, ThemePref::Light, state(LinkState::Up));
    f.host.answer(cmd::SETTINGS_UNREAD, demo::settings_unread());
    f.cx.update(|_, cx| {
        f.models.ask_settings_unread(false, cx);
        f.host.answer(cmd::SETTINGS_UNREAD, json!(null));
        crate::models::on_event(&f.models, event::SETTINGS_UNREAD, json!(null), cx);
    });
    f.cx.run_until_parked();
    assert_eq!(unread(&mut f), None);
}

/// The buttons themselves, clicked where they are drawn. Selectors are
/// recorded only in builds with debug assertions: the Linux tests run these,
/// the release-built Windows tests do not.
#[cfg(debug_assertions)]
mod clicks {
    use super::*;
    use gpui::Modifiers;

    fn click(f: &mut Fixture<'_>, selector: &'static str) {
        let at = f.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).center();
        f.cx.simulate_click(at, Modifiers::none());
        f.cx.run_until_parked();
    }

    #[gpui::test]
    fn the_banners_restart_button_restarts_the_core(cx: &mut TestAppContext) {
        let mut f = open(cx, ThemePref::Light, state(LinkState::Starting));
        f.tell(state(LinkState::Down));
        click(&mut f, "core-restart");
        click(&mut f, "restart-yes");
        assert_eq!(f.host.calls_of(cmd::CORE_RESTART), [json!({ "revision": 1 })]);
        assert!(f.cx.debug_bounds("restart-ask").is_none());
    }

    /// The banner is up where this window has no word from a core: a rule may
    /// be armed in it, and the person is told before anything is restarted.
    #[gpui::test]
    fn the_banners_restart_says_first_that_it_ends_a_rule(cx: &mut TestAppContext) {
        let mut f = open(cx, ThemePref::Light, state(LinkState::Starting));
        let says = |f: &mut Fixture<'_>| f.cx.update(|_, cx| crate::dialogs::restart_says(cx));
        for link in [LinkState::Mismatch, LinkState::Elevated, LinkState::Down] {
            f.tell(state(link));
            click(&mut f, "core-restart");
            let text = says(&mut f).unwrap();
            assert!(text.contains("cannot tell whether a shutdown or sleep of the PC is armed. If one is, this cancels it"), "{text}");
            f.cx.simulate_keystrokes("enter");
            assert!(says(&mut f).is_some(), "Enter does not answer it");
            click(&mut f, "restart-no");
            assert!(says(&mut f).is_none());
        }
        // Its core came back meanwhile: nothing left to say yes to.
        click(&mut f, "core-restart");
        f.tell(state(LinkState::Up));
        assert!(says(&mut f).unwrap().contains("has changed since you were asked"));
        assert!(f.cx.debug_bounds("restart-yes").is_none());
        click(&mut f, "restart-no");
        assert!(f.host.calls_of(cmd::CORE_RESTART).is_empty());
    }

    /// The last core has exited for certain, and a rule in it with it: the
    /// button acts at once, and says so by its label.
    #[gpui::test]
    fn the_banners_restart_asks_nothing_once_the_core_is_gone(cx: &mut TestAppContext) {
        let mut f = open(cx, ThemePref::Light, state(LinkState::Starting));
        let asks = |f: &mut Fixture<'_>| f.view.read_with(f.cx, |v, cx| v.banner.read(cx).asks());
        f.tell(state(LinkState::Down));
        assert!(asks(&mut f), "not known to be gone");
        f.tell(CoreState { gone: true, ..state(LinkState::Down) });
        assert!(!asks(&mut f));
        click(&mut f, "core-restart");
        assert!(f.cx.debug_bounds("restart-ask").is_none());
        assert_eq!(f.host.calls_of(cmd::CORE_RESTART), [json!({ "revision": 2 })]);
    }

    /// Where the rule is known, it is named, whoever armed it; where none is
    /// armed, nothing is asked.
    #[gpui::test]
    fn a_restart_asks_only_where_a_rule_is_or_may_be_armed(cx: &mut TestAppContext) {
        let mut f = open(cx, ThemePref::Light, state(LinkState::Up));
        let restart = |f: &mut Fixture<'_>| {
            let banner = f.view.read_with(f.cx, |v, _| v.banner.clone());
            banner.update_in(f.cx, |b, window, cx| b.restart(window, cx));
            f.cx.run_until_parked();
        };
        let tell = |f: &mut Fixture<'_>, armed: serde_json::Value, revision: u64| {
            let power = json!({ "keepAwake": true, "armed": armed, "revision": revision });
            assert!(f.mailbox.event(crate::status::event::POWER_STATE, power));
            f.cx.run_until_parked();
        };
        for (revision, action, named) in [(1, "shutdown", "shutdown"), (2, "restart", "restart of the PC"), (3, "hibernate", "hibernation")]
        {
            tell(&mut f, json!({ "action": action, "quietS": 300 }), revision);
            restart(&mut f);
            let text = f.cx.update(|_, cx| crate::dialogs::restart_says(cx)).unwrap();
            assert_eq!(text, format!("The armed {named} is canceled by this. Arm it again afterwards."));
            click(&mut f, "restart-no");
        }
        assert!(f.host.calls_of(cmd::CORE_RESTART).is_empty());
        tell(&mut f, json!(null), 4);
        restart(&mut f);
        assert!(f.cx.debug_bounds("restart-ask").is_none());
        assert_eq!(f.host.calls_of(cmd::CORE_RESTART).len(), 1);
    }

    #[gpui::test]
    fn the_unread_settings_file_opens_and_is_tried_again(cx: &mut TestAppContext) {
        let mut f = open(cx, ThemePref::Light, state(LinkState::Up));
        assert!(f.cx.debug_bounds("settings-open").is_none());
        assert!(f.mailbox.event(event::SETTINGS_UNREAD, demo::settings_unread()));
        f.cx.run_until_parked();
        f.host.fail(cmd::OPEN_TEXT_FILE_EDITOR, Some("no editor"));
        click(&mut f, "settings-open");
        assert_eq!(f.host.calls_of(cmd::OPEN_TEXT_FILE_EDITOR), vec![json!({ "path": demo::settings_unread()["path"] })]);
        assert!(unread(&mut f).unwrap().ends_with("The file did not open: no editor"));

        f.host.answer(cmd::SETTINGS_UNREAD, demo::settings_unread());
        click(&mut f, "settings-retry");
        let text = unread(&mut f).unwrap();
        assert!(text.contains("still cannot be read") && !text.contains("no editor"), "{text}");
        f.host.answer(cmd::SETTINGS_UNREAD, json!(null));
        click(&mut f, "settings-retry");
        assert_eq!(unread(&mut f), None);
        assert!(f.cx.debug_bounds("settings-retry").is_none());
    }

    /// The file moved away since: nothing to open, and the defaults only once
    /// the person was asked. Refused as the file is back, the banner says what
    /// it is now, and a question still up has nothing left to say yes to.
    #[gpui::test]
    fn a_gone_settings_file_offers_the_defaults(cx: &mut TestAppContext) {
        let mut f = open(cx, ThemePref::Light, state(LinkState::Up));
        assert!(f.mailbox.event(event::SETTINGS_UNREAD, demo::settings_unread()));
        f.cx.run_until_parked();
        assert!(f.mailbox.event(event::SETTINGS_UNREAD, demo::settings_gone()));
        f.cx.run_until_parked();
        assert!(unread(&mut f).unwrap().contains("the file is gone"));
        let [defaults, retry] = ["settings-defaults", "settings-retry"].map(|b| f.cx.debug_bounds(b).unwrap());
        assert!(defaults.right() < retry.left() && defaults.top() == retry.top(), "{defaults:?} {retry:?}");
        assert!(f.cx.debug_bounds("settings-open").is_none());
        for no in ["defaults-no", "defaults-ask-close"] {
            click(&mut f, "settings-defaults");
            assert!(f.cx.debug_bounds("defaults-yes").is_some());
            f.cx.simulate_keystrokes("enter");
            assert!(f.cx.debug_bounds("defaults-yes").is_some(), "Enter does not answer it");
            click(&mut f, no);
            assert!(f.cx.debug_bounds("defaults-yes").is_none());
        }
        assert_eq!(f.host.calls_of(cmd::SETTINGS_DEFAULTS).len(), 0);

        f.host.fail(cmd::SETTINGS_DEFAULTS, Some("it is there again"));
        f.host.answer(cmd::SETTINGS_UNREAD, demo::settings_unread());
        click(&mut f, "settings-defaults");
        click(&mut f, "defaults-yes");
        assert!(unread(&mut f).unwrap().contains("EOF"));
        assert!(f.cx.debug_bounds("settings-defaults").is_none());

        assert!(f.mailbox.event(event::SETTINGS_UNREAD, demo::settings_gone()));
        f.cx.run_until_parked();
        f.host.fail(cmd::SETTINGS_DEFAULTS, None);
        f.host.answer(cmd::SETTINGS_DEFAULTS, json!(null));
        f.host.answer(cmd::SETTINGS_UNREAD, json!(null));
        click(&mut f, "settings-defaults");
        assert!(f.mailbox.event(event::SETTINGS_UNREAD, demo::settings_unread()));
        f.cx.run_until_parked();
        assert!(f.cx.debug_bounds("defaults-yes").is_none(), "the file is there again");
        let says = |f: &mut Fixture<'_>| f.cx.update(|_, cx| crate::dialogs::defaults_say(cx)).unwrap().join(" ");
        let text = says(&mut f);
        assert!(text.contains("still cannot read it") && !text.contains("goes by it"), "{text}");
        assert!(f.mailbox.event(event::SETTINGS_UNREAD, json!(null)));
        f.cx.run_until_parked();
        let text = says(&mut f);
        assert!(text.contains("so Luna goes by it") && !text.contains("cannot"), "{text}");
        click(&mut f, "defaults-no");
        assert!(f.mailbox.event(event::SETTINGS_UNREAD, demo::settings_gone()));
        f.cx.run_until_parked();
        click(&mut f, "settings-defaults");
        click(&mut f, "defaults-yes");
        assert_eq!(f.host.calls_of(cmd::SETTINGS_DEFAULTS).len(), 2);
        assert_eq!(unread(&mut f), None);
    }

    #[gpui::test]
    fn a_waiting_banner_offers_no_restart(cx: &mut TestAppContext) {
        let mut f = open(cx, ThemePref::Light, state(LinkState::Starting));
        assert!(f.cx.debug_bounds("core-restart").is_none());
        f.tell(state(LinkState::Mismatch));
        assert!(f.cx.debug_bounds("core-restart").is_some());
        f.tell(state(LinkState::Up));
        assert!(f.cx.debug_bounds("core-restart").is_none());
    }

    #[gpui::test]
    fn the_theme_button_cycles_the_theme(cx: &mut TestAppContext) {
        let mut f = open(cx, ThemePref::System, state(LinkState::Up));
        click(&mut f, "theme");
        assert_eq!(f.models.shell.read_with(f.cx, |s, _| s.pref()), ThemePref::Light);
        assert_eq!(f.host.sends_of(cmd::SET_WINDOW_THEME), vec![demo::theme_args(ThemePref::Light)]);
    }
}

#[test]
fn the_host_contract_lists_what_the_window_names() {
    // Every command the window calls is in the list luna_lib's dispatch is
    // held to, and so is every event it listens to.
    for c in [cmd::CORE_STATE, cmd::CORE_RESTART] {
        assert!(cmd::ALL.contains(&c), "{c}");
    }
    for c in [cmd::ENSURE_CLAUDE_SESSION, cmd::ENSURE_CODEX_SESSION, cmd::KILL_SESSION, cmd::SESSION_MODES] {
        assert!(cmd::ALL.contains(&c), "{c}");
    }
    assert_eq!(cmd::SENT, [cmd::SET_WINDOW_THEME, cmd::FOLLOW_THEME, cmd::WRITE_SESSION, cmd::RESIZE_SESSION, cmd::SAVE_WINDOW_STATE]);
    for c in [cmd::WINDOW_STATE, cmd::LIST_ACCOUNTS, cmd::SESSIONS_META, cmd::SAVED_TITLE] {
        assert!(cmd::ALL.contains(&c), "{c}");
    }
    for e in [event::CORE_STATE, event::PTY_EXIT, event::PTY_INPUT_REFUSED, event::NOTIFY, event::STATE_SAVED] {
        assert!(event::ALL.contains(&e), "{e}");
    }
    // A session's output goes to its sink, never the inbox.
    assert!(!event::wants(event::PTY_OUTPUT));
    for e in event::LATEST {
        assert!(event::ALL.contains(e), "{e}");
    }
    assert_eq!(serde_json::to_value(ThemePref::System).unwrap(), json!("system"));
}
