//! The dialogs over a fake host, on GPUI's test platform: each control asks
//! the host what the page's does, by the same command and arguments, and the
//! chat it makes, or the one it deletes, is the workspace's.

use super::{Dialog, cmd, demo};
use crate::demo::FakeHost;
use crate::dto::{CoreState, LinkState, ThemePref};
use crate::host::mailbox;
use crate::models::Models;
use crate::root::LunaWindow;
use crate::state::WindowState;
use crate::status::cmd::ORPHAN_SESSIONS;
use crate::term::paste::Provider;
use gpui::{Entity, TestAppContext, VisualTestContext};
#[cfg(debug_assertions)]
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

struct D<'a> {
    host: Arc<FakeHost>,
    mailbox: crate::host::Mailbox,
    models: Models,
    view: Entity<LunaWindow>,
    cx: &'a mut VisualTestContext,
}

fn open(cx: &mut TestAppContext) -> D<'_> {
    open_as(cx, |_| {})
}

/// The window over the fixture's chats and the dialogs' answers, the host told
/// `first` before the window starts.
fn open_as(cx: &mut TestAppContext, first: impl FnOnce(&FakeHost)) -> D<'_> {
    cx.executor().allow_parking();
    let host = FakeHost::new();
    demo::answer_all(&host);
    host.answer(crate::cmd::LIST_ACCOUNTS, crate::demo::accounts());
    host.answer(crate::cmd::SESSIONS_META, json!([]));
    host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&crate::demo::chats_state(2, true)));
    host.answer(crate::cmd::ENSURE_CLAUDE_SESSION, crate::demo::attached("", 1));
    host.answer(crate::cmd::ENSURE_CODEX_SESSION, crate::demo::attached("", 1));
    first(&host);
    let up = CoreState { state: LinkState::Up, core: Some(crate::demo::core()), error: None, revision: 1, ..Default::default() };
    host.answer(crate::cmd::CORE_STATE, serde_json::to_value(up).unwrap());
    let (mailbox, inbox) = mailbox();
    let models = cx.update(|cx| crate::start(host.clone(), inbox, ThemePref::Light, cx));
    let window_models = models.clone();
    let mut view = None;
    // Under the component root, as in the app: it has keys of its own (Tab).
    let (_, cx) = cx.add_window_view(|window, cx| {
        let luna = gpui::AppContext::new(cx, |cx| LunaWindow::new(window_models, window, cx));
        view = Some(luna.clone());
        gpui_component::Root::new(luna, window, cx)
    });
    let view = view.unwrap();
    cx.run_until_parked();
    D { host, mailbox, models, view, cx }
}

impl D<'_> {
    fn dialog(&mut self) -> Option<Dialog> {
        self.view.read_with(self.cx, |v, cx| v.dialogs.read(cx).open.clone())
    }

    fn name(&mut self) -> Option<&'static str> {
        self.dialog().map(|d| d.name())
    }

    fn state(&mut self) -> WindowState {
        self.models.workspace.read_with(self.cx, |w, _| w.state.clone())
    }

    fn calls(&self, cmd: &str) -> Vec<Value> {
        self.host.calls_of(cmd)
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
    }

    #[cfg(debug_assertions)]
    fn click(&mut self, selector: &'static str) {
        let at = self.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).center();
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    /// Clicks the row `path` stands on.
    #[cfg(debug_assertions)]
    fn click_folder(&mut self, v: &Entity<super::NewChat>, path: &str) {
        let row = v.read_with(self.cx, |v, cx| v.folder_rows(cx).iter().position(|row| row.path == path)).expect("a row of its own");
        self.click(Box::leak(format!("newchat-folder-{row}").into_boxed_str()));
    }

    /// Opens the list of the setting `field` and clicks its line `value`.
    #[cfg(debug_assertions)]
    fn choose(&mut self, field: &str, value: &str) {
        self.click(Box::leak(format!("newchat-{field}").into_boxed_str()));
        self.click(Box::leak(format!("newchat-{field}-{value}").into_boxed_str()));
    }

    /// A key pressed and let go of.
    fn press(&mut self, key: &'static str) {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        self.cx.simulate_keystrokes(key);
        self.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        self.settle();
    }

    #[cfg(debug_assertions)]
    fn key_down(&mut self, key: &'static str, is_held: bool) {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        self.cx.simulate_event(gpui::KeyDownEvent { keystroke, is_held, prefer_character_input: false });
        self.settle();
    }

    #[cfg(debug_assertions)]
    fn key_up(&mut self, key: &'static str) {
        self.cx.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse(key).unwrap() });
        self.settle();
    }

    /// The keyboard of the request that is up.
    #[cfg(debug_assertions)]
    fn request_keys(&mut self) -> Entity<super::keys::Keys> {
        match self.dialog() {
            Some(Dialog::HelperApproval(v)) => v.read_with(self.cx, |v, _| v.keys.clone()),
            Some(Dialog::Held(v)) => v.read_with(self.cx, |v, _| v.keys.clone()),
            _ => panic!("no request is up"),
        }
    }

    /// The button of a request that the keyboard is on.
    #[cfg(debug_assertions)]
    fn on_button(&mut self) -> Option<super::keys::Stop> {
        let keys = self.request_keys();
        self.cx.update(|window, cx| keys.read(cx).on(window))
    }

    /// How far down the request is scrolled.
    #[cfg(debug_assertions)]
    fn scrolled(&mut self) -> gpui::Pixels {
        let keys = self.request_keys();
        keys.read_with(self.cx, |k, _| -k.scroll.offset().y)
    }

    /// So long goes by.
    #[cfg(debug_assertions)]
    fn wait(&mut self, ms: u64) {
        self.cx.executor().advance_clock(std::time::Duration::from_millis(ms));
        self.settle();
    }

    /// The request is up and nothing was answered.
    #[cfg(debug_assertions)]
    fn unanswered(&mut self, why: &str) {
        assert!(matches!(self.name(), Some("helper-approval" | "docker-held")), "{why}");
        assert!(self.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty() && self.calls(cmd::HELD_ANSWER).is_empty(), "{why}");
    }

    #[cfg(debug_assertions)]
    fn ringed(&mut self) -> bool {
        let keys = self.request_keys();
        self.cx.update(|window, cx| keys.read(cx).ringed(window))
    }

    /// A helper's request has been up long enough to take a yes.
    #[cfg(debug_assertions)]
    fn arm_approval(&mut self) {
        self.cx.executor().advance_clock(super::approval::ARM);
        self.settle();
    }

    #[cfg(debug_assertions)]
    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    /// Ctrl+N.
    fn new_chat(&mut self) -> Entity<super::NewChat> {
        self.cx.dispatch_action(crate::keys::NewChat);
        self.settle();
        match self.dialog() {
            Some(Dialog::NewChat(v)) => v,
            _ => panic!("no new-chat dialog is up"),
        }
    }

    fn drive(&mut self, verb: &'static str, rest: &'static str) {
        self.cx.update(|window, cx| assert!(super::drive(verb, rest, window, cx), "{verb} {rest}"));
        self.settle();
    }

    fn escape(&mut self) {
        self.cx.dispatch_action(super::Close);
        self.settle();
    }
}

fn chat_ids(state: &WindowState) -> Vec<String> {
    state.chats().map(|c| c.id.clone()).collect()
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_deferred_picker_result_cannot_cross_to_another_target(cx: &mut TestAppContext) {
    use crate::{SessionPaths, cmd::FOLDER_CHILDREN};
    let mut d = open_as(cx, |host| {
        host.session_paths_as(SessionPaths::GuestLinux(1));
        host.defer(FOLDER_CHILDREN);
    });
    d.drive("dialog", "new-chat /first");
    d.drive("newchat", "browse");
    assert_eq!(d.calls(FOLDER_CHILDREN), vec![json!({"path": "/first", "cursor": null})]);
    d.host.session_paths_as(SessionPaths::GuestLinux(2));
    assert!(d.host.resolve(FOLDER_CHILDREN, Ok(json!({"path":"/first", "parent":null, "entries":["secret"],"next":null}))));
    d.settle();
    assert!(!d.drawn("guest-folder-current"));
    d.drive("newchat", "browse");
    d.drive("newchat", "browse");
    assert!(d.host.resolve(FOLDER_CHILDREN, Ok(json!({"path":"/second", "parent":null, "entries":["repo"],"next":null}))));
    d.settle();
    assert!(d.drawn("guest-folder-current"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_guest_browses_home_and_selects_the_folder_it_creates(cx: &mut TestAppContext) {
    use crate::{
        SessionPaths,
        cmd::{FOLDER_CHILDREN, PROJECT_FOLDER_CREATE},
    };
    let mut d = open_as(cx, |host| {
        host.session_paths_as(SessionPaths::GuestLinux(1));
        host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&WindowState::default()));
        host.answer(
            FOLDER_CHILDREN,
            json!({
                "path":"/home/agent/projects","parent":"/home/agent","entries":[],"next":null,"id":"projects-id"
            }),
        );
        host.defer(PROJECT_FOLDER_CREATE);
    });
    let dialog = d.new_chat();
    assert!(dialog.read_with(d.cx, |v, _| v.folder.is_empty() && !v.can_create()));
    d.drive("newchat", "browse");
    assert_eq!(d.calls(FOLDER_CHILDREN), vec![json!({"path":"/home/agent/projects", "cursor":null})]);
    d.click("guest-folder-current");
    assert_eq!(dialog.read_with(d.cx, |v, _| v.folder.clone()), "/home/agent/projects");
    assert!(d.drawn("newchat-folder-0"));
    d.drive("newchat", "browse");
    d.drive("newchat", "new-folder");
    d.cx.simulate_input("fresh");
    d.settle();
    d.click("guest-folder-create");
    assert_eq!(
        d.calls(PROJECT_FOLDER_CREATE),
        vec![json!({
            "parent":"/home/agent/projects","parent_id":"projects-id","name":"fresh"
        })]
    );
    assert!(
        d.host.resolve(
            PROJECT_FOLDER_CREATE,
            Err("The folder was created, but its parent moved. Open the parent again to select it.".into())
        )
    );
    d.settle();
    assert_eq!(dialog.read_with(d.cx, |v, _| v.folder.clone()), "/home/agent/projects");
    assert!(d.drawn("guest-folder-error"));
    assert!(d.drawn("guest-folder-create"));
    d.host.answer(
        FOLDER_CHILDREN,
        json!({
            "path":"/home/agent/projects","parent":"/home/agent","entries":[],"next":null,"id":"reopened-id"
        }),
    );
    d.drive("newchat", "browse");
    d.drive("newchat", "browse");
    d.drive("newchat", "new-folder");
    d.cx.simulate_input("fresh");
    d.settle();
    d.click("guest-folder-create");
    assert_eq!(d.calls(PROJECT_FOLDER_CREATE).last().unwrap()["parent_id"], "reopened-id");
    assert!(d.host.resolve(PROJECT_FOLDER_CREATE, Ok(Value::Null)));
    d.settle();
    assert_eq!(dialog.read_with(d.cx, |v, _| v.folder.clone()), "/home/agent/projects/fresh");
    assert!(!d.drawn("guest-folder-create"));
}

#[gpui::test]
fn lifecycle_ignores_a_status_read_from_before_start(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let rows = |status: &str| {
        json!({"revision":3,"available":true,"canCreate":true,"environments":[
            {"id":"env","name":"work","volume":"work-luna","status":status,"fingerprint":"shown"}
        ]})
    };
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.answer(cmd::ENVIRONMENT_LIST, rows("Stopped"));
        host.defer(cmd::ENVIRONMENT_LIST);
        host.answer(cmd::ENVIRONMENT_START, rows("Checking"));
        host.answer(cmd::ENVIRONMENT_STOP, rows("Checking"));
    });
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    assert!(d.host.resolve(cmd::ENVIRONMENT_LIST, Ok(rows("Stopped"))));
    d.settle();
    assert_eq!(d.calls(cmd::ENVIRONMENT_LIST).last().unwrap()["id"], "env");
    d.cx.update(|window, cx| assert!(panels::drive("environment", "start work", window, cx)));
    d.settle();
    assert_eq!(d.calls(cmd::ENVIRONMENT_START).len(), 1);
    assert!(d.host.resolve_newest(cmd::ENVIRONMENT_LIST, Ok(rows("Checking"))));
    d.settle();
    assert!(d.host.resolve_newest(cmd::ENVIRONMENT_LIST, Ok(rows("Running"))));
    d.settle();
    assert!(!d.host.resolve(cmd::ENVIRONMENT_LIST, Ok(rows("Stopped"))));
    d.settle();
    d.cx.update(|window, cx| assert!(panels::drive("environment", "stop work", window, cx)));
    d.settle();
    assert!(d.calls(cmd::ENVIRONMENT_STOP).is_empty());
    d.drive("environment-confirm", "yes");
    d.settle();
    assert_eq!(d.calls(cmd::ENVIRONMENT_STOP).len(), 1);
}

#[gpui::test]
fn lifecycle_retries_an_unanswered_status_check(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.answer(cmd::ENVIRONMENT_LIST, Value::Null);
        host.defer(cmd::ENVIRONMENT_LIST);
    });
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    let rows = |status| {
        json!({"revision":3,"available":true,"canCreate":true,"environments":[
            {"id":"env","name":"work","volume":"work-luna","status":status,"fingerprint":"shown"}
        ]})
    };
    let mut catalog = rows("Checking");
    catalog["environments"].as_array_mut().unwrap().push(json!({
        "id":"retry", "name":"staging", "status":"Checking"
    }));
    assert!(d.host.resolve(cmd::ENVIRONMENT_LIST, Ok(catalog)));
    d.settle();
    let calls = d.calls(cmd::ENVIRONMENT_LIST);
    assert_eq!(calls[1]["id"], "env");
    assert_eq!(calls[2]["id"], "retry");
    assert!(d.host.resolve(cmd::ENVIRONMENT_LIST, Ok(rows("Stopped"))));
    assert!(d.host.resolve(cmd::ENVIRONMENT_LIST, Err("Timed out checking Docker".into())));
    d.settle();
    d.cx.executor().advance_clock(std::time::Duration::from_secs(3));
    d.settle();
    assert_eq!(d.calls(cmd::ENVIRONMENT_LIST).last().unwrap()["id"], "retry");
    let mut retry = rows("Docker resources could not be verified. Retry.");
    retry["environments"][0]["id"] = json!("retry");
    retry["environments"][0]["statusRetry"] = json!(true);
    assert!(d.host.resolve_newest(cmd::ENVIRONMENT_LIST, Ok(retry)));
    d.settle();
    let before = d.calls(cmd::ENVIRONMENT_LIST).len();
    d.cx.executor().advance_clock(std::time::Duration::from_secs(3));
    d.settle();
    assert_eq!(d.calls(cmd::ENVIRONMENT_LIST).len(), before);
    d.cx.executor().advance_clock(std::time::Duration::from_secs(3));
    d.settle();
    assert_eq!(d.calls(cmd::ENVIRONMENT_LIST).last().unwrap()["id"], "retry");
    let mut settled = rows("Stopped");
    settled["environments"][0]["id"] = json!("retry");
    assert!(d.host.resolve_newest(cmd::ENVIRONMENT_LIST, Ok(settled)));
    d.settle();
    assert!(d.calls(cmd::ENVIRONMENT_LIST).iter().any(|args| args["checkUpdates"] == true));
}

#[gpui::test]
#[cfg(debug_assertions)]
fn lifecycle_removal_keeps_its_progress_and_failure_after_the_panel_reopens(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let mut d = removable_environment(cx);
    d.host.defer(cmd::ENVIRONMENT_REMOVE);
    d.cx.update(|window, cx| assert!(panels::drive("environment", "remove work", window, cx)));
    d.settle();
    d.click("environment-confirm");
    d.click("environments-close");
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    d.cx.update(|window, cx| assert!(panels::drive("environment", "remove work", window, cx)));
    d.settle();
    assert_eq!(d.name(), None);
    assert_eq!(d.calls(cmd::ENVIRONMENT_REMOVE).len(), 1);
    d.cx.update(|_, cx| {
        let models = crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap();
        assert!(matches!(
            models.core.read(cx).environment_work.get("env"),
            Some(crate::environments::EnvironmentWork::Pending(crate::environments::Doing::Removing))
        ));
    });
    assert!(d.host.resolve(cmd::ENVIRONMENT_REMOVE, Err("Docker refused removal.".into())));
    d.settle();
    assert!(d.host.desktop.notices.lock().unwrap().iter().any(|notice| notice.body == "Docker refused removal."));
    d.cx.update(|_, cx| {
        let models = crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap();
        assert!(matches!(models.core.read(cx).environment_work.get("env"), Some(crate::environments::EnvironmentWork::Failed { reason, command: cmd::ENVIRONMENT_REMOVE, .. }) if reason == "Docker refused removal."));
    });
}

#[gpui::test]
#[cfg(debug_assertions)]
fn create_keeps_working_after_close_and_blocks_only_another_create(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let mut d = removable_environment(cx);
    d.host.defer(cmd::ENVIRONMENT_CREATE);
    d.host.defer(cmd::ENVIRONMENT_START);
    d.cx.update(|window, cx| assert!(panels::drive("environment", "create fresh", window, cx)));
    d.settle();
    d.click("environments-close");
    d.cx.update(|_, cx| assert!(!panels::environments_open(cx)));
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    for action in ["create second", "start work", "start work"] {
        d.cx.update(|window, cx| assert!(panels::drive("environment", action, window, cx)));
        d.settle();
    }
    assert_eq!(d.calls(cmd::ENVIRONMENT_CREATE), [json!({"name":"fresh"})]);
    assert_eq!(d.calls(cmd::ENVIRONMENT_START).len(), 1);
    d.click("environments-close");
    assert!(d.host.resolve(cmd::ENVIRONMENT_CREATE, Err("Image download failed.".into())));
    d.settle();
    assert!(d.host.desktop.notices.lock().unwrap().iter().any(|notice| notice.body == "Image download failed."));
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    d.cx.update(|_, cx| {
        assert!(matches!(d.models.core.read(cx).environment_work.get(""), Some(crate::environments::EnvironmentWork::Failed { reason, .. }) if reason == "Image download failed."));
    });
}

/// The menu of a dialog's text field, which only Linux has drawn by the
/// component library, over the window: Esc is the menu's, and then the dialog's.
#[gpui::test]
#[cfg(all(debug_assertions, target_os = "linux"))]
fn esc_closes_a_text_fields_menu_before_its_dialog(cx: &mut TestAppContext) {
    let mut d = removable_environment(cx);
    d.click("environments-new");
    let at = d.cx.debug_bounds("environment-new-name").unwrap().center();
    d.cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    d.cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    d.settle();
    let menu = |d: &mut D<'_>| d.cx.update(|window, _| window.context_stack().iter().any(|c| c.contains("PopupMenu")));
    assert!(menu(&mut d));
    d.press("escape");
    assert_eq!((menu(&mut d), d.name()), (false, Some("environment-new")));
    d.press("escape");
    assert_eq!(d.name(), None);
}

/// A name the core would refuse is refused before it is asked.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_new_environment_needs_a_name_docker_takes(cx: &mut TestAppContext) {
    use crate::panels::cmd;
    let mut d = removable_environment(cx);
    d.host.defer(cmd::ENVIRONMENT_CREATE);
    d.click("environments-new");
    assert_eq!(d.name(), Some("environment-new"));
    // Nothing, then a name with a capital, then one that is taken.
    for typed in ["", "Work", "work"] {
        for _ in 0..4 {
            d.press("backspace");
        }
        d.cx.simulate_input(typed);
        d.settle();
        d.click("environment-create");
        assert!(d.drawn("environment-new-problem"), "{typed:?}");
    }
    assert!(d.calls(cmd::ENVIRONMENT_CREATE).is_empty());
    d.cx.simulate_input("-2");
    d.settle();
    assert!(!d.drawn("environment-new-problem"), "typing on clears what was said");
    d.press("enter");
    d.settle();
    assert_eq!(d.name(), None);
    assert_eq!(d.calls(cmd::ENVIRONMENT_CREATE), [json!({"name":"work-2"})]);
    assert!(d.drawn("environment-steps"), "its page shows how far it is");
}

#[gpui::test]
fn a_reopened_window_reads_create_and_update_work_from_the_core(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let create = json!({"serial":1,"id":null,"name":"fresh","phase":"pullingImage","result":null});
    let update = json!({"serial":2,"id":"env","name":"work","phase":"replacing","result":null});
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.answer(
            cmd::ENVIRONMENT_LIST,
            json!({"revision":3,"available":true,"canCreate":true,"environments":[
                {"id":"env","name":"work","volume":"work-luna","status":"Stopped","fingerprint":"shown"}
            ]}),
        );
        host.answer(cmd::ENVIRONMENT_WORK, json!([create, update]));
    });
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    for action in ["create second", "start work"] {
        d.cx.update(|window, cx| assert!(panels::drive("environment", action, window, cx)));
    }
    d.settle();
    assert!(d.calls(cmd::ENVIRONMENT_CREATE).is_empty());
    assert!(d.calls(cmd::ENVIRONMENT_START).is_empty());
    d.cx.update(|window, cx| assert!(panels::drive("panel", "close", window, cx)));
    let mut finished = create;
    finished["result"] = json!({"Ok":null});
    d.host.answer(cmd::ENVIRONMENT_WORK, json!([finished, update]));
    d.cx.executor().advance_clock(std::time::Duration::from_secs(2));
    d.settle();
    assert!(d.host.desktop.notices.lock().unwrap().iter().any(|notice| notice.body == "Environment created"));
}

#[gpui::test]
#[cfg(debug_assertions)]
fn cancel_download_uses_the_attachment_serial_and_settles_without_an_error(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let rows = json!({"revision":73,"available":true,"canCreate":true,"environments":[]});
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.reconnect(73);
        host.answer(cmd::ENVIRONMENT_LIST, rows.clone());
        host.defer(cmd::ENVIRONMENT_CREATE);
    });
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    d.cx.update(|window, cx| assert!(panels::drive("environment", "create fresh", window, cx)));
    d.settle();
    let mut pull = json!({"serial":19,"id":null,"name":"fresh","phase":"pullingImage","result":null});
    d.host.answer(cmd::ENVIRONMENT_WORK, json!([pull]));
    d.cx.executor().advance_clock(std::time::Duration::from_secs(2));
    d.settle();
    d.click("environment-cancel-create");
    assert_eq!(d.calls(cmd::ENVIRONMENT_CANCEL_CREATE), [json!({"serial":19,"expectedRevision":73})]);
    d.click("environments-close");
    let mut canceled = rows;
    canceled["canceledDownload"] = true.into();
    pull["result"] = json!({"Err":"The environment image download was canceled."});
    pull["canceledDownload"] = true.into();
    d.host.answer(cmd::ENVIRONMENT_WORK, json!([pull]));
    assert!(d.host.resolve(cmd::ENVIRONMENT_CREATE, Ok(canceled)));
    d.cx.executor().advance_clock(std::time::Duration::from_secs(2));
    d.settle();
    assert!(d.host.desktop.notices.lock().unwrap().is_empty());
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    assert!(!d.drawn("environment-say"), "nothing of it is left");
    assert!(d.drawn("environment-create"));
}

#[gpui::test]
#[cfg(debug_assertions)]
fn a_late_cancel_hides_the_button_and_a_create_settlement_clears_cancel_errors(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    use std::time::Duration;
    let rows = json!({"revision":73,"available":true,"canCreate":true,"environments":[]});
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.reconnect(73);
        host.answer(cmd::ENVIRONMENT_LIST, rows.clone());
        host.defer(cmd::ENVIRONMENT_CANCEL_CREATE);
    });
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    let mut pull = json!({"serial":19,"id":null,"name":"fresh","phase":"pullingImage","result":null});
    d.host.answer(cmd::ENVIRONMENT_WORK, json!([pull]));
    d.cx.executor().advance_clock(Duration::from_secs(2));
    d.settle();
    d.click("environment-cancel-create");
    assert!(d.host.resolve(cmd::ENVIRONMENT_CANCEL_CREATE, Ok(json!({"accepted":false}))));
    d.settle();
    assert!(!d.drawn("environment-cancel-create"));
    assert!(!d.drawn("environment-cancel-error"));
    assert!(!d.drawn("environment-create"));

    pull["serial"] = 20.into();
    d.host.answer(cmd::ENVIRONMENT_WORK, json!([pull]));
    d.cx.executor().advance_clock(Duration::from_secs(2));
    d.settle();
    d.click("environment-cancel-create");
    assert!(d.host.resolve(cmd::ENVIRONMENT_CANCEL_CREATE, Err("fixture cancel transport failed".into())));
    d.settle();
    assert!(d.drawn("environment-cancel-error"));
    pull["result"] = json!({"Ok":null});
    d.host.answer(cmd::ENVIRONMENT_WORK, json!([pull]));
    d.cx.executor().advance_clock(Duration::from_secs(2));
    d.settle();
    assert!(!d.drawn("environment-cancel-error"));
    assert!(d.drawn("environment-create"));
}

#[gpui::test]
#[cfg(debug_assertions)]
fn a_completed_snapshot_and_the_original_create_reply_share_one_notice(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    use std::time::Duration;
    let rows = json!({"revision":3,"available":true,"canCreate":true,"environments":[]});
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.reconnect(3);
        host.answer(cmd::ENVIRONMENT_LIST, rows.clone());
        host.defer(cmd::ENVIRONMENT_CREATE);
    });
    for (serial, snapshot_first, reconnect) in [(7, false, false), (8, true, false), (9, true, true)] {
        let work = json!({"serial":serial,"id":null,"name":"fresh","phase":"starting","result":{"Ok":null}});
        let mut reply = rows.clone();
        reply["work"] = work.clone();
        d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
        d.settle();
        d.cx.update(|window, cx| assert!(panels::drive("environment", "create fresh", window, cx)));
        d.settle();
        assert_eq!(d.calls(cmd::ENVIRONMENT_CREATE).len(), serial - 6);
        d.click("environments-close");
        if !snapshot_first {
            assert!(d.host.resolve(cmd::ENVIRONMENT_CREATE, Ok(reply.clone())));
            d.settle();
        }
        d.host.answer(cmd::ENVIRONMENT_WORK, json!([work]));
        if reconnect {
            d.host.reconnect(4);
            d.cx.update(|_, cx| {
                d.models.core.update(cx, |core, cx| {
                    core.take(
                        CoreState { state: LinkState::Up, core: Some(crate::demo::core()), error: None, revision: 2, ..Default::default() },
                        cx,
                    );
                });
            });
        }
        d.cx.executor().advance_clock(Duration::from_secs(2));
        d.settle();
        let notices = || d.host.desktop.notices.lock().unwrap().iter().filter(|n| n.body.contains("Environment created")).count();
        assert_eq!(notices(), serial - 6);
        if snapshot_first {
            assert!(d.host.resolve(cmd::ENVIRONMENT_CREATE, Ok(reply)));
            d.settle();
        }
        assert_eq!(d.calls(cmd::ENVIRONMENT_WORK).iter().filter(|a| a["reportedSerial"] == serial).count(), 1);
        assert_eq!(d.host.desktop.notices.lock().unwrap().iter().filter(|n| n.body.contains("Environment created")).count(), serial - 6);
    }
}

#[gpui::test]
fn a_completed_first_snapshot_notifies_once_and_ignores_canceled_downloads(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.answer(cmd::ENVIRONMENT_LIST, json!({"revision":3,"available":true,"canCreate":true,"environments":[]}));
        host.answer(
            cmd::ENVIRONMENT_WORK,
            json!([
                {"serial":1,"id":null,"name":"fresh","phase":"starting","result":{"Ok":null}},
                {"serial":2,"id":"env","name":"work","phase":"replacing","result":{"Err":"fixture update failed"}},
                {"serial":4,"id":"reported","name":"reported","phase":"replacing","result":{"Err":"already shown"},"reported":true}
            ]),
        );
    });
    d.cx.executor().advance_clock(std::time::Duration::from_secs(4));
    d.settle();
    d.host.answer(
        cmd::ENVIRONMENT_WORK,
        json!([
            {"serial":3,"id":null,"name":"canceled","phase":"cancelingPull","result":{"Err":"fixture canceled"},"canceledDownload":true},
            {"serial":2,"id":"env","name":"work","phase":"replacing","result":{"Err":"fixture update failed"}}
        ]),
    );
    d.cx.executor().advance_clock(std::time::Duration::from_secs(4));
    d.settle();
    let notices = d.host.desktop.notices.lock().unwrap();
    assert_eq!(notices.iter().filter(|n| n.body == "Environment created").count(), 1);
    assert_eq!(notices.iter().filter(|n| n.body == "fixture update failed").count(), 1);
    assert!(!notices.iter().any(|n| n.body == "fixture canceled"));
    assert!(!notices.iter().any(|n| n.body == "already shown"));
}

#[gpui::test]
#[cfg(debug_assertions)]
fn a_slow_environment_status_check_keeps_waiting_for_its_result(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let mut rows = json!({"revision":3,"available":true,"canCreate":true,"environments":[
        {"id":"env","name":"work","status":"Checking","volume":"work-luna","fingerprint":"shown"}
    ]});
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.answer(cmd::ENVIRONMENT_LIST, rows.clone());
        host.defer(cmd::ENVIRONMENT_LIST);
    });
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    assert!(d.host.resolve(cmd::ENVIRONMENT_LIST, Ok(rows.clone())));
    d.settle();
    assert!(d.calls(cmd::ENVIRONMENT_LIST).iter().any(|args| args["checkStatus"] == true));
    d.cx.executor().advance_clock(std::time::Duration::from_secs(46));
    d.settle();
    assert!(!d.drawn("environment-status-retry"));
    assert!(!d.drawn("environment-why-0"));
    assert!(d.host.resolve(cmd::ENVIRONMENT_LIST, Err("fixture registry read failed".into())));
    d.settle();
    assert!(d.drawn("environment-why-0"));
    d.cx.executor().advance_clock(std::time::Duration::from_secs(3));
    d.settle();
    rows["environments"][0]["status"] = "Stopped".into();
    // The failed status read can also start an offer check. Answer the
    // retried status read, which was queued after that offer check.
    assert_eq!(d.calls(cmd::ENVIRONMENT_LIST).last().unwrap()["checkStatus"], true);
    assert!(d.host.resolve_newest(cmd::ENVIRONMENT_LIST, Ok(rows)));
    d.settle();
    assert!(!d.drawn("environment-why-0"));
    d.host.defer(cmd::ENVIRONMENT_START);
    d.cx.update(|window, cx| assert!(panels::drive("environment", "start work", window, cx)));
    d.settle();
    assert_eq!(d.calls(cmd::ENVIRONMENT_START).len(), 1);
}

#[gpui::test]
fn the_panel_submits_work_for_two_registered_environments_at_once(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let rows = json!({"revision":3,"available":true,"canCreate":true,"environments":[
        {"id":"a","name":"work","volume":"work-luna","status":"Stopped","fingerprint":"work"},
        {"id":"b","name":"staging","volume":"staging-luna","status":"Stopped","fingerprint":"staging"}
    ]});
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.answer(cmd::ENVIRONMENT_LIST, rows.clone());
        host.defer(cmd::ENVIRONMENT_START);
    });
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    for action in ["start work", "start staging", "start staging"] {
        d.cx.update(|window, cx| assert!(panels::drive("environment", action, window, cx)));
        d.settle();
    }
    let calls = d.calls(cmd::ENVIRONMENT_START);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["id"], "a");
    assert_eq!(calls[1]["id"], "b");
    assert!(d.host.resolve(cmd::ENVIRONMENT_START, Ok(rows)));
    d.settle();
    d.cx.update(|_, cx| {
        let core = d.models.core.read(cx);
        assert!(core.environment_pending("b", Some("staging")).is_some());
        assert!(core.environment_pending("a", Some("work")).is_none());
    });
}

#[gpui::test]
#[cfg(debug_assertions)]
fn trusted_folder_browser_writes_only_to_the_chosen_guest(cx: &mut TestAppContext) {
    use crate::identity::{EnvironmentId, Target};
    use crate::panels::{self, cmd};
    let id = "b".repeat(32);
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.answer(
            cmd::ENVIRONMENT_LIST,
            json!({"revision":3,"available":true,"canCreate":true,"environments":[
                {"id":id,"name":"work","status":"Checking","fingerprint":"shown"},
                {"id":"a".repeat(32),"name":"offline","status":"Stopped","fingerprint":"stopped"}
            ]}),
        );
    });
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = Target::Docker(EnvironmentId::try_from(id).unwrap());
    guest.answer(crate::cmd::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":1}));
    guest.answer(cmd::CODEX_TRUSTED_ROOTS, json!(["/home/agent/projects"]));
    guest.answer(
        crate::cmd::FOLDER_CHILDREN,
        json!({"path":"/home/agent/projects","parent":"/home/agent","entries":["repo"],"next":null,"id":"projects"}),
    );
    guest.answer(cmd::EDIT_CODEX_TRUSTED_ROOT, json!(["/home/agent/projects", "/home/agent/projects/repo"]));
    guest.answer(cmd::TRUST_CODEX_HOOKS, json!(true));
    d.mailbox.attachment(1, "work".into(), guest.clone());
    d.settle();
    for (verb, value) in [("panel", "settings"), ("page", "trust"), ("trust-folder", "offline")] {
        d.cx.update(|window, cx| assert!(panels::drive(verb, value, window, cx)));
        d.settle();
    }
    assert!(!d.drawn("guest-folder-go"));
    d.cx.update(|window, cx| assert!(panels::drive("trust-folder", "work", window, cx)));
    d.settle();
    assert!(d.drawn("guest-folder-new"));
    assert_eq!(guest.calls_of(cmd::TRUST_CODEX_HOOKS), [json!({})]);
    assert_eq!(guest.calls_of(crate::cmd::FOLDER_CHILDREN), [json!({"path":"/home/agent/projects","cursor":null})]);
    d.click("guest-dir-select");
    assert!(d.calls(cmd::EDIT_CODEX_TRUSTED_ROOT).is_empty());
    assert_eq!(guest.calls_of(cmd::EDIT_CODEX_TRUSTED_ROOT), [json!({"root":"/home/agent/projects/repo","add":true})]);
}

#[cfg(debug_assertions)]
fn removable_environment(cx: &mut TestAppContext) -> D<'_> {
    use crate::panels::{self, cmd};
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.answer(
            cmd::ENVIRONMENT_LIST,
            json!({"revision":3,"available":true,"canCreate":true,"environments":[
                {"id":"env","name":"work","volume":"work-luna","status":"Stopped","removable":true,"fingerprint":"shown"}
            ]}),
        );
        host.answer(cmd::ENVIRONMENT_REMOVE, json!({"revision":3,"available":true,"canCreate":true,"environments":[]}));
    });
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    d
}

#[gpui::test]
#[cfg(debug_assertions)]
fn lifecycle_confirmation_only_submits_the_displayed_volume_on_click(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let mut d = removable_environment(cx);
    for cancel in ["escape", "cancel", "confirm"] {
        d.cx.update(|window, cx| assert!(panels::drive("environment", "remove work", window, cx)));
        d.settle();
        assert_eq!(d.name(), Some("environment-ask"));
        let Some(Dialog::Environment(question)) = d.dialog() else { panic!("no question") };
        let says = question.read_with(d.cx, |view, _| view.says());
        assert!(says[0].contains("all it holds, and its list of chats on This PC"), "{says:?}");
        d.cx.dispatch_action(super::Confirm);
        d.settle();
        assert!(d.calls(cmd::ENVIRONMENT_REMOVE).is_empty());
        if cancel == "cancel" {
            d.click("environment-discard");
            assert!(d.calls(cmd::ENVIRONMENT_REMOVE).is_empty());
        }
        match cancel {
            "escape" => d.cx.dispatch_action(super::Close),
            "cancel" => d.click("environment-cancel"),
            _ => d.click("environment-confirm"),
        }
        d.settle();
        assert_eq!(d.name(), None);
    }
    assert_eq!(
        d.calls(cmd::ENVIRONMENT_REMOVE),
        vec![json!({"id":"env","expectedRevision":3,"confirmedVolume":"work-luna","fingerprint":"shown"})]
    );
}

#[gpui::test]
#[cfg(debug_assertions)]
fn lifecycle_discard_requires_an_explicit_choice_in_remove(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let mut d = removable_environment(cx);
    d.cx.update(|window, cx| assert!(panels::drive("environment", "remove work", window, cx)));
    d.settle();
    d.click("environment-discard");
    assert!(d.calls(cmd::ENVIRONMENT_REMOVE).is_empty());
    d.click("environment-confirm");
    assert_eq!(
        d.calls(cmd::ENVIRONMENT_REMOVE),
        vec![json!({"id":"env","expectedRevision":3,"confirmedVolume":"work-luna","fingerprint":"shown","discardLibrary":true})]
    );
}

/// Environments over `rows`, with what `first` tells the host besides.
#[cfg(debug_assertions)]
fn environments_over<'a>(cx: &'a mut TestAppContext, rows: &Value, first: impl FnOnce(&FakeHost)) -> D<'a> {
    use crate::panels::{self, cmd};
    let mut d = open_as(cx, |host| {
        panels::demo::answer_all(host);
        host.answer(cmd::ENVIRONMENT_LIST, rows.clone());
        first(host);
    });
    d.cx.update(|window, cx| assert!(panels::drive("panel", "environments", window, cx)));
    d.settle();
    d
}

#[cfg(debug_assertions)]
fn listing(environments: Value) -> Value {
    json!({"revision":3,"available":true,"canCreate":true,"environments":environments})
}

#[gpui::test]
#[cfg(debug_assertions)]
fn the_buttons_of_an_environments_page_send_what_they_say(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    let rows = listing(json!([
        {"id":"a","name":"behind","volume":"behind-luna","status":"Stopped","fingerprint":"fa","containerId":"c","digest":"old","offeredDigest":"new"},
        {"id":"b","name":"elsewhere","volume":"elsewhere-luna","status":"Different Docker engine","fingerprint":"fb",
         "forgetResources":["volume elsewhere-luna"]},
        {"id":"c","name":"refusing","volume":"refusing-luna","status":"Stopped","fingerprint":"fc"},
        {"id":"d","name":"halfway","volume":"halfway-luna","status":"Needs recovery","fingerprint":"fd",
         "recovery":{"nonce":"n","candidateDigest":"new"}},
        {"id":"e","name":"silent","volume":"silent-luna","status":"Running","fingerprint":"fe","containerId":"c"}
    ]));
    let mut d = environments_over(cx, &rows, |host| {
        host.defer(cmd::ENVIRONMENT_ATTACH);
        for command in [cmd::ENVIRONMENT_UPDATE, cmd::ENVIRONMENT_FORGET, cmd::ENVIRONMENT_START, cmd::ENVIRONMENT_RECOVER] {
            host.defer(command);
        }
    });
    let show = |d: &mut D<'_>, name: &str| {
        d.cx.update(|window, cx| assert!(panels::drive("environment", &format!("show {name}"), window, cx)));
        d.settle();
    };

    show(&mut d, "behind");
    d.click("environment-update");
    assert_eq!(d.name(), Some("environment-ask"));
    assert!(d.calls(cmd::ENVIRONMENT_UPDATE).is_empty(), "it asks first");
    d.click("environment-confirm");
    assert_eq!(
        d.calls(cmd::ENVIRONMENT_UPDATE),
        [json!({"id":"a","expectedContainerId":"c","expectedDigest":"old","offeredDigest":"new","expectedRevision":3})]
    );

    show(&mut d, "elsewhere");
    d.click("environment-forget");
    assert!(d.calls(cmd::ENVIRONMENT_FORGET).is_empty(), "it asks first");
    d.click("environment-confirm");
    assert_eq!(
        d.calls(cmd::ENVIRONMENT_FORGET),
        [json!({"id":"b","expectedRevision":3,"fingerprint":"fb","confirmedVolume":"elsewhere-luna"})]
    );

    show(&mut d, "refusing");
    d.click("environment-start");
    assert!(d.host.resolve(cmd::ENVIRONMENT_START, Err("No room.".into())));
    d.settle();
    assert!(d.drawn("environment-why-0"));
    d.click("environment-start");
    let start = json!({"id":"c","expectedRevision":3,"fingerprint":"fc"});
    assert_eq!(d.calls(cmd::ENVIRONMENT_START), [start.clone(), start]);

    show(&mut d, "halfway");
    d.click("environment-finish-update");
    assert_eq!(d.name(), None);
    assert_eq!(d.calls(cmd::ENVIRONMENT_RECOVER), [json!({"id":"d","nonce":"n","candidateDigest":"new","expectedRevision":3})]);

    show(&mut d, "silent");
    d.click("environment-connect");
    assert_eq!(d.calls(cmd::ENVIRONMENT_ATTACH), [json!({"id":"e","expectedRevision":3})]);
}

#[gpui::test]
#[cfg(debug_assertions)]
fn a_failed_environment_is_said_to_have_left_nothing_only_once_the_list_says_so(cx: &mut TestAppContext) {
    use crate::panels::{self, cmd};
    use std::time::Duration;
    let mut d = environments_over(cx, &listing(json!([])), |host| host.defer(cmd::ENVIRONMENT_CREATE));
    d.cx.update(|window, cx| assert!(panels::drive("environment", "create fresh", window, cx)));
    d.settle();
    d.host.fail(cmd::ENVIRONMENT_LIST, Some("The list is busy."));
    assert!(d.host.resolve(cmd::ENVIRONMENT_CREATE, Err("No room.".into())));
    d.settle();
    assert!(d.drawn("environment-why-0"), "why it was not made shows at once");
    assert!(!d.drawn("environment-make") && !d.drawn("environment-drop"), "nobody knows yet what is left of it");
    d.host.fail(cmd::ENVIRONMENT_LIST, None);
    d.cx.executor().advance_clock(Duration::from_secs(3));
    d.settle();
    d.click("environment-make");
    assert_eq!(d.calls(cmd::ENVIRONMENT_CREATE), [json!({"name":"fresh"}), json!({"name":"fresh"})]);
    assert!(d.host.resolve(cmd::ENVIRONMENT_CREATE, Err("Still no room.".into())));
    d.settle();
    let asked = d.host.calls().len();
    d.click("environment-drop");
    assert_eq!(d.host.calls().len(), asked, "nothing of it is anywhere but in this window");
    assert!(!d.drawn("environment-say") && d.drawn("environment-create"));
}

/// One that was half made and then removed or forgotten was there: it is
/// gone from the list, not "not made".
#[cfg(debug_assertions)]
fn a_failed_making_ends_with_its_environment(cx: &mut TestAppContext, button: &'static str, command: &str, more: Value) {
    use crate::panels::cmd;
    let mut row =
        json!({"id":"a","name":"work","volume":"work-luna","status":"Needs recovery","fingerprint":"fa","provisioning":"retryCreation"});
    row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let failed = json!([{"serial":5,"id":null,"name":"work","phase":"creating","result":{"Err":"No room."},"reported":true}]);
    let mut d = environments_over(cx, &listing(json!([row])), |host| {
        host.answer(cmd::ENVIRONMENT_WORK, failed);
        host.answer(command, listing(json!([])));
    });
    assert!(d.drawn("environment-why-0"), "the page has the reason");
    if button == "environment-remove" {
        d.click("environment-more");
    }
    d.click(button);
    d.host.answer(cmd::ENVIRONMENT_LIST, listing(json!([])));
    d.click("environment-confirm");
    assert_eq!(d.calls(command).len(), 1);
    assert!(!d.drawn("environment-say") && d.drawn("environment-create"), "there is none left");
    d.cx.executor().advance_clock(std::time::Duration::from_secs(4));
    d.settle();
    assert!(!d.drawn("environment-say"), "nor does the core's record bring it back");
}

#[gpui::test]
#[cfg(debug_assertions)]
fn removing_a_half_made_environment_ends_its_failed_making(cx: &mut TestAppContext) {
    let command = crate::panels::cmd::ENVIRONMENT_REMOVE;
    a_failed_making_ends_with_its_environment(cx, "environment-remove", command, json!({"removable":true}));
}

#[gpui::test]
#[cfg(debug_assertions)]
fn forgetting_a_half_made_environment_ends_its_failed_making(cx: &mut TestAppContext) {
    let command = crate::panels::cmd::ENVIRONMENT_FORGET;
    let more = json!({"status":"Cleanup blocked by a receipt or resource mismatch","forgetResources":["volume work-luna"]});
    a_failed_making_ends_with_its_environment(cx, "environment-forget", command, more);
}

/// A right is taken back whatever became of the environment; none is given
/// to one that is in no state to use it.
#[gpui::test]
#[cfg(debug_assertions)]
fn what_an_environment_may_use_is_taken_back_however_it_stands(cx: &mut TestAppContext) {
    use crate::panels::cmd;
    let network = "d".repeat(64);
    let rows = listing(json!([{
        "id":"a","name":"work","volume":"work-luna","fingerprint":"fa","removing":true,"statusRetry":true,
        "status":"Docker guest state could not be verified as stopped. Retry.",
        "hostRead":[r"D:\fixtures"],"networkJoins":[{"id":network,"name":"dev"}]
    }]));
    let mut d = environments_over(cx, &rows, |host| {
        host.answer(cmd::ENVIRONMENT_HOST_READ, rows.clone());
        host.answer(cmd::ENVIRONMENT_REVOKE_NETWORK, rows.clone());
    });
    assert!(!d.drawn("environment-folder-add"));
    d.click("environment-folder-remove-0");
    assert_eq!(d.calls(cmd::ENVIRONMENT_HOST_READ), [json!({"id":"a","path":r"D:\fixtures","add":false})]);
    d.click("environment-network-back-0");
    assert_eq!(d.calls(cmd::ENVIRONMENT_REVOKE_NETWORK), [json!({"id":"a","network":network})]);
}

/// What the dialog's control for `field` shows.
fn shown(d: &mut D<'_>, v: &Entity<super::NewChat>, field: &str) -> Option<String> {
    v.read_with(d.cx, |v, _| v.shown_for(field))
}

/// What the chat `id` was first started with.
fn started(d: &D<'_>, start: &str, id: &str) -> Value {
    d.calls(start).into_iter().find(|a| a["id"] == json!(id)).expect("started")
}

fn codex_chat(d: &mut D<'_>) -> crate::state::Chat {
    d.state().chats().find(|c| c.provider == Provider::Codex && c.name.starts_with("chat ")).cloned().expect("a Codex chat")
}

#[gpui::test]
fn ctrl_n_opens_the_dialog_on_what_the_accounts_settings_say(cx: &mut TestAppContext) {
    let mut d = open(cx);
    assert_eq!(d.name(), None);
    let v = d.new_chat();
    assert_eq!(d.name(), Some("new-chat"));
    let (folder, account, picked, can) =
        v.read_with(d.cx, |v, _| (v.folder.clone(), v.account.clone().unwrap(), v.claude.picked.clone(), v.can_create()));
    // Where the last chat was made: the folder, and the account.
    assert_eq!(folder, "C:\\work\\parser");
    assert_eq!((account.provider, account.name.as_str()), (Provider::Claude, "work"));
    // What the files set is shown, and nothing is picked.
    assert_eq!(picked, super::choice::ClaudeSettings::default());
    assert_eq!(["model", "effort", "perm"].map(|f| shown(&mut d, &v, f)), [Some("opus".into()), None, Some("acceptEdits".into())]);
    assert!(can, "every answer is in");
    let args = json!({ "accountPath": "C:\\accounts\\anthropic\\work", "folder": "C:\\work\\parser" });
    assert_eq!(d.calls(cmd::CLAUDE_DEFAULTS), vec![args]);
    assert_eq!(d.calls(cmd::CLAUDE_MODELS), vec![json!({ "accountPath": "C:\\accounts\\anthropic\\work" })]);
    // The folder's check, as the start would make it, which says whether it is in git.
    assert_eq!(d.calls(cmd::CHAT_FOLDER_CHECK), vec![json!({ "folder": "C:\\work\\parser", "worktree": false })]);
    // Esc closes it, and nothing was made.
    let before = chat_ids(&d.state());
    d.escape();
    assert_eq!(d.name(), None);
    assert_eq!(chat_ids(&d.state()), before);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn create_makes_the_chat_through_the_one_path_and_remembers_where(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.new_chat();
    // The folder keeps a start of its own: no worktree, Luna's tools. One box flipped, for this chat only.
    d.click("newchat-worktree");
    d.click("newchat-create");
    assert_eq!(d.name(), None, "the dialog closes once the chat is made");
    let state = d.state();
    let chat = state
        .chats()
        .find(|c| !["c-parser", "c-codex", "c-notes", "c-site", "c-old", "c-far", "c-helper"].contains(&c.id.as_str()))
        .expect("a new chat")
        .clone();
    assert_eq!((chat.provider, chat.account.as_str()), (Provider::Claude, "work"));
    assert!(chat.worktree && chat.tools);
    // Nothing was picked, so nothing is passed, whatever the files set.
    assert_eq!((chat.model.as_deref(), chat.effort.as_str(), chat.perm.as_deref()), (None, "", None));
    let started = started(&d, crate::cmd::ENSURE_CLAUDE_SESSION, &chat.id);
    assert_eq!((&started["model"], &started["effort"], &started["permissionMode"]), (&json!(""), &json!(""), &json!("")));
    assert_eq!(
        state.folders.iter().find(|f| f.path == r"C:\work\parser").and_then(|f| f.start.clone()).map(|s| (s.worktree, s.tools)),
        Some((false, true)),
        "a flip made for one chat is not a new habit"
    );
    assert!(chat.name.starts_with("chat "));
    assert_eq!(state.folder_of(&chat.id).map(|f| f.path.as_str()), Some("C:\\work\\parser"));
    assert_eq!(chat.board, state.board);
    // The check at creation names the flag the CLI is given.
    assert_eq!(d.calls(cmd::CHAT_FOLDER_CHECK).last(), Some(&json!({ "folder": "C:\\work\\parser", "worktree": true })));
    // Seated where it will be seen, and the folder and account kept.
    assert!(state.shown().contains(&chat.id.clone().into()));
    assert_eq!(state.new_chat.last_folder.as_deref(), Some("C:\\work\\parser"));
    // No trust was written: it was never asked for.
    assert!(d.calls(cmd::CLAUDE_TRUST_FOLDER).is_empty());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn the_worktree_box_is_for_folders_in_git_only(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(cmd::CHAT_FOLDER_CHECK, json!({ "refusal": null, "inGit": false }));
    });
    let v = d.new_chat();
    assert!(!d.drawn("newchat-worktree"), "no box where no worktree can be made");
    assert!(d.drawn("newchat-tools"));
    // Outside git the folder is fine all the same: Create is open, and the chat asks for no worktree.
    assert!(v.read_with(d.cx, |v, _| v.can_create()));
    d.click("newchat-create");
    let made = d.state().chats().find(|c| c.id.starts_with('c') && !c.id.starts_with("c-")).cloned().expect("made");
    assert!(!made.worktree);
    assert_eq!(d.calls(cmd::CHAT_FOLDER_CHECK).last().unwrap()["worktree"], json!(false));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_hidden_worktree_box_carries_nothing_into_the_chat_or_the_saved_start(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::CHAT_FOLDER_CHECK, json!({ "refusal": null, "inGit": false })));
    d.models.workspace.update(d.cx, |w, _| {
        let f = w.state.folders.iter_mut().find(|f| f.path == "C:\\work\\parser").unwrap();
        f.start = Some(crate::state::FolderStart { worktree: true, tools: false });
    });
    let v = d.new_chat();
    // The box is off the page but its value is on, from the saved start.
    assert!(v.read_with(d.cx, |v, _| v.worktree));
    assert!(!d.drawn("newchat-worktree"));
    d.click("newchat-create");
    let made = d.state().chats().find(|c| c.id.starts_with('c') && !c.id.starts_with("c-")).cloned().expect("made");
    assert!(!made.worktree);
    assert_eq!(d.calls(cmd::CHAT_FOLDER_CHECK).last().unwrap()["worktree"], json!(false));
    let start = d.state().folders.iter().find(|f| f.path == r"C:\work\parser").and_then(|f| f.start.clone());
    assert_eq!(start.map(|s| s.worktree), Some(true), "the saved start is not overwritten by a box that was hidden");
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_folder_the_start_would_refuse_keeps_create_shut(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::CHAT_FOLDER_CHECK, json!({ "refusal": "The folder does not exist.", "inGit": false })));
    let v = d.new_chat();
    assert!(d.drawn("newchat-refusal"));
    assert!(!v.read_with(d.cx, |v, _| v.can_create()));
    let before = chat_ids(&d.state());
    v.update_in(d.cx, |v, window, cx| v.create(window, cx));
    d.settle();
    assert_eq!(chat_ids(&d.state()), before);
    assert_eq!(d.name(), Some("new-chat"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn trust_is_asked_and_written_only_when_ticked(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("asks")));
    let v = d.new_chat();
    assert!(d.drawn("newchat-trust"));
    assert!(v.read_with(d.cx, |v, _| v.can_create()));
    // Claude Code cannot ask about trust in a worktree it makes: with one on, Create is shut.
    d.click("newchat-worktree");
    assert!(!v.read_with(d.cx, |v, _| v.can_create()));
    d.click("newchat-worktree");
    assert!(v.read_with(d.cx, |v, _| v.can_create()));
    // Unticked: nothing is written, and the CLI asks in the chat itself.
    d.click("newchat-create");
    assert!(d.calls(cmd::CLAUDE_TRUST_FOLDER).is_empty());
    assert_eq!(d.name(), None);
}

/// The page says what the core found of Claude Code's own rule: a folder
/// trusted through another needs no tick, and where Luna cannot tell it does
/// not say that Claude Code would ask.
#[cfg(debug_assertions)]
#[gpui::test]
fn new_chat_says_what_a_folder_is_trusted_through(cx: &mut TestAppContext) {
    // (answer, "through" is said, the box is there, a worktree can be made)
    let cases = [
        (json!("own"), false, false, true),
        (json!({ "through": "C:/work" }), true, false, true),
        (json!("asks"), false, true, false),
        (json!("unknown"), false, true, false),
        // A core from before the rule was known: no mark of its own.
        (json!(false), false, true, false),
        (json!(true), false, false, true),
    ];
    let mut d = open(cx);
    for (answer, through, asked, worktree) in cases {
        d.host.answer(cmd::CLAUDE_FOLDER_TRUSTED, answer.clone());
        let v = d.new_chat();
        assert_eq!(d.drawn("newchat-trust-through"), through, "{answer}");
        assert_eq!(d.drawn("newchat-trust"), asked, "{answer}");
        assert!(v.read_with(d.cx, |v, _| v.can_create()), "{answer}");
        if !v.read_with(d.cx, |v, _| v.worktree) {
            d.click("newchat-worktree");
        }
        assert_eq!(v.read_with(d.cx, |v, _| v.can_create()), worktree, "{answer}");
        d.click("newchat-worktree");
        d.escape();
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_ticked_trust_is_written_before_the_chat_exists(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("asks")));
    d.new_chat();
    d.click("newchat-trust");
    // Ticked, the worktree is fine.
    d.click("newchat-create");
    assert_eq!(
        d.calls(cmd::CLAUDE_TRUST_FOLDER),
        vec![json!({ "accountPath": "C:\\accounts\\anthropic\\work", "folder": "C:\\work\\parser" })]
    );
    let all = d.host.calls();
    let at = |name: &str| all.iter().position(|(c, _)| c == name).unwrap_or_else(|| panic!("{name} was never called"));
    assert!(at(cmd::CHAT_FOLDER_CHECK) < at(cmd::CLAUDE_TRUST_FOLDER));
    assert_eq!(d.name(), None);
    assert!(d.state().chats().any(|c| c.id.starts_with('c') && !c.id.starts_with("c-")));
}

#[gpui::test]
fn create_does_not_write_trust_to_a_replacement_relay(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.reconnect(1);
        host.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("asks"));
    });
    let before = chat_ids(&d.state());
    d.new_chat();
    d.drive("newchat", "trust");
    d.host.defer(cmd::CLAUDE_FOLDER_TRUSTED);
    d.drive("newchat", "create");
    d.host.reconnect(2);
    assert!(d.host.resolve(cmd::CLAUDE_FOLDER_TRUSTED, Ok(json!("asks"))), "Create is waiting on its own check");
    d.settle();
    assert!(d.calls(cmd::CLAUDE_TRUST_FOLDER).is_empty());
    assert_eq!(chat_ids(&d.state()), before);
    assert_eq!(d.name(), Some("new-chat"));
}

#[gpui::test]
fn the_effort_follows_the_model_it_is_run_on(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    // An alias has none: which model it is, the CLI says.
    assert_eq!(shown(&mut d, &v, "effort"), None);
    // One that runs by its full id shows the level the core gives it.
    let model = |d: &mut D<'_>, m: Option<&str>| v.update(d.cx, |v, cx| v.pick("model", m, cx));
    model(&mut d, Some("claude-opus-4-7"));
    assert_eq!(shown(&mut d, &v, "effort").as_deref(), Some("low"));
    model(&mut d, Some("claude-sonnet-5-6"));
    assert_eq!(shown(&mut d, &v, "effort"), None, "not the last model's");
    // One picked by hand stays through every model, whatever its list says.
    v.update(d.cx, |v, cx| v.pick("effort", Some("max"), cx));
    for m in [Some("claude-opus-4-7"), Some("claude-haiku-4-5"), None] {
        model(&mut d, m);
        assert_eq!(shown(&mut d, &v, "effort").as_deref(), Some("max"), "{m:?}");
    }
}

/// Only what was picked is passed: a level shown because a file or the
/// model's own default has it is the CLI's to apply.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_effort_nobody_chose_is_left_to_the_cli(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    v.update(d.cx, |v, cx| {
        v.pick("effort", Some("low"), cx);
        v.pick("effort", None, cx);
        v.pick("model", Some("claude-opus-4-7"), cx);
    });
    assert_eq!(shown(&mut d, &v, "effort").as_deref(), Some("low"), "the account's, for that model");
    let before = chat_ids(&d.state());
    d.click("newchat-create");
    let state = d.state();
    let chat = state.chats().find(|c| !before.contains(&c.id)).expect("a new chat");
    assert_eq!((chat.model.as_deref(), chat.effort.as_str()), (Some("claude-opus-4-7"), ""));
}

/// The first line passes no model, and reads as the files have it; the
/// older models are listed only under "Older", after the main ones.
#[cfg(debug_assertions)]
#[gpui::test]
fn older_models_are_under_a_heading_and_the_files_model_is_first(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    let entries = v.read_with(d.cx, |v, _| v.model_entries());
    let more = Some(super::choice::MORE);
    assert_eq!(
        entries.iter().map(|e| (e.label.as_str(), e.value.as_deref(), e.group)).collect::<Vec<_>>(),
        [
            ("opus · as set", None, None),
            ("Opus 5.6", Some("claude-opus-5-6"), None),
            ("Sonnet 5.6", Some("claude-sonnet-5-6"), None),
            ("Haiku 4.5", Some("claude-haiku-4-5"), more),
            ("Opus 4.7", Some("claude-opus-4-7"), more),
        ]
    );
    d.drive("newchat", "menu model");
    // One heading, over the first older model.
    assert!(d.drawn("newchat-model-group-3") && !d.drawn("newchat-model-group-4"));
    assert!(!d.drawn("newchat-model-group-0"));
    d.click("newchat-model-4");
    assert_eq!(v.read_with(d.cx, |v, _| v.claude.picked.model.clone()).as_deref(), Some("claude-opus-4-7"));
    assert!(d.drawn("newchat-back-model"));
    // The first line is the way back too.
    d.drive("newchat", "menu model");
    d.click("newchat-model-0");
    assert_eq!(v.read_with(d.cx, |v, _| (v.claude.picked.model.clone(), v.menu)), (None, None));
    assert!(!d.drawn("newchat-back-model"));
}

/// Enter with the model list open closes the list, as Esc does, and makes
/// no chat with what was chosen before.
#[cfg(debug_assertions)]
#[gpui::test]
fn enter_on_an_open_list_closes_it_and_makes_nothing(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    let before = chat_ids(&d.state());
    for key in ["enter", "escape"] {
        d.drive("newchat", "menu model");
        assert!(d.drawn("newchat-model-list"));
        if key == "enter" {
            d.cx.dispatch_action(super::Confirm);
        } else {
            d.cx.dispatch_action(super::Close);
        }
        d.settle();
        assert_eq!(v.read_with(d.cx, |v, _| v.menu), None, "{key} closed the list");
        assert_eq!(d.name(), Some("new-chat"), "{key} left the dialog up");
        assert_eq!(chat_ids(&d.state()), before, "{key} made no chat");
    }
    // With no list open, Enter makes the chat.
    d.cx.dispatch_action(super::Confirm);
    d.settle();
    assert_eq!(d.name(), None);
    assert_ne!(chat_ids(&d.state()), before);
}

/// Codex's models the same way: config.toml's own is what goes with none
/// picked, and one picked is passed by its slug.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_codex_model_is_passed_only_when_picked(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        let mut defaults = demo::codex_defaults();
        defaults["model"] = json!({ "value": "gpt-6-mini", "source": "account" });
        host.answer(cmd::CODEX_DEFAULTS, defaults);
    });
    let v = d.new_chat();
    d.drive("newchat", "account 2");
    let labels = v.read_with(d.cx, |v, _| v.model_entries().into_iter().map(|e| e.label).collect::<Vec<_>>());
    assert_eq!(labels, ["gpt-6-mini · as set", "GPT-6", "GPT-6 mini"]);
    d.drive("newchat", "menu model");
    d.click("newchat-model-1");
    // The level config.toml gave is the model's own there, so it moves with it.
    assert_eq!(shown(&mut d, &v, "effort").as_deref(), Some("medium"));
    d.click("newchat-create");
    let chat = codex_chat(&mut d);
    assert_eq!((chat.model.as_deref(), chat.effort.as_str()), (Some("gpt-6"), ""));
}

/// Until the files have answered for the account and folder on screen,
/// nothing is said to be set: what the dialog holds may be another's.
#[cfg(debug_assertions)]
#[gpui::test]
fn nothing_is_said_to_be_set_while_the_files_have_not_answered(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(cmd::CLAUDE_DEFAULTS));
    let v = d.new_chat();
    assert_eq!((shown(&mut d, &v, "model"), shown(&mut d, &v, "perm")), (None, None));
    assert!(d.host.resolve(cmd::CLAUDE_DEFAULTS, Ok(demo::claude_defaults())));
    d.settle();
    assert_eq!(shown(&mut d, &v, "model").as_deref(), Some("opus"));
    v.update(d.cx, |v, cx| v.choose_folder("C:\\work\\site", cx));
    d.settle();
    assert_eq!(shown(&mut d, &v, "model"), None, "the first folder's is not this one's");
    assert!(!v.read_with(d.cx, |v, _| v.can_create()));
    assert!(d.host.resolve(cmd::CLAUDE_DEFAULTS, Ok(json!({ "model": { "value": "sonnet", "source": "project" } }))));
    d.settle();
    assert_eq!((shown(&mut d, &v, "model").as_deref(), shown(&mut d, &v, "perm")), (Some("sonnet"), None));
}

/// Each level shows the hint the model list gives it as its tooltip, and one
/// without a hint shows none.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_effort_levels_hint_is_its_tooltip(cx: &mut TestAppContext) {
    use gpui::{Modifiers, point, px};
    use std::time::Duration;
    let mut d = open(cx);
    d.new_chat();
    let tip_over = |d: &mut D<'_>, selector: &'static str| {
        d.cx.simulate_mouse_move(point(px(0.), px(0.)), None, Modifiers::none());
        d.settle();
        crate::kit::tip::SHOWN_TIP.with(|t| t.borrow_mut().clear());
        let at = d.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).center();
        d.cx.simulate_mouse_move(at, None, Modifiers::none());
        d.cx.executor().advance_clock(Duration::from_secs(1));
        d.settle();
        let shown = crate::kit::tip::SHOWN_TIP.with(|t| t.borrow().iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(d.cx.debug_bounds("tip").is_some(), !shown.is_empty(), "{selector}");
        shown
    };
    // Opus's levels, the alias's model by the list: only high has a hint.
    assert_eq!(tip_over(&mut d, "newchat-effort-2"), ["deeper thinking"]);
    assert!(tip_over(&mut d, "newchat-effort-0").is_empty(), "low has none");
    // Codex's, the same way.
    d.drive("newchat", "account 2");
    assert_eq!(tip_over(&mut d, "newchat-effort-0"), ["Fast responses with lighter reasoning"]);
    assert!(tip_over(&mut d, "newchat-effort-1").is_empty(), "medium has none");
    assert_eq!(tip_over(&mut d, "newchat-effort-2"), ["Greater reasoning depth for complex problems"]);
}

#[gpui::test]
fn what_was_changed_here_survives_another_folder_and_the_boxes_start_afresh(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    v.update(d.cx, |v, cx| v.pick("perm", Some("plan"), cx));
    v.update(d.cx, |v, _| {
        v.worktree = false;
        v.tools = true;
    });
    v.update(d.cx, |v, cx| v.choose_folder("C:\\work\\site", cx));
    d.settle();
    let (perm, worktree, tools, ready) = v.read_with(d.cx, |v, _| (v.claude.picked.perm.clone(), v.worktree, v.tools, v.can_create()));
    assert_eq!(perm.as_deref(), Some("plan"), "a pick is the person's");
    // A flip made for the first folder was not made for this one.
    assert!(worktree && !tools);
    assert!(ready);
    assert_eq!(d.calls(cmd::CLAUDE_DEFAULTS).last().unwrap()["folder"], json!("C:\\work\\site"));
}

/// Codex's settings under its own keys: each shown as config.toml has it or
/// as not set, picked by itself, and passed alone.
#[cfg(debug_assertions)]
#[gpui::test]
fn each_codex_setting_is_picked_and_passed_by_itself(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    d.drive("newchat", "account 2");
    let fields = ["model", "effort", "approval", "reviewer", "sandbox"];
    assert_eq!(fields.map(|f| shown(&mut d, &v, f)), [Some("gpt-6".into()), Some("medium".into()), Some("on-request".into()), None, None]);
    assert_eq!(d.calls(cmd::CODEX_DEFAULTS).len(), 1);
    // The reviewer brings no approval or sandbox with it.
    d.choose("reviewer", "auto_review");
    assert!(d.drawn("newchat-back-reviewer") && !d.drawn("newchat-back-approval") && !d.drawn("newchat-back-sandbox"));
    d.click("newchat-create");
    let chat = codex_chat(&mut d);
    assert_eq!(
        (chat.model.as_deref(), chat.effort.as_str(), chat.approval.as_deref(), chat.reviewer.as_deref(), chat.sandbox.as_deref()),
        (None, "", None, Some("auto_review"), None)
    );
    assert_eq!(chat.perm, None);
    let started = started(&d, crate::cmd::ENSURE_CODEX_SESSION, &chat.id);
    assert_eq!(
        ["model", "approval", "approvalsReviewer", "sandbox", "networkEnabled"].map(|k| started[k].clone()),
        [json!(null), json!(""), json!("auto_review"), json!(""), json!(false)]
    );
    assert_eq!(d.calls(cmd::CHAT_FOLDER_CHECK).last(), Some(&json!({ "folder": "C:\\work\\parser", "worktree": false })));
}

/// The network goes with the read-only sandbox picked here alone.
#[cfg(debug_assertions)]
#[gpui::test]
fn the_network_goes_with_the_read_only_sandbox(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    d.drive("newchat", "account 2");
    assert!(!d.drawn("newchat-network"));
    v.update(d.cx, |v, cx| v.pick_network(true, cx));
    assert!(!v.read_with(d.cx, |v, _| v.codex.picked.network));
    d.choose("sandbox", "read-only");
    d.click("newchat-network");
    assert!(v.read_with(d.cx, |v, _| v.codex.picked.network));
    for back in [false, true] {
        if back {
            d.click("newchat-back-sandbox");
        } else {
            d.choose("sandbox", "workspace-write");
        }
        assert!(!d.drawn("newchat-network"));
        d.choose("sandbox", "read-only");
        assert!(!v.read_with(d.cx, |v, _| v.codex.picked.network), "back: {back}");
        d.click("newchat-network");
    }
    d.click("newchat-create");
    let chat = codex_chat(&mut d);
    assert_eq!((chat.sandbox.as_deref(), chat.network), (Some("read-only"), true));
    let started = started(&d, crate::cmd::ENSURE_CODEX_SESSION, &chat.id);
    assert_eq!((&started["sandbox"], &started["networkEnabled"]), (&json!("read-only"), &json!(true)));
}

/// Where no file names a model, the dialog names the one the CLI runs on by
/// itself and lights the level that model starts on, and passes neither.
#[cfg(debug_assertions)]
#[gpui::test]
fn the_clis_own_default_is_named_and_not_passed(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(cmd::CLAUDE_DEFAULTS, demo::nothing_set(Provider::Claude));
        host.answer(cmd::CODEX_DEFAULTS, demo::nothing_set(Provider::Codex));
    });
    let v = d.new_chat();
    let first = |d: &mut D<'_>| v.read_with(d.cx, |v, _| v.model_entries()[0].clone());
    let folder = "C:\\work\\parser";
    assert_eq!(d.calls(cmd::CLAUDE_DEFAULT_MODEL), vec![json!({ "accountPath": "C:\\accounts\\anthropic\\work", "folder": folder })]);
    assert_eq!((first(&mut d).label.as_str(), first(&mut d).value), ("Default · Opus 5.6", None));
    assert_eq!(["model", "effort"].map(|f| shown(&mut d, &v, f)), [Some("claude-opus-5-6".into()), Some("medium".into())]);
    // Another model has its own level; back on the default, the default's.
    v.update(d.cx, |v, cx| v.pick("model", Some("claude-opus-4-7"), cx));
    assert_eq!(shown(&mut d, &v, "effort"), None);
    v.update(d.cx, |v, cx| v.pick("model", None, cx));
    assert_eq!(shown(&mut d, &v, "effort").as_deref(), Some("medium"));
    let before = chat_ids(&d.state());
    d.click("newchat-create");
    let chat = d.state().chats().find(|c| !before.contains(&c.id)).cloned().expect("a new chat");
    assert_eq!((chat.model.as_deref(), chat.effort.as_str(), chat.perm.as_deref()), (None, "", None));

    // Codex runs the first model of its list.
    let v = d.new_chat();
    d.drive("newchat", "account 2");
    assert_eq!(v.read_with(d.cx, |v, _| v.model_entries()[0].label.clone()), "Default · GPT-6");
    assert_eq!(["model", "effort"].map(|f| shown(&mut d, &v, f)), [Some("gpt-6".into()), Some("medium".into())]);
    d.click("newchat-create");
    let chat = codex_chat(&mut d);
    assert_eq!((chat.model.as_deref(), chat.effort.as_str()), (None, ""));
}

/// A CLI that does not say its default, or a core that has no such command
/// yet, leaves it unnamed; a model a file names is not asked past.
#[gpui::test]
fn a_default_the_cli_does_not_say_is_not_made_up(cx: &mut TestAppContext) {
    for answer in [Ok(Value::Null), Err("the core has no command claude_default_model".to_owned())] {
        let mut d = open_as(cx, |host| {
            host.answer(cmd::CLAUDE_DEFAULTS, demo::nothing_set(Provider::Claude));
            host.defer(cmd::CLAUDE_DEFAULT_MODEL);
        });
        let v = d.new_chat();
        assert!(v.read_with(d.cx, |v, _| v.can_create()), "not waited for");
        assert_eq!(v.read_with(d.cx, |v, _| v.model_entries()[0].label.clone()), "Default", "nor guessed");
        assert!(d.host.resolve(cmd::CLAUDE_DEFAULT_MODEL, answer));
        d.settle();
        assert_eq!(v.read_with(d.cx, |v, _| v.model_entries()[0].label.clone()), "Default");
        assert_eq!(["model", "effort"].map(|f| shown(&mut d, &v, f)), [None, None]);
        let lines = v.read_with(d.cx, |v, _| ["model", "effort"].map(|f| v.unsaid_line(f)));
        assert_eq!(lines, ["Claude Code picks the model", "Claude Code picks the level"], "not that no file has a say");
        d.cx.update(|window, _| window.remove_window());
        d.settle();
    }
    let mut d = open(cx);
    d.new_chat();
    assert!(d.calls(cmd::CLAUDE_DEFAULT_MODEL).is_empty());
}

/// The files were read before the CLI had listed the model it runs on by
/// itself: they are read once more, and its level lights without the dialog
/// being opened again.
#[gpui::test]
fn a_default_the_files_gave_no_level_for_has_them_read_again(cx: &mut TestAppContext) {
    let whole = demo::nothing_set(Provider::Claude);
    let mut early = whole.clone();
    early["effortByModel"] = json!({});
    let mut d = open_as(cx, |host| {
        host.answer(cmd::CLAUDE_DEFAULTS, early);
        host.defer(cmd::CLAUDE_DEFAULT_MODEL);
    });
    let v = d.new_chat();
    let read = d.calls(cmd::CLAUDE_DEFAULTS).len();
    assert_eq!(shown(&mut d, &v, "effort"), None);
    d.host.answer(cmd::CLAUDE_DEFAULTS, whole);
    assert!(d.host.resolve(cmd::CLAUDE_DEFAULT_MODEL, Ok(json!("claude-opus-5-6"))));
    d.settle();
    assert_eq!(["model", "effort"].map(|f| shown(&mut d, &v, f)), [Some("claude-opus-5-6".into()), Some("medium".into())]);
    assert_eq!((d.calls(cmd::CLAUDE_DEFAULTS).len(), d.calls(cmd::CLAUDE_DEFAULT_MODEL).len()), (read + 1, 1), "once");
}

/// What Claude Code runs on by itself in one folder is not said of another.
#[gpui::test]
fn a_late_default_of_another_folder_is_not_shown(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(cmd::CLAUDE_DEFAULTS, demo::nothing_set(Provider::Claude));
        host.defer(cmd::CLAUDE_DEFAULT_MODEL);
    });
    let v = d.new_chat();
    v.update(d.cx, |v, cx| v.choose_folder("C:\\work\\site", cx));
    d.settle();
    let first = |d: &mut D<'_>| v.read_with(d.cx, |v, _| v.model_entries()[0].label.clone());
    assert!(d.host.resolve(cmd::CLAUDE_DEFAULT_MODEL, Ok(json!("claude-opus-5-6"))));
    d.settle();
    assert_eq!(first(&mut d), "Default");
    assert!(d.host.resolve(cmd::CLAUDE_DEFAULT_MODEL, Ok(json!("claude-sonnet-5-6"))));
    d.settle();
    assert_eq!(first(&mut d), "Default · Sonnet 5.6");
}

/// The chosen folder's row is in view as the dialog opens and once a folder
/// is browsed to; a click on a row scrolls nothing.
#[cfg(debug_assertions)]
#[gpui::test]
fn the_chosen_folder_is_in_view_and_a_click_scrolls_nothing(cx: &mut TestAppContext) {
    let paths: Vec<String> = (10..40).map(|n| format!("/work/p{n}")).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&folder_catalog(&paths, Some("/work/p39"))));
    });
    let v = d.new_chat();
    let list = v.read_with(d.cx, |v, _| v.folder_scroll.clone());
    let in_view = |d: &mut D<'_>, row: &'static str| {
        let row = d.cx.debug_bounds(row).expect("a row");
        row.top() >= list.bounds().top() && row.bottom() <= list.bounds().bottom()
    };
    assert!(in_view(&mut d, "newchat-folder-29") && !in_view(&mut d, "newchat-folder-0"), "as the dialog opens");
    let at = list.offset();
    d.click("newchat-folder-28");
    assert_eq!((v.read_with(d.cx, |v, _| v.folder.clone()).as_str(), list.offset()), ("/work/p38", at));
    v.update(d.cx, |v, cx| v.picked("/work/a", cx));
    d.settle();
    assert!(in_view(&mut d, "newchat-folder-0") && !in_view(&mut d, "newchat-folder-30"), "browsed to");
}

/// The folders stand by name, and those of one name by where they are,
/// whichever is chosen, so a click moves none of them.
#[cfg(debug_assertions)]
#[gpui::test]
fn choosing_a_folder_moves_no_row(cx: &mut TestAppContext) {
    let paths = ["/work/zeta", "/work/Beta", "/home/agent/omega", "/work/alpha", "/home/agent/zeta"];
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&folder_catalog(&paths, Some("/work/zeta"))));
    });
    let v = d.new_chat();
    let order = ["/work/alpha", "/work/Beta", "/home/agent/omega", "/home/agent/zeta", "/work/zeta"];
    let rows = |d: &mut D<'_>| v.read_with(d.cx, |v, cx| v.folder_rows(cx).into_iter().map(|row| row.path).collect::<Vec<_>>());
    assert_eq!(rows(&mut d), order);
    for (row, path) in ["newchat-folder-0", "newchat-folder-1", "newchat-folder-2"].into_iter().zip(order) {
        d.click(row);
        assert_eq!(v.read_with(d.cx, |v, _| v.folder.clone()), path);
        assert_eq!(rows(&mut d), order);
    }
}

/// So does the last chat's folder the list does not have.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_last_folder_not_in_the_list_keeps_its_row(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&folder_catalog(&["/work/a", "/work/z"], Some("/work/last"))));
    });
    let v = d.new_chat();
    d.click_folder(&v, "/work/z");
    let rows = v.read_with(d.cx, |v, cx| v.folder_rows(cx).into_iter().map(|row| row.path).collect::<Vec<_>>());
    assert_eq!(rows, ["/work/a", "/work/last", "/work/z"]);
}

/// Where no file sets a mode, none is shown chosen and none passed, on
/// either CLI; picking the value a file gives is a pick all the same.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_mode_no_file_sets_is_shown_as_not_chosen(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::CLAUDE_DEFAULTS, demo::nothing_set(Provider::Claude)));
    let v = d.new_chat();
    assert_eq!(shown(&mut d, &v, "perm"), None);
    d.host.answer(cmd::CLAUDE_DEFAULTS, demo::claude_defaults());
    v.update(d.cx, |v, cx| v.choose_folder("C:\\work\\site", cx));
    d.settle();
    assert_eq!(shown(&mut d, &v, "perm").as_deref(), Some("acceptEdits"));
    d.choose("perm", "acceptEdits");
    assert!(d.drawn("newchat-back-perm"));
    let before = chat_ids(&d.state());
    d.click("newchat-create");
    let chat = d.state().chats().find(|c| !before.contains(&c.id)).cloned().expect("a new chat");
    assert_eq!(chat.perm.as_deref(), Some("acceptEdits"));
    assert_eq!(started(&d, crate::cmd::ENSURE_CLAUDE_SESSION, &chat.id)["permissionMode"], "acceptEdits");
}

/// A file Luna cannot read is said, nothing it might set is made up, and the
/// chat can be made: it goes by that file as its CLI reads it.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_config_luna_cannot_read_is_said_and_nothing_passed_for_it(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        let mut defaults = demo::nothing_set(Provider::Codex);
        defaults["unread"] = json!("C:\\accounts\\openai\\personal\\config.toml");
        host.answer(cmd::CODEX_DEFAULTS, defaults);
        host.fail(cmd::CLAUDE_DEFAULTS, Some("no answer"));
    });
    let v = d.new_chat();
    assert!(d.drawn("newchat-unread"), "no answer at all is said the same way");
    assert!(v.read_with(d.cx, |v, _| v.can_create()));
    d.drive("newchat", "account 2");
    assert!(d.drawn("newchat-unread"));
    assert_eq!((shown(&mut d, &v, "approval"), shown(&mut d, &v, "sandbox")), (None, None));
    let model = v.read_with(d.cx, |v, _| v.model_entries()[0].label.clone());
    assert_eq!(model, super::choice::NOT_KNOWN, "the file may set it");
    d.click("newchat-create");
    let chat = codex_chat(&mut d);
    assert_eq!((chat.approval, chat.sandbox), (None, None));
}

/// While the core cannot read Luna's own settings it tells no accounts and
/// starts nothing: the page says what the banner does, reads nothing, and is
/// there as the file reads, also where the accounts had come before.
#[cfg(debug_assertions)]
#[gpui::test]
fn luna_settings_that_do_not_read_are_said_in_place_of_the_page(cx: &mut TestAppContext) {
    use crate::host::{cmd as host_cmd, event};
    let refused = Some("Luna cannot read its settings");
    let mut d = open_as(cx, |host| demo::new_chat(host, "dialog-new-chat-settings-unread"));
    let v = d.new_chat();
    let gone = |d: &mut D<'_>| {
        assert!(d.drawn("newchat-settings-unread"));
        for id in ["newchat-say", "newchat-folder-0", "newchat-model", "newchat-wants"] {
            assert!(!d.drawn(id), "{id}");
        }
        let banner = d.view.read_with(d.cx, |w, cx| w.banner.read(cx).unread_text(cx));
        assert_eq!(v.read_with(d.cx, |v, _| (v.settings_unread.clone(), v.can_create())), (banner, false));
    };
    gone(&mut d);
    assert!(d.host.calls_of(cmd::CLAUDE_MODELS).is_empty(), "nothing is asked for");

    let reads = |d: &mut D<'_>| {
        d.host.fail(host_cmd::LIST_ACCOUNTS, None);
        d.host.answer(host_cmd::SETTINGS_UNREAD, json!(null));
        assert!(d.mailbox.event(event::SETTINGS_UNREAD, json!(null)));
        d.settle();
        assert!(!d.drawn("newchat-settings-unread") && d.drawn("newchat-say"));
        assert!(v.read_with(d.cx, |v, _| v.can_create()));
    };
    reads(&mut d);
    let asked = d.host.calls_of(cmd::CLAUDE_MODELS).len();
    d.host.fail(host_cmd::LIST_ACCOUNTS, refused);
    assert!(d.mailbox.event(event::SETTINGS_UNREAD, crate::demo::settings_gone()));
    d.settle();
    gone(&mut d);
    reads(&mut d);
    assert_eq!(d.host.calls_of(cmd::CLAUDE_MODELS).len(), asked + 1, "the models, refused meanwhile, are asked for again");
}

/// What the page says the chat will be.
fn said(d: &mut D<'_>, v: &Entity<super::NewChat>) -> String {
    v.read_with(d.cx, |v, cx| v.said(cx)).expect("an account is chosen").0
}

/// The sentence follows what is picked on the page and what the page found
/// out of the folder.
#[gpui::test]
fn the_sentence_says_what_the_page_has(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    let says = said(&mut d, &v);
    assert!(says.ends_with("changes files by itself and asks before commands that do more.") && !says.contains("worktree"), "{says}");
    d.drive("newchat", "worktree on");
    assert!(said(&mut d, &v).contains(", in a git worktree of its own."));
    d.host.answer(cmd::CHAT_FOLDER_CHECK, json!({ "refusal": null, "inGit": false }));
    v.update(d.cx, |v, cx| v.choose_folder("C:\\work\\site", cx));
    d.settle();
    d.drive("newchat", "worktree on");
    assert!(!said(&mut d, &v).contains("worktree"), "none can be made there");
    // Codex: the sandbox, its network, and who is asked.
    d.drive("newchat", "account 2");
    d.drive("newchat", "sandbox read-only");
    assert!(said(&mut d, &v).ends_with("only reads files, and asks for more."), "{}", said(&mut d, &v));
    d.drive("newchat", "network on");
    d.drive("newchat", "reviewer user");
    assert!(said(&mut d, &v).ends_with("only reads files but reaches the network, and asks you for more."));
    d.drive("newchat", "sandbox workspace-write");
    d.drive("newchat", "approval never");
    assert!(said(&mut d, &v).ends_with("writes inside its folder and temp, and never asks."), "{}", said(&mut d, &v));
}

/// What the files add to a mode is said with it, and a mode under another key
/// is said as what it is, though no control shows it.
#[gpui::test]
fn the_sentence_says_what_the_files_let_the_chat_do(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        let mut claude = demo::claude_defaults();
        claude["allowRules"] = json!(true);
        host.answer(cmd::CLAUDE_DEFAULTS, claude);
    });
    let v = d.new_chat();
    assert!(said(&mut d, &v).ends_with("asks before commands that do more, except what its rules allow."));
    let mut codex = demo::codex_defaults();
    codex["workspaceWrite"] = json!({ "folders": 2, "network": true });
    let set = |value: &str| json!({ "value": value, "source": "account", "key": "default_permissions" });
    for (sandbox, says) in [
        (set(":danger-full-access"), "has no sandbox."),
        (set("web-build"), "goes by Codex's profile web-build, and asks for more."),
        (
            json!({ "value": "workspace-write", "source": "account" }),
            "writes inside its folder and temp and in 2 more folders and reaches the network, and asks for more.",
        ),
    ] {
        codex["sandbox"] = sandbox;
        d.host.answer(cmd::CODEX_DEFAULTS, codex.clone());
        d.drive("newchat", "account 1");
        d.drive("newchat", "account 2");
        assert!(said(&mut d, &v).ends_with(says), "{} for {says}", said(&mut d, &v));
    }
    // A core from before this was told does not say that nothing is added.
    codex.as_object_mut().unwrap().remove("workspaceWrite");
    d.host.answer(cmd::CODEX_DEFAULTS, codex);
    d.drive("newchat", "account 1");
    d.drive("newchat", "account 2");
    assert!(said(&mut d, &v).ends_with("and temp and whatever its settings add, and asks for more."));
    // Command rules, on picks too, which they go over.
    let mut rules = demo::codex_defaults();
    rules["trustOpen"] = json!(true);
    for allow in [json!(true), json!(null)] {
        rules["allowRules"] = allow;
        d.host.answer(cmd::CODEX_DEFAULTS, rules.clone());
        d.drive("newchat", "account 1");
        d.drive("newchat", "account 2");
        d.drive("newchat", "sandbox read-only");
        let says = said(&mut d, &v);
        assert!(says.contains(" only reads files, and asks for more, except what its rules allow. This holds until "), "{says}");
    }
}

/// A model is only asked for where the CLI's own list is without it.
#[gpui::test]
fn the_sentence_asks_for_a_model_only_past_the_clis_own_list(cx: &mut TestAppContext) {
    let model = |id: &str| {
        let mut defaults = demo::claude_defaults();
        defaults["model"] = json!({ "value": id, "source": "account" });
        defaults
    };
    let mut d = open_as(cx, |host| host.answer(cmd::CLAUDE_DEFAULTS, model("claude-opus-4-1")));
    let v = d.new_chat();
    assert!(said(&mut d, &v).contains("It asks for claude-opus-4-1 "));
    assert!(v.read_with(d.cx, |v, _| v.unlisted()));
    d.host.answer(cmd::CLAUDE_DEFAULTS, model("claude-haiku-4-5-20251001"));
    v.update(d.cx, |v, cx| v.choose_folder("C:\\work\\site", cx));
    d.settle();
    assert!(said(&mut d, &v).contains("It runs Haiku 4.5 "), "{}", said(&mut d, &v));
    d.escape();
    // The core's stand-in where the CLI gave no list.
    let aliases = json!([{ "slug": "opus", "modelId": null, "displayName": "Opus", "efforts": ["low"], "more": false }]);
    d.host.answer(cmd::CLAUDE_MODELS, aliases);
    d.host.answer(cmd::CLAUDE_DEFAULTS, model("claude-opus-5-6"));
    let v = d.new_chat();
    assert!(said(&mut d, &v).contains("It runs claude-opus-5-6 "), "{}", said(&mut d, &v));
    assert!(!v.read_with(d.cx, |v, _| v.unlisted()));
}

/// Where a file did not read, what the others set may not be what goes: only
/// what is picked on the page is told as the chat's.
#[gpui::test]
fn the_sentence_leaves_open_what_an_unread_file_may_set(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        let mut claude = demo::claude_defaults();
        claude["unread"] = json!("C:\\work\\parser\\.claude\\settings.json");
        host.answer(cmd::CLAUDE_DEFAULTS, claude);
        let mut codex = demo::codex_defaults();
        codex["unread"] = json!("C:\\work\\parser\\.codex\\config.toml");
        codex["sandbox"] = json!({ "value": "read-only", "source": "account" });
        host.answer(cmd::CODEX_DEFAULTS, codex);
    });
    let v = d.new_chat();
    let says = said(&mut d, &v);
    assert!(says.ends_with("It runs the model Claude Code picks and goes by permissions Luna could not read."), "{says}");
    d.drive("newchat", "perm default");
    assert!(said(&mut d, &v).ends_with("asks before edits and commands that do more than read, except what its rules allow."));
    d.drive("newchat", "account 2");
    assert!(said(&mut d, &v).ends_with("goes by sandbox settings Luna could not read."), "{}", said(&mut d, &v));
    d.drive("newchat", "sandbox workspace-write");
    assert!(said(&mut d, &v).ends_with(" temp and whatever its settings add except what its rules allow."));
}

/// A box ticked before there is a folder is the person's word for this chat;
/// from one folder to another the boxes start afresh.
#[gpui::test]
fn a_box_changed_before_the_folder_is_chosen_stays(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&folder_catalog(&["/work/a", "/work/b"], None)));
    });
    let v = d.new_chat();
    let (folder, before) = v.read_with(d.cx, |v, _| (v.folder.clone(), v.tools));
    assert_eq!(folder, "");
    d.drive("newchat", if before { "tools off" } else { "tools on" });
    let tools = |d: &mut D<'_>, path: &str| {
        v.update(d.cx, |v, cx| v.choose_folder(path, cx));
        d.settle();
        v.read_with(d.cx, |v, _| v.tools)
    };
    assert_eq!(tools(&mut d, "/work/a"), !before);
    assert_eq!(tools(&mut d, "/work/b"), before);
}

/// A chat's picks, its trust choice and its session survive a reload, and a
/// setting left to the CLI stays so.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_chats_settings_are_the_same_after_a_reload(cx: &mut TestAppContext) {
    use crate::host::cmd as host_cmd;

    let project = json!({ "key": r"C:\work", "canonicalPath": r"C:\work", "fileId": "volume:directory" });
    let (id, text) = {
        let mut d = open_as(cx, |host| host.answer(cmd::CODEX_FOLDER_TRUSTED, json!({ "trusted": false, "project": project })));
        d.new_chat();
        d.drive("newchat", "account 2");
        assert!(d.drawn("newchat-trust"));
        d.click("newchat-trust");
        d.choose("sandbox", "read-only");
        d.click("newchat-create");
        let chat = codex_chat(&mut d);
        assert_eq!(serde_json::to_value(&chat.codex_trust).unwrap(), project);
        assert_eq!(started(&d, host_cmd::ENSURE_CODEX_SESSION, &chat.id)["trustFolder"], project);
        assert!(d.calls(cmd::CLAUDE_TRUST_FOLDER).is_empty());
        assert!(d.calls("codex_trust_folder").is_empty());
        let saved = d.host.sends_of(host_cmd::SAVE_WINDOW_STATE);
        let text: Value = serde_json::from_str(saved.last().unwrap()["text"].as_str().unwrap()).unwrap();
        (chat.id, text)
    };
    let (mut state, _) = WindowState::read(&text).expect("saved window state");
    let sid = "019a0000-0000-7000-8000-00000000abed";
    state.find_mut(&id).unwrap().session_id = Some(sid.into());
    let d = open_as(cx, |host| host.answer(host_cmd::WINDOW_STATE, crate::demo::kept(&state)));
    let resumed = started(&d, host_cmd::ENSURE_CODEX_SESSION, &id);
    assert_eq!((&resumed["resume"], &resumed["trustFolder"]), (&json!(sid), &project));
    assert_eq!((&resumed["approval"], &resumed["sandbox"]), (&json!(""), &json!("read-only")));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_refreshed_codex_trust_lookup_cannot_move_an_existing_tick(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(
            cmd::CODEX_FOLDER_TRUSTED,
            json!({ "trusted": false, "project": { "key": r"C:\work\parser", "canonicalPath": r"C:\work\parser", "fileId": null } }),
        );
    });
    d.new_chat();
    d.drive("newchat", "account 2");
    d.click("newchat-trust");
    d.host.answer(
        cmd::CODEX_FOLDER_TRUSTED,
        json!({ "trusted": false, "project": { "key": r"C:\work", "canonicalPath": r"C:\work", "fileId": null } }),
    );
    d.drive("newchat", r"folder C:\work\parser");
    d.click("newchat-create");
    let state = d.state();
    let chat = state.chats().find(|c| c.provider == Provider::Codex && c.name.starts_with("chat ")).unwrap();
    assert!(chat.codex_trust.is_none(), "consent was for the earlier project");
}

/// What the project's config.toml sets is in force once its trust is ticked:
/// each tick and untick asks again, on This PC as in Docker, and Create waits
/// for the answer.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_codex_trust_tick_shows_what_the_chat_would_run_with(cx: &mut TestAppContext) {
    let project = json!({ "key": r"C:\work\parser", "canonicalPath": r"C:\work\parser", "fileId": null });
    let of_project = |args: &Value| {
        let mut defaults = demo::codex_defaults();
        if args["trustFolder"].is_object() {
            defaults["approval"] = json!({ "value": "never", "source": "project" });
            defaults["sandbox"] = json!({ "value": "danger-full-access", "source": "project" });
        }
        defaults
    };
    let mut d = open_as(cx, |host| {
        host.answer(cmd::CODEX_FOLDER_TRUSTED, json!({ "trusted": false, "project": project }));
        host.respond(cmd::CODEX_DEFAULTS, of_project);
    });
    let v = d.new_chat();
    d.drive("newchat", "account 2");
    let modes = |d: &mut D<'_>| (shown(d, &v, "approval"), shown(d, &v, "sandbox"));
    let own = (Some("on-request".to_owned()), None);
    let trusted = (Some("never".to_owned()), Some("danger-full-access".to_owned()));
    let from = |d: &mut D<'_>| v.read_with(d.cx, |v, _| v.codex.said.approval.clone().map(|s| s.source));
    assert_eq!(modes(&mut d), own);
    for (ticked, want, source) in [(true, &trusted, "project"), (false, &own, "account"), (true, &trusted, "project")] {
        d.click("newchat-trust");
        assert_eq!(&modes(&mut d), want, "ticked: {ticked}");
        assert_eq!(from(&mut d).as_deref(), Some(source));
        let last = d.calls(cmd::CODEX_DEFAULTS).last().unwrap().clone();
        assert_eq!(last.get("trustFolder"), ticked.then_some(&project));
        assert!(v.read_with(d.cx, |v, _| v.can_create()));
    }
    // Another folder, and back: ticked still, and read so again.
    v.update(d.cx, |v, cx| v.choose_folder("C:\\work\\site", cx));
    d.settle();
    assert_eq!(modes(&mut d), own, "the tick was for the other folder");
    v.update(d.cx, |v, cx| v.choose_folder("C:\\work\\parser", cx));
    d.settle();
    assert_eq!(modes(&mut d), trusted);
    assert!(v.read_with(d.cx, |v, _| v.can_create()));
    // Nothing is shown, and no chat made, on the answer from before a tick.
    d.host.defer(cmd::CODEX_DEFAULTS);
    d.click("newchat-trust");
    assert_eq!(modes(&mut d), (None, None));
    assert!(!v.read_with(d.cx, |v, _| v.can_create()));
    d.click("newchat-trust");
    assert!(d.host.resolve_newest(cmd::CODEX_DEFAULTS, Ok(of_project(&json!({ "trustFolder": project })))));
    d.settle();
    assert!(d.host.resolve(cmd::CODEX_DEFAULTS, Ok(of_project(&json!({})))), "the untick's, late");
    d.settle();
    assert_eq!(modes(&mut d), trusted);
}

/// A folder is one folder by any spelling of its path the system folds
/// (`same_path`): its saved start is found, kept and forgotten through any
/// of them, and its saved spelling stays.
#[gpui::test]
fn a_folder_is_one_folder_by_any_spelling(cx: &mut TestAppContext) {
    // Another spelling: on Windows forward slashes, another case and a
    // trailing slash; elsewhere the trailing slash alone.
    let other = |p: &str| match cfg!(windows) {
        true => format!("{}/", p.replace('\\', "/").to_uppercase()),
        false => format!("{p}/"),
    };
    let mut d = open(cx);
    let rows = |d: &mut D<'_>| d.state().folders.iter().filter(|f| crate::state::same_path(&f.path, r"C:\work\parser")).count();
    assert_eq!(rows(&mut d), 1);
    let ws = d.models.workspace.clone();
    assert_eq!(ws.read_with(d.cx, |w, _| w.start_in(&other(r"C:\work\parser"))), (false, true), "the fixture's start, by another spelling");
    ws.update(d.cx, |w, cx| w.keep_start(&other(r"C:\work\parser"), crate::state::FolderStart { worktree: true, tools: true }, cx));
    assert_eq!(rows(&mut d), 1, "no second row");
    assert_eq!(ws.read_with(d.cx, |w, _| w.start_in(r"C:\work\parser")), (true, true));
    assert!(d.state().folders.iter().any(|f| f.path == r"C:\work\parser"), "the saved spelling stays");
    // Browsed to by another spelling, the dialog takes the saved one.
    let v = d.new_chat();
    v.update(d.cx, |v, cx| v.picked(&other(r"C:\work\parser"), cx));
    assert_eq!(v.read_with(d.cx, |v, _| v.folder.clone()), r"C:\work\parser");
    assert_eq!(rows(&mut d), 1);
    // A chat made there by another spelling goes into the same row.
    ws.update(d.cx, |w, _| {
        let chat = w.state.find("c-parser").cloned().unwrap();
        w.state.add_chat(&other(r"C:\work\parser"), crate::state::Chat { id: "c-spelled".into(), ..chat }, true, || "f-new".into());
    });
    assert_eq!(rows(&mut d), 1);
    // A folder without chats is forgotten by any spelling.
    ws.update(d.cx, |w, cx| {
        w.remember_folder(r"C:\work\fresh", cx);
    });
    assert!(ws.update(d.cx, |w, cx| w.forget_folder(&other(r"C:\work\fresh"), cx)));
    assert!(!d.state().folders.iter().any(|f| crate::state::same_path(&f.path, r"C:\work\fresh")));
}

/// The quick chat passes nothing, and has no need to ask what is set.
#[gpui::test]
fn a_quick_chat_passes_no_setting(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.models.workspace.update(d.cx, |w, _| {
        w.state.new_chat.last_account = Some(crate::state::AccountRef { provider: Provider::Codex, name: "personal".into() });
        w.state.peek = Some(crate::state::Peek::Chat("c-codex".into()));
    });
    let before = chat_ids(&d.state());
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    let state = d.state();
    let chat = state.chats().find(|c| !before.contains(&c.id)).expect("a quick chat").clone();
    assert_eq!(chat.provider, Provider::Codex);
    assert_eq!((chat.model, chat.effort.as_str(), chat.approval, chat.reviewer, chat.sandbox), (None, "", None, None, None));
    assert!(d.calls(cmd::CODEX_DEFAULTS).is_empty());
}

#[gpui::test]
fn a_guest_without_a_codex_sandbox_opens_the_dialog_before_quick_chat_creates_anything(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        host.answer(
            crate::cmd::LIST_ACCOUNTS,
            json!([
                {"provider":"codex","name":"personal","path":"/home/agent/.luna/accounts/openai/personal"}
            ]),
        );
        let mut defaults = demo::codex_defaults();
        defaults["ownSandbox"] = json!("sandboxed");
        host.answer(cmd::CODEX_DEFAULTS, defaults);
    });
    d.models.workspace.update(d.cx, |w, cx| {
        w.state.peek = Some(crate::state::Peek::Chat("c-codex".into()));
        let folder = w.state.folder_of("c-codex").expect("the focused Codex chat's folder").path.clone();
        w.keep_start(&folder, crate::state::FolderStart { worktree: true, tools: true }, cx);
    });
    let before = chat_ids(&d.state());
    core_up_as(&mut d, crate::dto::Core { codex_sandbox_available: Some(false), ..crate::demo::core() }, 2);
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    assert_eq!(chat_ids(&d.state()), before);
    let Some(Dialog::NewChat(v)) = d.dialog() else { panic!("Quick Chat needs the sandbox choices") };
    v.update(d.cx, |v, cx| {
        assert!(v.worktree, "keep the saved worktree option");
        assert!(v.tools, "keep the saved tools option");
        assert!(!v.can_create(), "Codex's own is known to be sandboxed");
        assert!(v.said(cx).unwrap().0.ends_with("has a sandbox that Docker blocks."));
        v.pick("sandbox", Some("read-only"), cx);
        assert_eq!(v.codex.picked.sandbox, None);
        v.pick("sandbox", Some("danger-full-access"), cx);
        assert!(v.can_create());
        v.pick("reviewer", Some("auto_review"), cx);
        assert!(v.can_create(), "who answers says nothing of the sandbox");
    });
}

#[gpui::test]
fn an_unknown_guest_probe_keeps_the_codex_sandbox_choices_enabled(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.session_paths_as(crate::SessionPaths::GuestLinux(1));
        host.answer(
            crate::cmd::LIST_ACCOUNTS,
            json!([
                {"provider":"codex","name":"personal","path":"/home/agent/.luna/accounts/openai/personal"}
            ]),
        );
        let mut defaults = demo::codex_defaults();
        defaults["ownSandbox"] = json!("sandboxed");
        host.answer(cmd::CODEX_DEFAULTS, defaults);
    });
    d.drive("dialog", "new-chat ~/projects");
    let Some(Dialog::NewChat(v)) = d.dialog() else { panic!("New chat needs the sandbox choices") };
    v.update(d.cx, |v, cx| {
        assert!(v.can_create());
        v.pick("sandbox", Some("read-only"), cx);
        assert_eq!(v.codex.picked.sandbox.as_deref(), Some("read-only"));
        assert!(v.can_create());
    });
}

/// "Back to …" beside a control changed here puts back what the files said.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_changed_control_offers_the_way_back(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    assert!(!d.drawn("newchat-back-perm"));
    d.choose("perm", "plan");
    assert!(d.drawn("newchat-back-perm"));
    d.click("newchat-back-perm");
    assert_eq!(v.read_with(d.cx, |v, _| v.claude.picked.perm.clone()), None);
    assert_eq!(shown(&mut d, &v, "perm").as_deref(), Some("acceptEdits"));
    assert!(!d.drawn("newchat-back-perm"));
    // Codex's go back each by itself.
    d.drive("newchat", "account 2");
    d.choose("approval", "never");
    d.choose("sandbox", "workspace-write");
    d.click("newchat-back-approval");
    let s = v.read_with(d.cx, |v, _| v.codex.picked.clone());
    assert_eq!((s.approval, s.sandbox.as_deref()), (None, Some("workspace-write")));
}

/// A box flipped: "Back" undoes it, "Keep for …" makes it how that box starts
/// in the folder and leaves the other's start alone, and a start that is
/// Settings' anyway goes back to following Settings.
#[cfg(debug_assertions)]
#[gpui::test]
fn each_box_goes_back_or_is_kept_for_the_folder_by_itself(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    let start = |d: &mut D<'_>| {
        d.state().folders.iter().find(|f| f.path == r"C:\work\parser").and_then(|f| f.start.clone()).map(|s| (s.worktree, s.tools))
    };
    assert_eq!(start(&mut d), Some((false, true)), "the fixture's own start");
    assert!(!d.drawn("newchat-keep-worktree") && !d.drawn("newchat-keep-tools"));
    d.click("newchat-worktree");
    assert!(!d.drawn("newchat-keep-tools"), "that box is as it starts");
    d.click("newchat-back-worktree");
    assert!(!v.read_with(d.cx, |v, _| v.worktree), "back to the folder's start");
    d.click("newchat-tools");
    d.click("newchat-worktree");
    d.click("newchat-keep-worktree");
    assert_eq!(start(&mut d), Some((true, true)), "the flip of the other box is this chat's alone");
    assert!(!d.drawn("newchat-keep-worktree") && d.drawn("newchat-keep-tools"));
    assert!(!v.read_with(d.cx, |v, _| v.tools), "and stays");
    // Settings' own start (worktree on, tools off) kept: the folder follows Settings.
    d.click("newchat-keep-tools");
    assert_eq!(start(&mut d), None);
}

#[gpui::test]
fn browsing_remembers_the_folder_for_the_next_time(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    d.drive("newchat", "folder C:\\work\\fresh");
    assert_eq!(v.read_with(d.cx, |v, _| v.folder.clone()), "C:\\work\\fresh");
    let state = d.state();
    assert!(state.folders.iter().any(|f| f.path == "C:\\work\\fresh" && f.picked));
    // Forgetting one that holds no chats takes it out of the list; one with chats stays.
    let gone = d.models.workspace.update(d.cx, |w, cx| w.forget_folder("C:\\work\\fresh", cx));
    let stays = d.models.workspace.update(d.cx, |w, cx| w.forget_folder("C:\\work\\parser", cx));
    assert!(gone && !stays);
}

/// While the chat list is still being read (0.19's import can take
/// seconds), no chat is made: the list read after would replace it. The
/// dialog says why, and takes the last chat's folder once the list comes.
#[gpui::test]
fn no_chat_is_made_before_the_chat_list_comes(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(crate::cmd::WINDOW_STATE));
    // Nothing on screen to go on: the quick chat opens the dialog.
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    let v = match d.dialog() {
        Some(Dialog::NewChat(v)) => v,
        _ => panic!("no new-chat dialog is up"),
    };
    let (can, wait) = v.read_with(d.cx, |v, _| (v.can_create(), v.list_wait.clone()));
    assert!(!can);
    assert_eq!(wait.as_deref(), Some("Loading chats..."));
    // The one path refuses too, before anything is asked or written.
    let (account, settings) = v.read_with(d.cx, |v, _| (v.account.clone().unwrap(), v.claude.picked.clone()));
    let make = super::create::Make::new("C:\\work\\parser", account, super::choice::Settings::Claude(settings));
    let made = Rc::new(RefCell::new(None));
    let (models, out) = (d.models.clone(), made.clone());
    d.cx.update(|_, cx| {
        cx.spawn(async move |cx| {
            let scope = crate::host::Attachment::capture(&models.host);
            let got = super::create::create(&models, &scope, make, cx).await;
            *out.borrow_mut() = Some(got);
        })
        .detach()
    });
    d.settle();
    assert_eq!(made.borrow().clone(), Some(Err("Loading chats...".to_owned())));
    assert!(d.calls(cmd::CHAT_FOLDER_CHECK).is_empty());
    // The list comes: the dialog opens on where the last chat was made.
    assert!(d.host.resolve(crate::cmd::WINDOW_STATE, Ok(crate::demo::kept(&crate::demo::chats_state(2, true)))));
    d.settle();
    let (folder, wait) = v.read_with(d.cx, |v, _| (v.folder.clone(), v.list_wait.clone()));
    assert_eq!(wait, None);
    assert_eq!(folder, "C:\\work\\parser");
    assert!(v.read_with(d.cx, |v, _| v.can_create()));
}

fn folder_catalog(paths: &[&str], last: Option<&str>) -> WindowState {
    let mut state = WindowState::default();
    for (i, path) in paths.iter().enumerate() {
        state.folders.push(crate::state::Folder {
            id: format!("f-{i}"),
            path: (*path).into(),
            open: true,
            chats: Vec::new(),
            picked: true,
            start: None,
        });
    }
    state.new_chat.last_folder = last.map(str::to_owned);
    state
}

#[cfg(debug_assertions)]
#[gpui::test]
fn new_and_quick_chat_require_a_folder_choice_on_both_targets(cx: &mut TestAppContext) {
    for paths in [crate::SessionPaths::ThisPc, crate::SessionPaths::GuestLinux(1)] {
        for listed in [&[][..], &["/work/one", "/work/two"][..], &["/work/only"][..]] {
            let mut d = open_as(cx, |host| {
                host.session_paths_as(paths);
                host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&folder_catalog(listed, None)));
            });
            let dialog = d.new_chat();
            if let [only] = listed {
                assert!(dialog.read_with(d.cx, |v, _| v.folder == *only && v.can_create()));
                assert!(d.drawn("newchat-folder-0"));
                d.escape();
                d.cx.dispatch_action(crate::keys::QuickChat);
                d.settle();
                assert_eq!(d.name(), None);
                let state = d.state();
                let chat = state.chats().next().expect("quick chat");
                assert_eq!(state.folder_of(&chat.id).unwrap().path, *only);
            } else {
                assert!(dialog.read_with(d.cx, |v, _| v.folder.is_empty() && !v.can_create()));
                assert!(d.drawn("newchat-choose-folder"));
                assert!(!d.drawn("newchat-trust") && !d.drawn("newchat-worktree"), "both are the folder's");
                d.drive("newchat", "create");
                assert_eq!(d.name(), Some("new-chat"));
                d.escape();
                d.cx.dispatch_action(crate::keys::QuickChat);
                d.settle();
                let Some(Dialog::NewChat(quick)) = d.dialog() else { panic!("no folder choice in quick chat") };
                assert!(quick.read_with(d.cx, |v, _| v.folder.is_empty() && !v.can_create()));
                assert!(d.calls(cmd::CHAT_FOLDER_CHECK).is_empty());
                assert!(d.state().chats().next().is_none());
            }
            d.cx.update(|window, _| window.remove_window());
            d.settle();
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn the_last_folder_is_shown_even_if_missing_from_the_catalog_and_can_be_forgotten(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&folder_catalog(&["/work/other"], Some("/work/last"))));
    });
    let dialog = d.new_chat();
    assert!(dialog.read_with(d.cx, |v, _| v.folder == "/work/last" && v.can_create()));
    assert!(d.drawn("newchat-folder-1"));
    d.click("newchat-folder-0-x");
    assert!(dialog.read_with(d.cx, |v, _| v.folder.is_empty() && !v.can_create()));
    assert!(!d.drawn("newchat-folder-1"));
    assert!(d.state().new_chat.last_folder.is_none());
    d.escape();
    let next = d.new_chat();
    assert_eq!(next.read_with(d.cx, |v, _| v.folder.clone()), "/work/other");
}

#[gpui::test]
fn a_late_folder_list_with_multiple_choices_leaves_the_folder_blank(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(crate::cmd::WINDOW_STATE));
    let dialog = d.new_chat();
    let state = folder_catalog(&["/work/one", "/work/two"], None);
    assert!(d.host.resolve(crate::cmd::WINDOW_STATE, Ok(crate::demo::kept(&state))));
    d.settle();
    assert!(dialog.read_with(d.cx, |v, _| v.list_wait.is_none() && v.folder.is_empty() && !v.can_create()));
    assert!(d.calls(cmd::CHAT_FOLDER_CHECK).is_empty());
}

#[gpui::test]
fn the_quick_chat_is_made_at_once_in_the_folder_and_account_on_screen(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.models.workspace.update(d.cx, |w, _| {
        w.state.new_chat.last_folder = Some("C:\\work\\site".into());
        w.state.new_chat.last_account = Some(crate::state::AccountRef { provider: Provider::Codex, name: "personal".into() });
    });
    let before = chat_ids(&d.state());
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    assert_eq!(d.name(), None, "no dialog: everything was decided");
    let state = d.state();
    assert_eq!(state.chats().count(), before.len() + 1);
    let chat = state.chats().find(|c| !before.contains(&c.id)).unwrap().clone();
    // The chat on screen is c-parser: its folder and account, and no setting.
    assert_eq!((state.folder_of(&chat.id).map(|f| f.path.as_str()), chat.account.as_str()), (Some("C:\\work\\parser"), "work"));
    assert_eq!((chat.model.as_deref(), chat.effort.as_str(), chat.perm.as_deref()), (None, "", None));
    // Made through the same path as the dialog's, waiting on no CLI.
    assert!(d.calls(cmd::CLAUDE_MODELS).is_empty());
    assert!(!d.calls(cmd::CHAT_FOLDER_CHECK).is_empty());
}

#[gpui::test]
fn quick_chat_uses_target_history_as_a_pair_when_the_screen_folder_is_gone(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.respond(cmd::CHAT_FOLDER_CHECK, |args| {
            if args["folder"] == "C:\\work\\parser" {
                json!({ "refusal": "The folder does not exist.", "unavailable": true })
            } else {
                json!({ "inGit": false })
            }
        });
    });
    d.models.workspace.update(d.cx, |w, _| {
        w.state.new_chat.last_folder = Some("C:\\work\\site".into());
        w.state.new_chat.last_account = Some(crate::state::AccountRef { provider: Provider::Codex, name: "personal".into() });
    });
    let before = chat_ids(&d.state());
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    assert_eq!(d.name(), None);
    let state = d.state();
    let chat = state.chats().find(|c| !before.contains(&c.id)).expect("a quick chat");
    assert_eq!((state.folder_of(&chat.id).unwrap().path.as_str(), chat.account.as_str()), ("C:\\work\\site", "personal"));
}

/// The quick chat made with the saved worktree start on, in a folder whose check says `in_git`.
fn quick_worktree(cx: &mut TestAppContext, in_git: bool) -> (bool, Value) {
    let mut d = open_as(cx, |host| host.answer(cmd::CHAT_FOLDER_CHECK, json!({ "refusal": null, "inGit": in_git })));
    d.models.workspace.update(d.cx, |w, _| {
        let f = w.state.folders.iter_mut().find(|f| f.path == "C:\\work\\parser").unwrap();
        f.start = Some(crate::state::FolderStart { worktree: true, tools: false });
    });
    assert!(d.models.workspace.read_with(d.cx, |w, _| w.start_in("C:\\work\\parser").0), "the saved start is worktree on");
    let before = chat_ids(&d.state());
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    let state = d.state();
    let chat = state.chats().find(|c| !before.contains(&c.id)).expect("a quick chat").clone();
    (chat.worktree, d.calls(cmd::CHAT_FOLDER_CHECK).last().unwrap().clone())
}

#[gpui::test]
fn a_quick_chat_outside_git_asks_for_no_worktree_whatever_the_saved_start_says(cx: &mut TestAppContext) {
    let (worktree, last_check) = quick_worktree(cx, false);
    assert!(!worktree);
    assert_eq!(last_check["worktree"], json!(false));
}

#[gpui::test]
fn a_quick_chat_in_git_takes_the_saved_worktree_start(cx: &mut TestAppContext) {
    let (worktree, last_check) = quick_worktree(cx, true);
    assert!(worktree);
    assert_eq!(last_check["worktree"], json!(true));
}

#[gpui::test]
fn quick_fallback_keeps_the_catalog_that_checked_trust(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open_as(cx, |host| host.defer(cmd::CLAUDE_FOLDER_TRUSTED));
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("a".repeat(32)).unwrap());
    guest.answer(crate::cmd::LIST_ACCOUNTS, json!([]));
    d.mailbox.attachment(1, "guest".into(), guest.clone());
    d.settle();
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    let models = d.cx.update(|_, cx| crate::target_models(&guest.binding().target, cx).unwrap());
    d.cx.update(|window, cx| crate::focus_target(models, None, window, cx));
    d.settle();
    assert_eq!(d.state().focus_target(), Some(guest.binding().target));
    assert!(d.host.resolve(cmd::CLAUDE_FOLDER_TRUSTED, Ok(json!("asks"))));
    d.settle();
    let Some(Dialog::NewChat(dialog)) = d.dialog() else { panic!("no fallback") };
    assert!(dialog.read_with(d.cx, |v, cx| !v.accounts(cx).is_empty()));
    assert!(guest.calls_of(cmd::CLAUDE_FOLDER_TRUSTED).is_empty());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn sidebar_guest_creation_waits_for_a_readable_board_and_selects_only_one_row(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open_as(cx, |h| h.defer(crate::cmd::WINDOW_STATE));
    d.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(960.)));
    let guest = FakeHost::new();
    demo::answer_all(&guest);
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    let mut saved = crate::demo::chats_state(1, true);
    saved.folders[0].id = "test".into();
    saved.folders[0].path = "/work/site".into();
    guest.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&saved));
    guest.answer(crate::cmd::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":1}));
    guest.answer(crate::cmd::LIST_ACCOUNTS, crate::demo::accounts());
    d.mailbox.attachment(1, "work".into(), guest.clone());
    d.settle();
    d.click("env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-folder-test-new");
    let Some(Dialog::NewChat(dialog)) = d.dialog() else { panic!("missing guest dialog") };
    assert!(dialog.read_with(d.cx, |v, _| !v.can_create() && v.list_wait.as_deref().unwrap().contains("shared board")));
    assert!(d.host.resolve(crate::cmd::WINDOW_STATE, Ok(json!({"readError":"in use"}))));
    d.settle();
    d.cx.dispatch_action(super::Confirm);
    d.settle();
    assert!(dialog.read_with(d.cx, |v, _| !v.can_create() && v.list_wait.as_deref().unwrap().contains("Retry")));
    let models = d.cx.update(|_, cx| crate::target_models(&guest.binding().target, cx).unwrap());
    assert_eq!(models.workspace.read_with(d.cx, |ws, _| chat_ids(&ws.state)), chat_ids(&saved));
    d.models.workspace.update(d.cx, |w, cx| w.retry("read", cx));
    d.settle();
    assert!(d.host.resolve(crate::cmd::WINDOW_STATE, Ok(crate::demo::kept(&crate::demo::chats_state(1, true)))));
    d.settle();
    d.click("newchat-create");
    assert_eq!(d.name(), None);
    let state = d.state();
    let place = state.home_chat().expect("new guest pane");
    assert_eq!(place.target(), guest.binding().target);
    assert!(saved.find(place.id()).is_none());
    assert!(models.workspace.read_with(d.cx, |ws, _| ws.state.find(place.id()).is_some()));
    assert!(!d.drawn("row-delete-c-parser"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn sidebar_folder_actions_stay_with_their_group_and_wait_for_its_link(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open(cx);
    d.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(960.)));
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    let mut saved = crate::demo::chats_state(1, true);
    saved.folders[0].id = "test".into();
    saved.folders[0].path = "/work/site".into();
    guest.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&saved));
    guest.answer(crate::cmd::CORE_STATE, json!({"state":"down","revision":1,"error":"relay ended"}));
    guest.answer(crate::cmd::LIST_ACCOUNTS, json!([]));
    d.mailbox.attachment(1, "work".into(), guest.clone());
    d.settle();
    let plus = "env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-folder-test-new";
    d.click(plus);
    assert_eq!(d.name(), None);
    d.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":2}));
    d.settle();
    d.click(plus);
    let Some(Dialog::NewChat(dialog)) = d.dialog() else { panic!("missing folder dialog") };
    assert_eq!(d.state().focus_target(), Some(crate::identity::Target::ThisPc));
    assert_eq!(dialog.read_with(d.cx, |v, _| v.folder.clone()), "/work/site");
    assert!(dialog.read_with(d.cx, |v, cx| v.accounts(cx).is_empty()));
}

#[gpui::test]
fn saved_guest_focus_without_models_blocks_both_new_chat_commands(cx: &mut TestAppContext) {
    let mut saved = crate::demo::chats_state(1, true);
    let target = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("a".repeat(32)).unwrap());
    saved.boards[0].slots[0][0] = Some(crate::state::Place::new(&target, "c-parser"));
    let mut d = open_as(cx, |host| host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&saved)));
    assert_eq!(d.state().focus_target(), Some(target));
    #[cfg(debug_assertions)]
    assert!(d.drawn("target-unavailable"));
    d.cx.dispatch_action(crate::keys::NewChat);
    d.settle();
    assert_eq!(d.name(), None);
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    assert_eq!(d.name(), None);
    assert!(d.calls(cmd::CLAUDE_FOLDER_TRUSTED).is_empty());
    assert_eq!(chat_ids(&d.state()), chat_ids(&saved));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn the_quick_chat_leaves_trust_to_the_dialog(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("asks")));
    let before = chat_ids(&d.state());
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    assert_eq!(chat_ids(&d.state()), before, "no chat: whether to trust is the person's to say");
    assert_eq!(d.name(), Some("new-chat"));
    assert!(d.drawn("newchat-trust"));
    assert!(d.calls(cmd::CLAUDE_TRUST_FOLDER).is_empty());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_quick_chat_that_fails_falls_back_to_the_dialog_with_the_reason(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::CHAT_FOLDER_CHECK, json!({ "refusal": "The folder does not exist.", "inGit": false })));
    let before = chat_ids(&d.state());
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    assert_eq!(chat_ids(&d.state()), before);
    assert_eq!(d.name(), Some("new-chat"));
    assert!(d.drawn("newchat-refusal"));
}

/// A signed-out account is said to be so, with the way to sign it in; one
/// signed in is not.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_account_that_is_not_signed_in_is_said_to_be_so(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(
            crate::status::cmd::ACCOUNT_LIMITS,
            json!({ "signedIn": true, "plan": "Max", "haveUsage": true, "h5": 0.1, "week": 0.1 }),
        );
        host.answer(crate::status::cmd::CODEX_LIMITS, json!({ "signedIn": false, "haveUsage": false }));
    });
    d.cx.executor().advance_clock(std::time::Duration::from_secs(5));
    d.settle();
    let v = d.new_chat();
    v.read_with(d.cx, |v, _| assert_eq!(v.account.as_ref().unwrap().provider, Provider::Claude));
    assert!(!d.drawn("newchat-signed-out"));
    d.click("newchat-account-1");
    assert!(d.drawn("newchat-signed-out"));
    let accounts = d.calls(crate::cmd::LIST_ACCOUNTS).len();
    d.click("newchat-signin");
    assert_eq!(d.name(), None);
    assert!(d.calls(crate::cmd::LIST_ACCOUNTS).len() > accounts, "Accounts is up and reads its list");
}

/// An account whose every limits ask failed is not said to be signed out:
/// nothing said so.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_failed_limits_ask_is_no_sign_out(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.fail(crate::status::cmd::ACCOUNT_LIMITS, Some("offline"));
        host.fail(crate::status::cmd::CODEX_LIMITS, Some("offline"));
    });
    d.cx.executor().advance_clock(std::time::Duration::from_secs(5));
    d.settle();
    d.new_chat();
    for account in ["newchat-account-0", "newchat-account-1"] {
        d.click(account);
        assert!(!d.drawn("newchat-signed-out"), "{account}");
    }
}

/// A dialog opened before the accounts are listed takes the last account
/// once they come, not the first.
#[gpui::test]
fn accounts_listed_late_still_open_on_the_last_one(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(crate::cmd::LIST_ACCOUNTS, json!([])));
    d.models.workspace.update(d.cx, |w, _| {
        w.state.new_chat.last_account = Some(crate::state::AccountRef { provider: Provider::Codex, name: "personal".into() });
    });
    let v = d.new_chat();
    assert!(v.read_with(d.cx, |v, _| v.account.is_none()), "no accounts yet");
    d.host.answer(crate::cmd::LIST_ACCOUNTS, crate::demo::accounts());
    d.models.workspace.update(d.cx, |w, cx| w.reload_accounts(cx));
    d.settle();
    let account = v.read_with(d.cx, |v, _| v.account.clone()).expect("an account once listed");
    assert_eq!((account.provider, account.name.as_str()), (Provider::Codex, "personal"));
}

/// A list 0.20.0 wrote, its Codex chat in the full bypass: on load the
/// chat is on Codex's own, starts with it, and the list is written marked.
#[gpui::test]
fn a_list_from_0_20_0_moves_its_codex_bypass_on_load(cx: &mut TestAppContext) {
    let d = open_as(cx, |host| {
        let mut state = crate::demo::chats_state(2, true);
        let c = state.find_mut("c-codex").unwrap();
        (c.approval, c.sandbox) = (Some("never".into()), Some("danger-full-access".into()));
        let mut kept = crate::demo::kept(&state);
        kept["saved"].as_object_mut().unwrap().remove("codexBypassMoved");
        host.answer(crate::cmd::WINDOW_STATE, kept);
    });
    let c = d.models.workspace.read_with(d.cx, |w, _| w.state.find("c-codex").cloned().unwrap());
    assert_eq!((c.approval.as_deref(), c.sandbox.as_deref()), (None, None));
    let saved = d.host.sends_of(crate::cmd::SAVE_WINDOW_STATE);
    let last = saved.last().expect("the list is written");
    let text: Value = serde_json::from_str(last["text"].as_str().unwrap()).unwrap();
    assert_eq!(text["codexBypassMoved"], json!(true));
}

/// A list 0.20.0 rewrote after the move, without the list's own mark: the
/// host's mark beside it says the move was made, and a Bypass chosen since
/// stays.
#[gpui::test]
fn the_hosts_mark_keeps_a_bypass_chosen_after_the_move(cx: &mut TestAppContext) {
    let d = open_as(cx, |host| {
        let mut state = crate::demo::chats_state(2, true);
        let c = state.find_mut("c-codex").unwrap();
        (c.approval, c.sandbox) = (Some("never".into()), Some("danger-full-access".into()));
        let mut kept = crate::demo::kept(&state);
        kept["saved"].as_object_mut().unwrap().remove("codexBypassMoved");
        kept["codexBypassMoved"] = json!(true);
        host.answer(crate::cmd::WINDOW_STATE, kept);
    });
    let c = d.models.workspace.read_with(d.cx, |w, _| w.state.find("c-codex").cloned().unwrap());
    assert_eq!((c.approval.as_deref(), c.sandbox.as_deref()), (Some("never"), Some("danger-full-access")));
}

/// The accounts listed before the chat list: the dialog takes the first,
/// then the one the last chat was made on once the list says it, unless
/// one was picked meanwhile.
#[gpui::test]
fn the_list_coming_after_the_accounts_brings_the_last_account(cx: &mut TestAppContext) {
    let state = || {
        let mut state = crate::demo::chats_state(2, true);
        state.new_chat.last_account = Some(crate::state::AccountRef { provider: Provider::Codex, name: "personal".into() });
        crate::demo::kept(&state)
    };
    for picked in [false, true] {
        let mut d = open_as(cx, |host| host.defer(crate::cmd::WINDOW_STATE));
        let v = d.new_chat();
        let first = v.read_with(d.cx, |v, _| v.account.clone()).expect("the first account");
        assert_eq!(first.name, "work");
        if picked {
            v.update(d.cx, |v, cx| v.choose_account(first.clone(), cx));
        }
        assert!(d.host.resolve(crate::cmd::WINDOW_STATE, Ok(state())));
        d.settle();
        let now = v.read_with(d.cx, |v, _| v.account.clone()).unwrap();
        assert_eq!(now.name, if picked { "work" } else { "personal" }, "picked: {picked}");
    }
}

/// Renaming the account the dialog last used keeps it the one it opens on.
#[gpui::test]
fn a_renamed_account_stays_the_last_one_used(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.host.answer(crate::panels::cmd::RENAME_ACCOUNT, json!(null));
    d.models.workspace.update(d.cx, |w, _| {
        w.state.new_chat.last_account = Some(crate::state::AccountRef { provider: Provider::Codex, name: "personal".into() });
    });
    let _renamed = d.models.workspace.update(d.cx, |w, cx| {
        w.rename_account_on_host(
            Provider::Codex,
            "personal",
            "home",
            &crate::accounts::Identity { path: "personal".into(), id: "test".into() },
            cx,
        )
    });
    d.settle();
    let last = d.state().new_chat.last_account.clone().unwrap();
    assert_eq!((last.provider, last.name.as_str()), (Provider::Codex, "home"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn the_delete_dialog_asks_first_and_deletes_through_one_path(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let seam = d.models.workspace.read_with(d.cx, |w, _| w.seams.delete_chat.clone()).expect("the dialog plugs in");
    d.cx.update(|window, cx| seam("c-notes".into(), window, cx));
    d.settle();
    assert_eq!(d.name(), Some("delete"));
    // Esc and Cancel delete nothing.
    d.escape();
    assert!(d.state().find("c-notes").is_some());
    assert!(d.calls(cmd::DELETE_SESSION).is_empty());
    d.cx.update(|window, cx| seam("c-notes".into(), window, cx));
    d.settle();
    d.click("delete-cancel");
    assert!(d.state().find("c-notes").is_some());
    // No chat is no dialog.
    d.cx.update(|window, cx| seam("c-nothing".into(), window, cx));
    d.settle();
    assert_eq!(d.name(), None);

    d.cx.update(|window, cx| seam("c-notes".into(), window, cx));
    d.settle();
    d.click("delete-yes");
    assert_eq!(d.name(), None);
    assert!(d.state().find("c-notes").is_none(), "off the list and every board");
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-notes" })]);
    assert!(d.calls(cmd::BACKGROUND_DELETE).is_empty());
}

/// A pane's Delete asks through the same dialog, a name being edited in a bar
/// or not: Cancel deletes nothing, Delete the chat of that pane alone.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_panes_menu_deletes_its_own_chat_only_once_confirmed(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let board = d.view.read_with(d.cx, |v, _| v.board.clone());
    d.cx.update(|window, cx| board.update(cx, |b, cx| b.start_rename("c-parser", window, cx)));
    d.settle();
    d.click("pane-1-menu");
    d.click("menu-delete");
    assert_eq!(d.name(), Some("delete"));
    d.click("delete-cancel");
    assert_eq!(d.name(), None);
    assert!(d.state().find("c-parser").is_some());
    assert!(d.calls(cmd::DELETE_SESSION).is_empty());

    d.cx.update(|window, cx| board.update(cx, |b, cx| b.start_rename("c-parser", window, cx)));
    d.settle();
    d.click("pane-2-menu");
    d.click("menu-delete");
    d.click("delete-yes");
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-codex" })]);
    assert!(d.state().find("c-codex").is_none());
    assert!(d.state().find("c-parser").is_some(), "the chat being renamed stays");
}

/// The peek's menu has Delete too. Let go of, the question hands the
/// keyboard back to the peek's frame it was in, where Esc closes the peek
/// rather than going to the CLI.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_peeks_delete_asks_and_cancel_gives_the_peek_back_its_keyboard(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let board = d.view.read_with(d.cx, |v, _| v.board.clone());
    let peek_has_it = |d: &mut D<'_>| d.cx.update(|window, cx| board.read(cx).peek_focus.is_focused(window));
    d.click("row-c-notes");
    assert!(d.state().peek.is_some());
    assert!(peek_has_it(&mut d));
    d.click("peek-menu");
    d.click("menu-delete");
    assert_eq!(d.name(), Some("delete"));
    d.click("delete-cancel");
    assert!(d.state().find("c-notes").is_some());
    assert!(d.calls(cmd::DELETE_SESSION).is_empty());
    assert!(peek_has_it(&mut d), "back in the peek's frame");
    // Also after clicks on the title bar, which give the window's frame the focus.
    d.click("peek-menu");
    d.click("menu-delete");
    d.click("title-menu");
    d.click("title-menu");
    d.click("delete-cancel");
    assert_eq!(d.name(), None);
    assert!(peek_has_it(&mut d), "back in the peek's frame, not the window's");
    d.cx.simulate_keystrokes("escape");
    d.settle();
    assert_eq!(d.state().peek, None, "Esc closed the peek");

    d.click("row-c-notes");
    d.click("peek-menu");
    d.click("menu-delete");
    d.click("delete-yes");
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-notes" })]);
    assert!(d.state().find("c-notes").is_none());
}

#[gpui::test]
fn closing_before_a_fresh_receipt_cancels_the_start(cx: &mut TestAppContext) {
    use crate::panels::cmd::{ENVIRONMENT_LIST, ENVIRONMENT_START};
    let mut d = open(cx);
    let (_, guest, rows) = stopped_target(&mut d);
    d.host.defer(ENVIRONMENT_LIST);
    d.new_chat();
    d.drive("newchat", "target work");
    d.drive("newchat", "start");
    assert!(guest.workspace.read_with(d.cx, |w, _| w.frozen()));
    assert_eq!(d.calls(ENVIRONMENT_LIST).last(), Some(&json!({"checkStatus":true,"id":"b".repeat(32)})));
    d.escape();
    assert!(d.host.resolve(ENVIRONMENT_LIST, Ok(rows)));
    d.settle();
    assert!(d.calls(ENVIRONMENT_START).is_empty());
    assert!(guest.workspace.read_with(d.cx, |w, _| !w.frozen()));
}

fn chat_target(d: &mut D<'_>, stopped: bool) -> (Arc<FakeHost>, Models) {
    use crate::Host;
    let guest = FakeHost::new();
    demo::answer_all(&guest);
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    let mut saved = crate::demo::chats_state(1, true);
    saved.folders[0].path = "/work/site".into();
    saved.new_chat.last_folder = Some("/work/site".into());
    guest.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&saved));
    let state =
        if stopped { json!({"state":"stopped","revision":1}) } else { json!({"state":"up","core":crate::demo::core(),"revision":1}) };
    guest.answer(crate::cmd::CORE_STATE, state);
    guest.answer(
        crate::cmd::LIST_ACCOUNTS,
        json!([
            {"provider":"claude","name":"work","path":"/accounts/work"},
            {"provider":"codex","name":"personal","path":"/accounts/personal"}
        ]),
    );
    guest.answer(crate::cmd::ENSURE_CLAUDE_SESSION, crate::demo::attached("", 1));
    d.mailbox.attachment(1, "work".into(), guest.clone());
    d.settle();
    let models = d.cx.update(|_, cx| crate::target_models(&guest.binding().target, cx).unwrap());
    (guest, models)
}

#[gpui::test]
fn quick_chat_uses_the_focused_copy_of_a_colliding_id_and_remembers_its_target(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open(cx);
    let (guest, models) = chat_target(&mut d, false);
    let native_ids = chat_ids(&d.state());
    let original = models.workspace.read_with(d.cx, |w, _| chat_ids(&w.state));
    assert!(native_ids.contains(&"c-parser".into()) && original.contains(&"c-parser".into()));
    d.cx.update(|window, cx| crate::focus_target(models.clone(), Some("c-parser"), window, cx));
    d.settle();
    let dialog = d.new_chat();
    assert_eq!(dialog.read_with(d.cx, |v, _| v.folder.clone()), "/work/site");
    d.escape();
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    assert_eq!(d.name(), None);
    let state = d.state();
    assert_eq!(chat_ids(&state), native_ids);
    assert_eq!(state.home_chat().unwrap().target(), guest.binding().target);
    assert!(models.workspace.read_with(d.cx, |w, _| w.state.chats().count() == original.len() + 1));
    assert!(d.calls(cmd::CLAUDE_FOLDER_TRUSTED).is_empty());
    assert!(guest.calls_of(cmd::CLAUDE_FOLDER_TRUSTED).iter().any(|a| a["accountPath"] == "/accounts/work" && a["folder"] == "/work/site"));
    d.models.workspace.update(d.cx, |w, cx| w.set_board(1, cx));
    d.settle();
    assert!(d.state().home_chat().is_none());
    let next = d.new_chat();
    assert_eq!(next.read_with(d.cx, |v, _| v.folder.clone()), "/work/site");
    d.escape();
    d.cx.update(|window, cx| crate::focus_target(d.models.clone(), Some("c-parser"), window, cx));
    d.settle();
    let next = d.new_chat();
    assert_eq!(next.read_with(d.cx, |v, _| v.folder.clone()), "C:\\work\\parser");
}

#[cfg(debug_assertions)]
#[gpui::test]
fn changing_target_discards_consent_models_and_late_answers_even_on_a_round_trip(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |h| h.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("asks")));
    let (guest, models) = chat_target(&mut d, false);
    guest.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("asks"));
    let first = d.new_chat();
    d.drive("newchat", "trust");
    d.drive("newchat", "model claude-haiku-4-5");
    assert!(first.read_with(d.cx, |v, _| v.claude.picked.model.is_some()));
    d.click("newchat-target-1");
    let Some(Dialog::NewChat(second)) = d.dialog() else { panic!() };
    assert_ne!(first, second);
    assert!(!first.read_with(d.cx, |v, _| v.can_create()));
    assert!(second.read_with(d.cx, |v, _| v.folder == "/work/site"
        && v.claude.picked.model.is_none()
        && v.account.as_ref().unwrap().path == "/accounts/work"));
    guest.defer(cmd::CODEX_FOLDER_TRUSTED);
    d.drive("newchat", "account 2");
    d.drive("newchat", "target This PC");
    let Some(Dialog::NewChat(back)) = d.dialog() else { panic!() };
    assert_ne!(back, first);
    assert!(guest.resolve(cmd::CODEX_FOLDER_TRUSTED, Ok(json!({"trusted":true,"project":null}))));
    d.settle();
    assert!(
        back.read_with(d.cx, |v, _| v.claude.picked.model.is_none() && v.account.as_ref().unwrap().path == "C:\\accounts\\anthropic\\work")
    );
    d.drive("newchat", "create");
    assert_eq!(d.name(), None);
    assert!(d.calls(cmd::CLAUDE_TRUST_FOLDER).is_empty());
    assert!(guest.calls_of(cmd::CLAUDE_TRUST_FOLDER).is_empty());
    assert!(models.workspace.read_with(d.cx, |w, _| w.state.chats().count() == crate::demo::chats_state(1, true).chats().count()));
}

fn stopped_target(d: &mut D<'_>) -> (Arc<FakeHost>, Models, Value) {
    use crate::panels::cmd;
    let (guest, models) = chat_target(d, true);
    let rows = json!({"revision":7,"available":true,"canCreate":true,"environments":[{"id":"b".repeat(32),"name":"work","fingerprint":"fp","status":"Stopped","containerId":"container"}]});
    d.host.answer(cmd::ENVIRONMENT_LIST, rows.clone());
    d.host.defer(cmd::ENVIRONMENT_START);
    (guest, models, rows)
}

#[gpui::test]
fn rebuilding_for_the_same_target_preserves_its_opening_folder(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open(cx);
    let (guest, models) = chat_target(&mut d, false);
    d.cx.update(|window, cx| super::new_chat_for(models, Some("/work/explicit".into()), window, cx));
    d.settle();
    d.drive("newchat", "model claude-haiku-4-5");
    let Some(Dialog::NewChat(first)) = d.dialog() else { panic!() };
    assert!(first.read_with(d.cx, |v, _| v.claude.picked.model.is_some()));
    guest.reconnect(2);
    d.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":2}));
    d.settle();
    let Some(Dialog::NewChat(rebuilt)) = d.dialog() else { panic!() };
    assert_ne!(rebuilt, first);
    assert!(rebuilt.read_with(d.cx, |v, _| v.folder == "/work/explicit" && v.claude.picked.model.is_none()));
    d.drive("newchat", "target This PC");
    let Some(Dialog::NewChat(native)) = d.dialog() else { panic!() };
    assert_eq!(native.read_with(d.cx, |v, _| v.folder.clone()), "C:\\work\\parser");
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_clicked_folder_survives_reconnect_and_is_where_the_guest_browser_opens(cx: &mut TestAppContext) {
    use crate::{Host, cmd::FOLDER_CHILDREN};
    let mut d = open(cx);
    let (guest, models) = chat_target(&mut d, false);
    d.cx.update(|window, cx| super::new_chat_for(models, Some("/work/explicit".into()), window, cx));
    d.settle();
    let Some(Dialog::NewChat(first)) = d.dialog() else { panic!() };
    d.click_folder(&first, "/work/site");
    assert!(first.read_with(d.cx, |v, _| v.folder == "/work/site"));
    guest.reconnect(2);
    d.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":2}));
    d.settle();
    let Some(Dialog::NewChat(rebuilt)) = d.dialog() else { panic!() };
    assert_ne!(rebuilt, first);
    assert!(rebuilt.read_with(d.cx, |v, _| v.folder == "/work/site"));
    d.drive("newchat", "browse");
    assert_eq!(guest.calls_of(FOLDER_CHILDREN), vec![json!({"path":"/work/site", "cursor":null})]);
}

#[gpui::test]
fn offline_quick_chat_opens_the_focused_target_without_starting_it(cx: &mut TestAppContext) {
    use crate::{Host, panels::cmd::ENVIRONMENT_START};
    let mut d = open(cx);
    let (guest, models, _) = stopped_target(&mut d);
    d.cx.update(|window, cx| crate::focus_target(models, Some("c-parser"), window, cx));
    d.settle();
    for state in ["stopped", "down"] {
        d.mailbox.local(
            guest.binding().target,
            crate::event::CORE_STATE,
            json!({"state":state,"revision":if state=="stopped" {2} else {3}}),
        );
        d.settle();
        d.cx.dispatch_action(crate::keys::QuickChat);
        d.settle();
        let Some(Dialog::NewChat(v)) = d.dialog() else { panic!("missing fallback for {state}") };
        assert!(v.read_with(d.cx, |v, cx| v.target_description(cx) == "work Offline" && !v.can_create()));
        d.escape();
    }
    assert!(d.calls(ENVIRONMENT_START).is_empty());
    assert!(d.calls(cmd::CLAUDE_FOLDER_TRUSTED).is_empty());
    assert!(guest.calls_of(cmd::CLAUDE_FOLDER_TRUSTED).is_empty());
}

#[gpui::test]
fn a_lone_connecting_desktop_does_not_offer_another_target(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.mailbox.local(crate::identity::Target::ThisPc, crate::event::CORE_STATE, json!({"state":"starting","revision":2}));
    d.settle();
    let v = d.new_chat();
    assert_eq!(v.read_with(d.cx, |v, cx| v.connection_hint("This PC", cx)), "Waiting for This PC to connect…");
}

#[gpui::test]
fn new_chat_shares_the_sidebar_start_and_recovers_after_a_failed_reply(cx: &mut TestAppContext) {
    use crate::{Host, panels::cmd::ENVIRONMENT_START};
    let mut d = open(cx);
    let (guest, models, _) = stopped_target(&mut d);
    let start = crate::sidebar::Sidebar::start_click(models);
    d.cx.update(|window, cx| start(window, cx));
    d.settle();
    d.new_chat();
    d.drive("newchat", "target work");
    let Some(Dialog::NewChat(v)) = d.dialog() else { panic!() };
    assert_eq!(v.read_with(d.cx, |v, cx| v.target_description(cx)), "work Starting");
    assert_eq!(d.calls(ENVIRONMENT_START).len(), 1);
    assert!(d.host.resolve(ENVIRONMENT_START, Err("no reply".into())));
    d.settle();
    assert!(v.read_with(d.cx, |v, cx| v.target_description(cx).contains("no reply")));
    d.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":2}));
    d.settle();
    let Some(Dialog::NewChat(ready)) = d.dialog() else { panic!() };
    assert!(ready.read_with(d.cx, |v, cx| v.can_create() && v.target_description(cx) == "work Ready"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn sidebar_shows_start_from_environments_even_when_the_panel_closes(cx: &mut TestAppContext) {
    use crate::{
        Host,
        panels::{cmd::ENVIRONMENT_START, drive},
    };
    let mut d = open(cx);
    d.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(960.)));
    let (guest, models, rows) = stopped_target(&mut d);
    d.cx.update(|window, cx| crate::focus_target(models, Some("c-parser"), window, cx));
    d.settle();
    let pending = "env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-group-starting";
    for (verb, rest) in [("panel", "environments"), ("environment", "start work"), ("panel", "close")] {
        d.cx.update(|window, cx| assert!(drive(verb, rest, window, cx)));
        d.settle();
    }
    assert_eq!(d.calls(ENVIRONMENT_START).len(), 1);
    assert!(guest.calls_of(ENVIRONMENT_START).is_empty());
    assert!(d.drawn(pending));
    assert!(d.host.resolve(ENVIRONMENT_START, Ok(rows)));
    d.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":2}));
    d.settle();
    assert!(!d.drawn(pending));
}

#[gpui::test]
fn start_from_new_chat_waits_for_both_coordinator_and_attachment(cx: &mut TestAppContext) {
    use crate::{Host, panels::cmd::ENVIRONMENT_START};
    let mut d = open(cx);
    let (guest, models, rows) = stopped_target(&mut d);
    let original = models.workspace.read_with(d.cx, |w, _| chat_ids(&w.state));
    d.cx.update(|window, cx| crate::focus_target(models.clone(), Some("c-parser"), window, cx));
    d.settle();
    let dialog = d.new_chat();
    assert!(!dialog.read_with(d.cx, |v, _| v.can_create()));
    assert!(d.calls(ENVIRONMENT_START).is_empty());
    d.drive("newchat", "start");
    #[cfg(debug_assertions)]
    assert!(d.drawn("env-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-group-starting"));
    assert_eq!(d.calls(ENVIRONMENT_START), [json!({"id":"b".repeat(32),"expectedRevision":7,"fingerprint":"fp"})]);
    assert!(guest.calls_of(ENVIRONMENT_START).is_empty());
    assert!(d.host.resolve(ENVIRONMENT_START, Ok(rows)));
    d.settle();
    d.drive("newchat", "create");
    assert!(guest.calls_of(cmd::CLAUDE_FOLDER_TRUSTED).is_empty());
    guest.reconnect(2);
    d.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":2}));
    d.settle();
    d.drive("newchat", "create");
    assert_eq!(d.name(), None);
    assert_eq!(d.state().home_chat().unwrap().target(), guest.binding().target);
    assert!(models.workspace.read_with(d.cx, |w, _| w.state.chats().count() == original.len() + 1));
}

#[gpui::test]
fn failed_and_canceled_start_never_create_or_reopen_a_chat(cx: &mut TestAppContext) {
    use crate::{Host, panels::cmd::ENVIRONMENT_START};
    let mut d = open(cx);
    let (guest, models, rows) = stopped_target(&mut d);
    let original = models.workspace.read_with(d.cx, |w, _| chat_ids(&w.state));
    d.new_chat();
    d.drive("newchat", "target work");
    d.drive("newchat", "start");
    assert!(d.host.resolve(ENVIRONMENT_START, Err("no engine".into())));
    d.settle();
    let Some(Dialog::NewChat(v)) = d.dialog() else { panic!() };
    assert!(v.read_with(d.cx, |v, cx| !v.can_create() && v.target_description(cx).contains("no engine")));
    d.drive("newchat", "start");
    assert_eq!(d.calls(ENVIRONMENT_START).len(), 2, "tried again");
    d.escape();
    assert!(d.host.resolve(ENVIRONMENT_START, Ok(rows)));
    d.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":2}));
    d.settle();
    assert_eq!(d.name(), None);
    assert!(models.workspace.read_with(d.cx, |w, _| !w.frozen() && chat_ids(&w.state) == original));
    assert!(d.state().new_chat.last_environment.is_none());
}

/// It changed between the look and the Start (stopped in Docker, say): it is
/// asked once more by what the list says now, as its page does, and no more.
#[gpui::test]
fn a_start_of_an_environment_that_changed_is_asked_once_more(cx: &mut TestAppContext) {
    use crate::panels::cmd::{ENVIRONMENT_LIST, ENVIRONMENT_START};
    let mut d = open(cx);
    let (guest, _, mut rows) = stopped_target(&mut d);
    d.new_chat();
    d.drive("newchat", "target work");
    d.drive("newchat", "start");
    rows["revision"] = 8.into();
    rows["environments"][0]["fingerprint"] = "newer".into();
    d.host.answer(ENVIRONMENT_LIST, rows);
    for _ in 0..2 {
        assert!(d.host.resolve(ENVIRONMENT_START, Err(crate::ENVIRONMENT_CHANGED.into())));
        d.settle();
    }
    let asked = |revision: u64, fingerprint: &str| json!({"id":"b".repeat(32),"expectedRevision":revision,"fingerprint":fingerprint});
    assert_eq!(d.calls(ENVIRONMENT_START), [asked(7, "fp"), asked(8, "newer")]);
    assert!(guest.calls_of(ENVIRONMENT_START).is_empty());
    let Some(Dialog::NewChat(v)) = d.dialog() else { panic!() };
    assert!(v.read_with(d.cx, |v, cx| v.target_description(cx).contains("changed")));
}

/// A stopped environment is only looked at by choosing it: its Start starts
/// it, and once it runs the page is its folders and accounts.
#[cfg(debug_assertions)]
#[gpui::test]
fn choosing_a_stopped_environment_starts_nothing_and_its_start_does(cx: &mut TestAppContext) {
    use crate::{
        Host,
        panels::cmd::{ENVIRONMENT_LIST, ENVIRONMENT_START},
    };
    let mut d = open(cx);
    let (guest, _, rows) = stopped_target(&mut d);
    d.new_chat();
    let asked = d.calls(ENVIRONMENT_LIST).len();
    d.click("newchat-target-1");
    assert!(d.drawn("newchat-stopped") && d.drawn("newchat-start"));
    assert_eq!(d.calls(ENVIRONMENT_LIST).len(), asked, "nothing was asked of it");
    assert!(d.calls(ENVIRONMENT_START).is_empty());
    // Back on This PC there is nothing to undo.
    d.click("newchat-target-0");
    assert!(d.drawn("newchat-folder-0") && !d.drawn("newchat-start"));
    d.click("newchat-target-1");
    d.click("newchat-start");
    assert_eq!(d.calls(ENVIRONMENT_START).len(), 1);
    assert!(d.drawn("newchat-starting") && !d.drawn("newchat-start"));
    assert!(d.host.resolve(ENVIRONMENT_START, Ok(rows)));
    d.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"up","core":crate::demo::core(),"revision":2}));
    d.settle();
    assert!(d.drawn("newchat-folder-0"));
}

/// A place chosen by the keyboard keeps it on the fresh page, where Enter is
/// that place's and starts no chat.
#[cfg(debug_assertions)]
#[gpui::test]
fn the_keyboard_stays_on_the_place_it_chose(cx: &mut TestAppContext) {
    let mut d = open(cx);
    chat_target(&mut d, false);
    d.new_chat();
    let on = |d: &mut D<'_>| {
        let Some(Dialog::NewChat(v)) = d.dialog() else { panic!("the page is gone") };
        d.cx.update(|window, cx| v.read(cx).focused(window, cx))
    };
    let mut steps = 0;
    while on(&mut d).as_deref() != Some("newchat-target-1") {
        d.press("tab");
        steps += 1;
        assert!(steps < 60, "no way to the second place");
    }
    d.press("enter");
    assert_eq!(on(&mut d).as_deref(), Some("newchat-target-1"));
    let Some(Dialog::NewChat(v)) = d.dialog() else { panic!() };
    assert!(v.read_with(d.cx, |v, _| v.can_create()), "Enter could start a chat here");
    d.press("enter");
    assert_eq!(d.name(), Some("new-chat"), "and did not");
}

/// An environment that did not start says why, tries again, and leads to
/// its page in Environments; New chat is back, as it was left, as that goes.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_environment_in_trouble_leads_to_where_it_is_handled(cx: &mut TestAppContext) {
    use crate::{Host, panels::cmd::ENVIRONMENT_START};
    let mut d = open(cx);
    d.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(960.)));
    let (guest, _, _) = stopped_target(&mut d);
    d.new_chat();
    d.click("newchat-target-1");
    d.click("newchat-start");
    assert!(d.host.resolve(ENVIRONMENT_START, Err("no engine".into())));
    d.settle();
    assert!(d.drawn("newchat-start-failed") && d.drawn("newchat-open-place"));
    d.click("newchat-start");
    assert_eq!(d.calls(ENVIRONMENT_START).len(), 2, "Try again");
    assert!(d.host.resolve(ENVIRONMENT_START, Err("no engine".into())));
    d.settle();
    d.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"down","revision":2}));
    d.settle();
    assert!(!d.drawn("newchat-start"), "one that is down is not started from here");
    d.click("newchat-open-place");
    assert_eq!(d.name(), None);
    assert!(d.cx.update(|_, cx| crate::panels::environments_open(cx)));
    assert!(d.drawn("environment-say"));
    d.click("environments-close");
    assert_eq!(d.name(), Some("new-chat"));
    assert!(d.drawn("newchat-open-place"));
}

/// Tab goes round the dialog's controls, every one of them, and never out of
/// it into the window below; Shift+Tab goes back the same way.
#[cfg(debug_assertions)]
#[gpui::test]
fn tab_goes_round_every_control_and_stays_in_the_dialog(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    d.drive("newchat", "account 2");
    d.drive("newchat", "sandbox read-only");
    let on = |d: &mut D<'_>| d.cx.update(|window, cx| v.read(cx).focused(window, cx));
    assert_eq!(on(&mut d), None, "nothing is ringed as it opens");
    let mut round = Vec::new();
    for _ in 0..60 {
        d.press("tab");
        round.push(on(&mut d).expect("the keyboard is on something of the dialog's"));
    }
    let len = round.iter().skip(1).position(|at| *at == round[0]).expect("it comes round") + 1;
    let first = &round[..len];
    assert_eq!(&round[len..2 * len], first, "and round again the same way");
    for control in [
        "newchat-close",
        "newchat-browse",
        "newchat-folder-1",
        "newchat-add-account",
        "newchat-account-1",
        "newchat-model",
        "newchat-at-effort",
        "newchat-sandbox",
        "newchat-back-sandbox",
        "newchat-network",
        "newchat-approval",
        "newchat-reviewer",
        "newchat-worktree",
        "newchat-tools",
        "newchat-cancel",
        "newchat-create",
    ] {
        assert!(first.iter().any(|at| at == control), "{control} is out of the keyboard's reach: {first:?}");
    }
    // In the order the page is drawn in.
    let place = |control: &str| first.iter().position(|at| at == control).unwrap();
    let down = [
        "newchat-folder-1",
        "newchat-account-1",
        "newchat-model",
        "newchat-at-effort",
        "newchat-sandbox",
        "newchat-back-sandbox",
        "newchat-tools",
        "newchat-create",
    ];
    assert!(down.windows(2).all(|two| place(two[0]) < place(two[1])), "{first:?}");
    let last = on(&mut d).unwrap();
    d.press("tab");
    d.press("shift-tab");
    assert_eq!(on(&mut d).unwrap(), last);
}

/// Backwards from the page as it opens too, several keys within one frame
/// included, as a held key sends them.
#[cfg(debug_assertions)]
#[gpui::test]
fn shift_tab_from_the_fresh_page_stays_in_it(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    d.drive("newchat", "perm plan");
    d.drive("keys", "shift-tab shift-tab shift-tab");
    let on = |d: &mut D<'_>| d.cx.update(|window, cx| v.read(cx).focused(window, cx));
    assert_eq!(on(&mut d).as_deref(), Some("newchat-tools"), "Start chat, Cancel, then the last of the page");
    for _ in 0..40 {
        d.press("shift-tab");
        assert!(on(&mut d).is_some());
    }
}

/// Enter is the control's that the keyboard is on; after a click with the
/// mouse it starts the chat, whatever was clicked.
#[cfg(debug_assertions)]
#[gpui::test]
fn enter_is_the_control_s_by_the_keyboard_and_starts_the_chat_after_a_click(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    let before = chat_ids(&d.state());
    let to = |d: &mut D<'_>, control: &str| {
        for _ in 0..80 {
            d.press("tab");
            if d.cx.update(|window, cx| v.read(cx).focused(window, cx)).as_deref() == Some(control) {
                return;
            }
        }
        panic!("no way to {control}");
    };
    to(&mut d, "newchat-tools");
    let tools = v.read_with(d.cx, |v, _| v.tools);
    d.press("enter");
    assert_ne!(v.read_with(d.cx, |v, _| v.tools), tools, "the box was ticked");
    assert_eq!((d.name(), chat_ids(&d.state())), (Some("new-chat"), before.clone()), "and no chat made");
    // A list: opened, gone through and picked from by the keyboard, which is then back on its face.
    to(&mut d, "newchat-perm");
    d.press("enter");
    assert_eq!(v.read_with(d.cx, |v, _| v.menu), Some("perm"));
    d.press("down");
    d.press("down");
    d.press("up");
    d.press("enter");
    assert_eq!(v.read_with(d.cx, |v, _| (v.menu, v.claude.picked.perm.clone())), (None, Some("acceptEdits".into())));
    assert_eq!(d.cx.update(|window, cx| v.read(cx).focused(window, cx)).as_deref(), Some("newchat-perm"));
    // The way back goes as it is used, and the keyboard does not go with it.
    to(&mut d, "newchat-back-perm");
    d.press("enter");
    assert_eq!(d.cx.update(|window, cx| v.read(cx).focused(window, cx)).as_deref(), Some("newchat-perm"));
    // The arrows go through the folders, and Enter takes the one they are on.
    to(&mut d, "newchat-folder-1");
    d.press("up");
    let first = v.read_with(d.cx, |v, cx| v.folder_rows(cx)[0].path.clone());
    d.press("enter");
    assert_eq!(v.read_with(d.cx, |v, _| v.folder.clone()), first);
    assert_eq!(chat_ids(&d.state()), before);
    d.click("newchat-tools");
    d.press("enter");
    assert_eq!(d.name(), None);
    assert_eq!(chat_ids(&d.state()).len(), before.len() + 1);
}

/// Esc closes the open list, then the dialog, also once the control the
/// mouse was on has gone from the page.
#[cfg(debug_assertions)]
#[gpui::test]
fn esc_closes_the_list_first_and_reaches_the_dialog_after_a_link_goes(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    d.choose("perm", "plan");
    d.click("newchat-back-perm");
    d.click("newchat-model");
    d.press("escape");
    assert_eq!((v.read_with(d.cx, |v, _| v.menu), d.name()), (None, Some("new-chat")));
    d.click("newchat-worktree");
    d.click("newchat-back-worktree");
    d.press("escape");
    assert_eq!(d.name(), None);
}

/// A press on an open list's face closes it, and one elsewhere does too.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_press_on_the_face_or_elsewhere_closes_the_list(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    for off in ["newchat-model", "newchat-say"] {
        d.click("newchat-model");
        assert!(d.drawn("newchat-model-list"));
        d.click(off);
        assert_eq!(v.read_with(d.cx, |v, _| v.menu), None, "{off}");
    }
}

/// A model in the settings that its CLI no longer lists is said to be one:
/// the CLI may put another in its place. One it lists is not.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_model_the_cli_no_longer_lists_is_said_to_be_one(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        let mut codex = demo::codex_defaults();
        codex["model"] = json!({ "value": "gpt-5.4", "source": "account" });
        host.answer(cmd::CODEX_DEFAULTS, codex);
        host.defer(cmd::CODEX_MODELS);
        let mut claude = demo::claude_defaults();
        claude["model"] = json!({ "value": "claude-opus-4-1", "source": "account" });
        host.answer(cmd::CLAUDE_DEFAULTS, claude);
    });
    let v = d.new_chat();
    assert!(d.drawn("newchat-model-unlisted"), "Claude Code's list does not have it");
    assert!(v.read_with(d.cx, |v, _| v.can_create()), "it is the CLI's to run or refuse");
    v.update(d.cx, |v, cx| v.pick("model", Some("claude-opus-4-7"), cx));
    d.settle();
    assert!(!d.drawn("newchat-model-unlisted"));
    d.drive("newchat", "account 2");
    assert!(!d.drawn("newchat-model-unlisted"), "not before the list has come");
    let list = json!([
        { "slug": "gpt-6", "displayName": "GPT-6", "efforts": ["low"] },
        { "slug": "gpt-5.5", "displayName": "GPT-5.5", "efforts": ["low"], "upgrade": "gpt-6" },
    ]);
    assert!(d.host.resolve(cmd::CODEX_MODELS, Ok(list)));
    d.settle();
    assert!(d.drawn("newchat-model-unlisted") && !d.drawn("newchat-model-note"));
    // One it lists and means to replace: Codex asks as the chat starts.
    v.update(d.cx, |v, cx| v.pick("model", Some("gpt-5.5"), cx));
    d.settle();
    assert!(!d.drawn("newchat-model-unlisted") && d.drawn("newchat-model-note"));
}

/// The model, the effort and the permissions are in view before a folder is
/// chosen: what the account's own files say.
#[cfg(debug_assertions)]
#[gpui::test]
fn the_accounts_settings_show_before_a_folder_is_chosen(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&folder_catalog(&["/work/one", "/work/two"], None)));
    });
    let v = d.new_chat();
    assert!(v.read_with(d.cx, |v, _| v.folder.is_empty() && !v.can_create()));
    assert_eq!(shown(&mut d, &v, "perm").as_deref(), Some("acceptEdits"));
    assert!(d.drawn("newchat-model") && d.drawn("newchat-effort-0") && d.drawn("newchat-perm") && d.drawn("newchat-tools"));
    assert_eq!(d.calls(cmd::CLAUDE_DEFAULTS).last().unwrap()["folder"], "");
    assert!(d.calls(cmd::CHAT_FOLDER_CHECK).is_empty() && d.calls(cmd::CLAUDE_DEFAULT_MODEL).is_empty());
}

/// Add account leads to Accounts; the page is back as it was left, with what
/// was picked in it, as Accounts closes, and not where another was opened.
#[cfg(debug_assertions)]
#[gpui::test]
fn add_account_leads_to_accounts_and_back(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let v = d.new_chat();
    d.drive("newchat", "model claude-haiku-4-5");
    let accounts = d.calls(crate::cmd::LIST_ACCOUNTS).len();
    d.click("newchat-add-account");
    assert_eq!(d.name(), None);
    assert!(d.calls(crate::cmd::LIST_ACCOUNTS).len() > accounts, "Accounts is up and reads its list");
    d.click("accounts-close");
    let Some(Dialog::NewChat(back)) = d.dialog() else { panic!() };
    assert!(back == v && v.read_with(d.cx, |v, _| v.claude.picked.model.is_some()));

    d.click("newchat-add-account");
    d.cx.update(|window, cx| super::new_chat_for(d.models.clone(), Some("C:\\work\\site".into()), window, cx));
    d.settle();
    let Some(Dialog::NewChat(other)) = d.dialog() else { panic!() };
    assert_ne!(other, v);
    d.escape();
    assert_eq!(d.name(), None, "the one left before does not come up behind it");
}

/// The lines about a worktree that needs trust settle it either way.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_worktree_that_needs_trust_is_settled_from_its_line(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::CLAUDE_FOLDER_TRUSTED, json!("asks")));
    let v = d.new_chat();
    for (way, worktree) in [("newchat-no-worktree", false), ("newchat-trust-it", true)] {
        if !v.read_with(d.cx, |v, _| v.worktree) {
            d.click("newchat-worktree");
        }
        assert!(d.drawn("newchat-needs-trust") && !v.read_with(d.cx, |v, _| v.can_create()));
        d.click(way);
        assert!(!d.drawn("newchat-needs-trust"));
        assert!(v.read_with(d.cx, |v, _| v.can_create() && v.worktree == worktree), "{way}");
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_chats_helpers_are_kept_unless_the_person_says_otherwise(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let seam = d.models.workspace.read_with(d.cx, |w, _| w.seams.delete_chat.clone()).unwrap();
    d.cx.update(|window, cx| seam("c-parser".into(), window, cx));
    d.settle();
    // Its three helpers are listed with what each has at stake, the stray one is not.
    assert_eq!(d.calls(cmd::BACKGROUND_AT_STAKE), vec![json!({ "ids": ["h-review", "h-sub", "h-done"] })]);
    assert!(d.drawn("delete-helpers-too"));
    assert!(!d.drawn("delete-stop-working"), "only once the helpers box is ticked");
    d.click("delete-yes");
    assert!(d.calls(cmd::BACKGROUND_DELETE).is_empty(), "left alone, they go by themselves once idle");
    assert_eq!(d.calls(cmd::DELETE_SESSION).len(), 1);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn helpers_at_work_are_stopped_only_with_a_yes_of_their_own(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.drive("dialog", "delete c-parser");
    d.click("delete-helpers-too");
    assert!(d.drawn("delete-stop-working"));
    d.click("delete-yes");
    let gone: Vec<Value> = d.calls(cmd::BACKGROUND_DELETE);
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0]["id"], json!("h-done"));
    assert_eq!((gone[0]["stopWorking"].clone(), gone[0]["ofChat"].clone()), (json!(false), json!("c-parser")));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn every_box_is_a_yes_of_its_own(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.drive("dialog", "delete c-parser");
    assert!(!d.drawn("delete-worktree"), "Luna removes no worktree: there is no box for one");
    d.drive("deletechat", "helpers");
    d.drive("deletechat", "stop");
    d.click("delete-yes");
    let gone = d.calls(cmd::BACKGROUND_DELETE);
    assert_eq!(gone.iter().map(|g| g["id"].as_str().unwrap()).collect::<Vec<_>>(), ["h-review", "h-sub", "h-done"]);
    assert_eq!(gone[0], json!({ "id": "h-review", "stopWorking": true, "ofChat": "c-parser" }));
    assert_eq!(gone[2], json!({ "id": "h-done", "stopWorking": false, "ofChat": "c-parser" }));
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-parser" })]);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn the_helpers_popover_lists_a_chats_helpers_and_nothing_else(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    assert_eq!(d.name(), Some("helpers"));
    assert!(d.drawn("helper-h-review") && !d.drawn("helper-h-sub"));
    assert!(!d.drawn("helper-h-done"), "the idle one is under its tab");
    assert!(!d.drawn("helper-h-loose"), "another chat's helper is not listed");
    d.drive("helpers", "tab waiting");
    assert!(d.drawn("helper-h-sub") && !d.drawn("helper-h-review"));
    d.drive("helpers", "tab idle");
    assert!(d.drawn("helper-h-done") && !d.drawn("helper-h-review"));
    // With no chat named: all of them.
    d.escape();
    d.cx.update(|window, cx| super::open_helpers(None, window, cx));
    d.settle();
    d.drive("helpers", "tab idle");
    assert!(d.drawn("helper-h-loose"));
    d.escape();
    assert_eq!(d.name(), None);
}

/// A core's count of the messages it left out stops at its end, however many
/// the window drops besides.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_helpers_count_of_what_is_left_out_does_not_overflow(cx: &mut TestAppContext) {
    let mut d = open(cx);
    let many = vec![json!({ "role": "user", "text": "x" }); super::helpers::VIEW_KEEP + 1];
    d.host.answer(cmd::BACKGROUND_TRANSCRIPT, json!({ "messages": many, "leftOut": u64::MAX }));
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "watch h-review");
    assert!(!d.calls(cmd::BACKGROUND_TRANSCRIPT).is_empty());
    assert_eq!(d.name(), Some("helpers"));
}

/// A pane's badge hangs the popover just under itself, an edge on its own;
/// the status bar's count stands it over itself; a click on a card stays in
/// it, one past it closes it and reaches nothing under the scrim.
#[cfg(debug_assertions)]
#[gpui::test]
fn the_helpers_popover_hangs_from_what_opened_it_and_a_click_past_it_closes_it(cx: &mut TestAppContext) {
    use gpui::{point, px};
    // A task's preview as long as the core sends one (its first line, cut at
    // 100 characters), in three words too long to share a line: more than
    // the card's two lines, as paths in a task make it.
    let preview = format!("{} {} {}…", "a".repeat(38), "b".repeat(38), "c".repeat(21));
    let mut d = open_as(cx, move |host| {
        let mut rows = demo::helpers();
        rows[0]["task"] = json!(preview);
        host.answer(cmd::BACKGROUND_HELPERS, rows);
    });
    d.click("pane-1-helpers");
    assert_eq!(d.name(), Some("helpers"));
    let badge = d.cx.debug_bounds("pane-1-helpers").expect("the badge");
    let frame = d.cx.debug_bounds("helpers").expect("the popover");
    assert!(frame.top() > badge.bottom() && frame.top() <= badge.bottom() + px(8.), "just under the badge: {frame:?} {badge:?}");
    assert!(
        (frame.left() - badge.left()).abs() <= px(1.) || (frame.right() - badge.right()).abs() <= px(1.),
        "an edge on the badge's: {frame:?} {badge:?}"
    );
    // A click on a task lifts its two-line cut, and leaves the popover up;
    // another puts the cut back.
    let tall = |d: &mut D<'_>| d.cx.debug_bounds("helper-task-h-review").expect("the task").size.height;
    let cut = tall(&mut d);
    d.click("helper-task-h-review");
    let view = match d.dialog() {
        Some(Dialog::Helpers(v)) => v,
        _ => panic!("the popover closed on a click in it"),
    };
    assert!(view.read_with(d.cx, |v, _| v.task_whole("h-review")));
    let whole = tall(&mut d);
    assert!(whole > cut, "the card grows to show it all: {whole:?} over {cut:?}");
    d.click("helper-task-h-review");
    assert!(!view.read_with(d.cx, |v, _| v.task_whole("h-review")));
    assert_eq!(tall(&mut d), cut, "and is cut again");
    // A click past it closes it, on the scrim: the board under it is not
    // clicked.
    let active = d.state().active;
    d.cx.simulate_click(point(frame.right() + px(20.), frame.top() + px(20.)), Modifiers::none());
    d.settle();
    assert_eq!(d.name(), None);
    assert_eq!(d.state().active, active);
    d.click("pane-1-helpers-waiting");
    assert_eq!(d.name(), Some("helpers"));
    assert!(d.drawn("helper-h-sub"));
    let waiting = d.cx.debug_bounds("pane-1-helpers-waiting").expect("the waiting pill");
    let frame = d.cx.debug_bounds("helpers").expect("the popover");
    assert!(frame.top() > waiting.bottom() && frame.top() <= waiting.bottom() + px(8.));
    assert!((frame.left() - waiting.left()).abs() <= px(1.) || (frame.right() - waiting.right()).abs() <= px(1.));
    d.cx.simulate_click(point(frame.right() + px(20.), frame.top() + px(20.)), Modifiers::none());
    d.settle();
    // The status bar's count: over it.
    d.click("status-background");
    assert_eq!(d.name(), Some("helpers"));
    let count = d.cx.debug_bounds("status-background").expect("the count");
    let frame = d.cx.debug_bounds("helpers").expect("the popover");
    assert!(frame.bottom() < count.top() && frame.bottom() >= count.top() - px(8.), "just over the count: {frame:?} {count:?}");
}

/// A popover whose badge has gone (its chat's last helper over) does not
/// hang from where the badge was: it stands in the bottom right corner, also
/// once the window is resized; and the badge is not kept noted.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_popover_whose_badge_went_stands_in_the_corner(cx: &mut TestAppContext) {
    use gpui::{px, size};
    let mut d = open(cx);
    d.click("pane-1-helpers");
    let badge = d.cx.debug_bounds("pane-1-helpers").expect("the badge");
    let frame = d.cx.debug_bounds("helpers").expect("the popover");
    assert!(frame.top() > badge.bottom() && frame.top() <= badge.bottom() + px(8.), "under the badge: {frame:?} {badge:?}");
    let noted = super::pane_opener("pane-1", &"c-parser".into());
    assert!(super::opener_noted(&noted));
    let corner = |d: &mut D<'_>| {
        let window = d.cx.update(|window, _| window.viewport_size());
        let frame = d.cx.debug_bounds("helpers").expect("the popover is still up");
        assert!(
            window.width - frame.right() <= px(20.) && window.height - frame.bottom() <= px(20.),
            "in the bottom right corner: {frame:?} in {window:?}"
        );
    };
    d.host.answer(cmd::BACKGROUND_HELPERS, json!([]));
    d.cx.executor().advance_clock(super::helpers::LOOK_EVERY);
    d.settle();
    assert!(!d.drawn("pane-1-helpers"), "no helpers, no badge");
    assert!(!super::opener_noted(&noted), "a badge gone is let go of");
    assert!(super::opener_noted(super::STATUS_OPENER), "what is still drawn stays");
    corner(&mut d);
    d.cx.simulate_resize(size(px(1100.), px(700.)));
    d.settle();
    corner(&mut d);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_helper_is_watched_as_plain_text_stopped_and_deleted(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.click("helper-watch-h-review");
    assert_eq!(d.calls(cmd::BACKGROUND_TRANSCRIPT), vec![json!({ "id": "h-review", "since": null, "file": null })]);
    assert!(d.drawn("helpers-msg-2"), "its three messages");
    assert!(d.drawn("helpers-watch-status"));
    // Esc goes back to the list first, then closes it.
    d.escape();
    assert_eq!(d.name(), Some("helpers"));
    assert!(d.drawn("helper-h-review"));
    d.click("helper-stop-h-review");
    assert_eq!(d.calls(cmd::BACKGROUND_KILL), vec![json!({ "id": "h-review" })]);
    // One at work is not deleted before it is stopped.
    assert!(d.calls(cmd::BACKGROUND_DELETE).is_empty());
    d.drive("helpers", "tab idle");
    d.click("helper-delete-h-done");
    assert_eq!(d.calls(cmd::BACKGROUND_DELETE), vec![json!({ "id": "h-done", "stopWorking": false, "ofChat": null })]);
}

/// A watch follows new output while the reader is at its end, and leaves a
/// reader scrolled up where they are, whatever comes in meanwhile.
#[gpui::test]
fn a_watch_follows_new_output_only_while_read_to_the_end(cx: &mut TestAppContext) {
    let long: Vec<Value> = (0..40)
        .map(|i| {
            json!({ "role": "assistant", "text": format!("line {i}
of output") })
        })
        .collect();
    let mut d = open_as(cx, |host| {
        host.answer(cmd::BACKGROUND_TRANSCRIPT, json!({ "messages": long, "cursor": 40, "file": "h.jsonl", "running": true }));
    });
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "watch h-review");
    let view = match d.dialog() {
        Some(Dialog::Helpers(v)) => v,
        _ => panic!("no helpers popover"),
    };
    let scroll = view.read_with(d.cx, |v, _| v.watch_scroll()).expect("watching");
    let y = |s: &gpui::ScrollHandle| (f32::from(s.offset().y), f32::from(s.max_offset().y));
    let poll = |d: &mut D| {
        d.cx.executor().advance_clock(super::helpers::TAIL_RUNNING);
        d.settle();
    };
    poll(&mut d);
    let (at, max) = y(&scroll);
    assert!(max > 0. && at <= -max + 1., "longer than the view, and at its end: {at} of {max}");
    // Scrolled up to read: neither an empty look nor new messages move it.
    scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
    d.host.answer(cmd::BACKGROUND_TRANSCRIPT, json!({ "messages": [], "cursor": 40, "file": "h.jsonl", "running": true }));
    poll(&mut d);
    assert_eq!(y(&scroll).0, 0.);
    d.host.answer(
        cmd::BACKGROUND_TRANSCRIPT,
        json!({ "messages": [{ "role": "assistant", "text": "more" }], "cursor": 41, "file": "h.jsonl", "running": true }),
    );
    poll(&mut d);
    assert_eq!(y(&scroll).0, 0., "left where the reader is");
    // Back at the end: followed again.
    let max = y(&scroll).1;
    scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(-max)));
    poll(&mut d);
    let (at, max_now) = y(&scroll);
    assert!(max_now > max && at <= -max_now + 1., "followed: {at} of {max_now}");
}

/// Each row says whose the helper is (`top`, `watchedBy`), and so does its
/// read-only view; one with nothing to say has no such line.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_helpers_row_and_view_say_who_manages_and_watches_it(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.cx.update(|window, cx| super::open_helpers(None, window, cx));
    d.settle();
    assert!(d.drawn("helper-marks-h-review"));
    d.drive("helpers", "tab waiting");
    assert!(d.drawn("helper-marks-h-sub"));
    d.drive("helpers", "tab idle");
    assert!(d.drawn("helper-marks-h-done"), "managed by chat Parser, watched by the notes chat");
    d.drive("helpers", "watch h-done");
    assert!(d.drawn("helpers-watch-marks"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_helper_opened_as_a_chat_is_the_persons_for_good(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(
            cmd::BACKGROUND_PROMOTE,
            json!({ "id": "h-done", "provider": "codex", "accountPath": "C:\\accounts\\openai\\personal", "folder": "C:\\work\\parser", "worktreePath": null,
                    "sessionId": "s-1", "name": "write-tests", "nameGiven": true, "settings": { "model": "gpt-6-mini", "approval": "never" }, "tools": true }),
        );
        host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
    });
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "tab idle");
    d.click("helper-open-h-done");
    // It asks first: this takes the helper from its agent.
    assert!(d.calls(cmd::BACKGROUND_PROMOTE).is_empty());
    d.click("helpers-ask-yes");
    let begun = d.calls(cmd::BACKGROUND_PROMOTE);
    assert!(begun.len() == 1 && begun[0]["id"] == "h-done" && begun[0]["opening"].is_string(), "{begun:?}");
    let state = d.state();
    let chat = state.find("h-done").expect("a row with the helper's own id").clone();
    assert_eq!((chat.provider, chat.account.as_str()), (Provider::Codex, "personal"));
    assert_eq!(chat.given_name(), Some("write-tests"));
    assert_eq!(chat.session_id.as_deref(), Some("s-1"));
    assert!(chat.tools);
    // What it ran with: no sandbox named, so none is passed.
    assert_eq!((chat.model.as_deref(), chat.approval.as_deref(), chat.sandbox.as_deref()), (Some("gpt-6-mini"), Some("never"), None));
    // The core is told the row is made, and then it is seated.
    assert_eq!(d.calls(cmd::BACKGROUND_PROMOTED), vec![json!({ "id": "h-done", "error": null })]);
    assert!(state.shown().contains(&"h-done".into()));
    // A helper that is not a person's own is never remembered as their last choice.
    assert_ne!(state.new_chat.last_account.as_ref().map(|a| a.name.as_str()), Some("personal"));
}

/// A helper's opening begun just before an update froze the list ends in
/// it: where the core does not settle it, the row listed for it is taken
/// off though the list is frozen, and the update's last write of the list
/// waits for that.
#[gpui::test]
fn an_opening_begun_before_the_freeze_is_rolled_back_and_waited_for(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(
            cmd::BACKGROUND_PROMOTE,
            json!({ "id": "h-done", "provider": "codex", "accountPath": "C:\\accounts\\openai\\personal", "folder": "C:\\work\\parser", "worktreePath": null,
                    "sessionId": "s-1", "name": "write-tests", "settings": {}, "tools": true }),
        );
        host.defer(cmd::BACKGROUND_PROMOTED);
    });
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "open h-done");
    d.drive("helpers", "yes");
    let listed = d.state().find("h-done").cloned().expect("listed while the core settles it");
    assert_eq!((listed.name.as_str(), listed.given_name()), ("write-tests", None), "nobody is said to have named it");
    d.models.workspace.update(d.cx, |w, cx| w.freeze(cx));
    let saved = Rc::new(RefCell::new(None));
    let told = saved.clone();
    d.models.workspace.update(d.cx, |w, cx| w.save_for_install(move |r, _| *told.borrow_mut() = Some(r), cx));
    d.settle();
    assert_eq!(*saved.borrow(), None, "the last write waits for the opening");
    assert!(d.host.resolve(cmd::BACKGROUND_PROMOTED, Ok(json!(false))));
    d.settle();
    assert!(d.state().find("h-done").is_none(), "taken off though frozen");
    assert_eq!(*saved.borrow(), Some(Ok(())));
    let last = d.host.sends_of(crate::host::cmd::SAVE_WINDOW_STATE).last().cloned().expect("sent");
    assert!(!last["text"].as_str().unwrap().contains("h-done"), "the last write is without it");
}

#[gpui::test]
fn a_row_that_could_not_be_made_leaves_the_helper_its_agents(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(
            cmd::BACKGROUND_PROMOTE,
            json!({ "id": "h-done", "provider": "codex", "accountPath": "C:\\accounts\\openai\\gone", "folder": "C:\\work\\parser", "worktreePath": null,
                    "sessionId": null, "name": null, "settings": {}, "tools": false }),
        );
    });
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "open h-done");
    d.drive("helpers", "yes");
    assert!(d.state().find("h-done").is_none());
    let told = d.calls(cmd::BACKGROUND_PROMOTED);
    assert_eq!(told.len(), 1);
    assert!(told[0]["error"].as_str().unwrap().contains("no codex account"));
}

/// The fixture's chats with a row made for the helper `h-done`, listed and
/// not seated, as an opening leaves it until the core lets the helper go.
fn with_promoted_row() -> Value {
    let mut state = crate::demo::chats_state(2, true);
    let folder = state.folder_of("c-parser").expect("listed").path.clone();
    let mut row = state.find("c-notes").expect("listed").clone();
    (row.id, row.name) = ("h-done".into(), "write-tests".into());
    state.add_chat(&folder, row, false, || "f-promoted".into());
    crate::demo::kept(&state)
}

/// The demo's helpers, `h-done` among them being opened as a chat, and one
/// more being opened that no row was made for.
fn helpers_opening() -> Value {
    let mut rows = demo::helpers();
    let list = rows.as_array_mut().unwrap();
    list.iter_mut().find(|h| h["id"] == "h-done").unwrap()["promoting"] = json!(true);
    list.push(json!({ "id": "h-half", "parent": "c-parser", "name": "half", "provider": "claude", "state": "idle", "account": "work",
                      "effort": "", "startedMs": 1, "promoting": true }));
    rows
}

fn new_core(d: &mut D, revision: u64) {
    let mut core = crate::demo::core();
    core.pid += revision as u32;
    core_up_as(d, core, revision);
}

fn core_up_as(d: &mut D, core: crate::dto::Core, revision: u64) {
    let up = CoreState { state: LinkState::Up, core: Some(core), error: None, revision, ..Default::default() };
    assert!(d.mailbox.event(crate::host::event::CORE_STATE, serde_json::to_value(up).unwrap()));
    d.settle();
}

/// What a window gone before it was opening as chats is settled as it
/// starts, by what it has: the row made, the core is told and the row
/// seated; none made, the helper goes back to its agent. A helper that is
/// not being opened is left be.
#[gpui::test]
fn openings_left_unsettled_are_settled_as_the_window_starts(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, with_promoted_row());
        host.answer(cmd::BACKGROUND_HELPERS, helpers_opening());
        host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
    });
    let told = d.calls(cmd::BACKGROUND_PROMOTED);
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told.contains(&json!({ "id": "h-done", "error": null })));
    assert!(told.contains(&json!({ "id": "h-half", "error": "the window that was opening it as a chat went away" })));
    let state = d.state();
    assert!(state.find("h-done").is_some() && state.shown().contains(&"h-done".into()), "seated once the core let go");
}

/// A row made for an opening the core has given up since (the helper back
/// with its agent) is let go of as the window starts: a pane would only run
/// its conversation beside the helper.
#[gpui::test]
fn a_row_for_an_opening_the_core_gave_up_is_let_go_at_start(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, with_promoted_row());
        host.answer(cmd::BACKGROUND_PROMOTED, json!(false));
    });
    assert_eq!(d.calls(cmd::BACKGROUND_PROMOTED), vec![json!({ "id": "h-done", "error": null })]);
    assert!(d.state().find("h-done").is_none());
}

/// An opening whose row is made but which the core never answers keeps its
/// row, listed and not seated, through every try; the next core to come up
/// is told, and the row is seated then. The update's last write waits for
/// the first tries alone.
#[gpui::test]
fn an_opening_the_core_never_answered_is_settled_by_the_next_core(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(
            cmd::BACKGROUND_PROMOTE,
            json!({ "id": "h-done", "provider": "codex", "accountPath": "C:\\accounts\\openai\\personal", "folder": "C:\\work\\parser", "worktreePath": null,
                    "sessionId": "s-1", "name": "write-tests", "settings": {}, "tools": true }),
        );
        host.fail(cmd::BACKGROUND_PROMOTED, Some("the core went away"));
    });
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "open h-done");
    d.drive("helpers", "yes");
    d.escape();
    let admitted = |d: &mut D| d.models.workspace.read_with(d.cx, |w, _| w.admitted_for_tests());
    assert_eq!(admitted(&mut d), 1, "an update's last write waits for the first tries");
    d.cx.executor().advance_clock(std::time::Duration::from_secs(8));
    d.settle();
    assert_eq!(admitted(&mut d), 0, "and no longer");
    d.cx.executor().advance_clock(std::time::Duration::from_secs(120));
    d.settle();
    let tries = d.calls(cmd::BACKGROUND_PROMOTED).len();
    assert_eq!(tries, 9, "every try of SETTLE_RETRY");
    let state = d.state();
    assert!(state.find("h-done").is_some() && !state.shown().contains(&"h-done".into()), "kept, listed and not seated");
    assert!(!d.models.workspace.read_with(d.cx, |w, _| w.is_opening("h-done")));
    // The core back, still holding it: told now, and seated.
    d.host.fail(cmd::BACKGROUND_PROMOTED, None);
    d.host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
    d.host.answer(cmd::BACKGROUND_HELPERS, helpers_opening());
    new_core(&mut d, 2);
    assert_eq!(d.calls(cmd::BACKGROUND_PROMOTED)[tries], json!({ "id": "h-done", "error": null }));
    assert!(d.state().shown().contains(&"h-done".into()));
}

/// While this window is opening a helper, a core coming up settles nothing
/// of it: one opening, one word from it.
#[gpui::test]
fn a_core_coming_up_leaves_an_opening_under_way_to_it(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(
            cmd::BACKGROUND_PROMOTE,
            json!({ "id": "h-done", "provider": "codex", "accountPath": "C:\\accounts\\openai\\personal", "folder": "C:\\work\\parser", "worktreePath": null,
                    "sessionId": "s-1", "name": "write-tests", "settings": {}, "tools": true }),
        );
        host.defer(cmd::BACKGROUND_PROMOTED);
    });
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "open h-done");
    d.drive("helpers", "yes");
    assert_eq!(d.calls(cmd::BACKGROUND_PROMOTED).len(), 1);
    d.host.answer(cmd::BACKGROUND_HELPERS, helpers_opening());
    new_core(&mut d, 2);
    let told = d.calls(cmd::BACKGROUND_PROMOTED);
    assert_eq!(told.iter().filter(|t| t["id"] == "h-done").count(), 1, "{told:?}");
    assert!(d.host.resolve(cmd::BACKGROUND_PROMOTED, Ok(json!(true))));
    d.settle();
    assert!(d.state().shown().contains(&"h-done".into()));
}

fn promote_h_done(host: &FakeHost) {
    host.answer(
        cmd::BACKGROUND_PROMOTE,
        json!({ "id": "h-done", "provider": "codex", "accountPath": "C:\\accounts\\openai\\personal", "folder": "C:\\work\\parser", "worktreePath": null,
                "sessionId": "s-1", "name": "write-tests", "settings": {}, "tools": true }),
    );
}

fn open_h_done(d: &mut D) {
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "open h-done");
    d.drive("helpers", "yes");
}

#[gpui::test]
fn promotion_does_not_begin_when_its_queued_worker_runs_after_reconnect(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.reconnect(1);
        promote_h_done(host);
    });
    d.drive("dialog", "helpers c-parser");
    d.drive("helpers", "open h-done");
    d.cx.update(|window, cx| {
        assert!(super::drive("helpers", "yes", window, cx));
        d.host.reconnect(2);
    });
    d.settle();
    assert!(d.calls(cmd::BACKGROUND_PROMOTE).is_empty());
    assert!(d.state().find("h-done").is_none());
}

#[gpui::test]
fn promotion_does_not_settle_on_the_replacement_relay_after_its_write(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.reconnect(1);
        promote_h_done(host);
        host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
        host.defer(crate::cmd::FLUSH_WINDOW_STATE);
    });
    open_h_done(&mut d);
    assert_eq!(d.calls(cmd::BACKGROUND_PROMOTE).len(), 1);
    assert!(d.state().find("h-done").is_some(), "listed before the write");
    let seq = d.host.sends_of(crate::cmd::SAVE_WINDOW_STATE).iter().filter_map(|a| a["seq"].as_u64()).max().unwrap();
    d.host.reconnect(2);
    assert!(d.host.resolve(crate::cmd::FLUSH_WINDOW_STATE, Ok(json!({ "seq": seq }))));
    d.settle();
    assert!(d.calls(cmd::BACKGROUND_PROMOTED).is_empty());
    assert!(!d.state().shown().contains(&"h-done".into()));
}

#[gpui::test]
fn promotion_does_not_retry_settlement_on_the_replacement_relay(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.reconnect(1);
        promote_h_done(host);
        host.fail(cmd::BACKGROUND_PROMOTED, Some("busy"));
    });
    open_h_done(&mut d);
    d.escape(); // No independent popover refresh while the old retry wakes.
    assert_eq!(d.calls(cmd::BACKGROUND_PROMOTED).len(), 1);
    d.host.reconnect(2);
    d.host.fail(cmd::BACKGROUND_PROMOTED, None);
    d.host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
    d.cx.executor().advance_clock(std::time::Duration::from_secs(30));
    d.settle();
    assert_eq!(d.calls(cmd::BACKGROUND_PROMOTED).len(), 1);
    assert!(!d.state().shown().contains(&"h-done".into()));
}

/// The core hears the row is made only once the host says the list holding
/// it is on disk: a window gone between would leave the helper nobody's.
/// A row that could not be written is let go of, and the helper stays its
/// agent's.
#[gpui::test]
fn an_opening_is_said_made_only_once_its_row_is_written(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        promote_h_done(host);
        host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
        host.defer(crate::cmd::FLUSH_WINDOW_STATE);
    });
    open_h_done(&mut d);
    assert!(d.state().find("h-done").is_some(), "listed");
    assert!(d.calls(cmd::BACKGROUND_PROMOTED).is_empty(), "not said made before it is written");
    let seq = d.host.sends_of(crate::cmd::SAVE_WINDOW_STATE).iter().filter_map(|a| a["seq"].as_u64()).max().unwrap();
    assert!(d.host.resolve(crate::cmd::FLUSH_WINDOW_STATE, Ok(json!({ "seq": seq }))));
    d.settle();
    assert_eq!(d.calls(cmd::BACKGROUND_PROMOTED), vec![json!({ "id": "h-done", "error": null })]);
    assert!(d.state().shown().contains(&"h-done".into()));
}

#[gpui::test]
fn a_row_that_could_not_be_written_leaves_the_helper_its_agents(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        promote_h_done(host);
        host.fail(crate::cmd::FLUSH_WINDOW_STATE, Some("disk full"));
    });
    open_h_done(&mut d);
    assert!(d.state().find("h-done").is_none(), "let go of");
    let told = d.calls(cmd::BACKGROUND_PROMOTED);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0]["error"].as_str().unwrap().contains("not saved"), "{told:?}");
}

/// A row whose opening is under way, or which the core still holds for one,
/// is not deleted: the dialog says why and nothing is asked of the host.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_row_being_opened_is_not_deleted(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, with_promoted_row());
        host.answer(cmd::BACKGROUND_HELPERS, helpers_opening());
        host.defer(cmd::BACKGROUND_PROMOTED);
    });
    assert!(d.models.workspace.read_with(d.cx, |w, _| w.is_opening("h-done")), "being settled");
    let seam = d.models.workspace.read_with(d.cx, |w, _| w.seams.delete_chat.clone()).expect("the dialog plugs in");
    d.cx.update(|window, cx| seam("h-done".into(), window, cx));
    d.settle();
    d.click("delete-yes");
    assert!(d.calls(cmd::DELETE_SESSION).is_empty());
    let why = match d.dialog() {
        Some(Dialog::Delete(v)) => v.read_with(d.cx, |v, _| v.error.clone()),
        _ => panic!("the dialog stays"),
    };
    assert!(why.is_some_and(|w| w.contains("being opened from a helper")));
    assert!(d.state().find("h-done").is_some());
}

/// A list of helpers from a core since replaced, late, says nothing of the
/// helpers its replacement holds: neither its event nor an answer asked of
/// it counts, and Delete waits for the new core's own.
#[gpui::test]
fn a_late_list_from_a_core_since_replaced_does_not_count(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(cmd::BACKGROUND_HELPERS));
    let known = |d: &mut D| d.models.workspace.read_with(d.cx, |w, _| w.helpers_known());
    assert!(!known(&mut d), "the first core's list not in yet");
    new_core(&mut d, 2);
    // The first core's answer, asked of it before it went.
    assert!(d.host.resolve(cmd::BACKGROUND_HELPERS, Ok(json!([]))));
    d.settle();
    assert!(!known(&mut d), "asked of the core since replaced");
    let mut late = json!([]);
    crate::status::event::stamp(crate::host::event::HELPERS, &mut late, 1);
    assert!(d.mailbox.event(crate::host::event::HELPERS, late));
    d.settle();
    assert!(!known(&mut d), "sent by the core since replaced");
    let mut now = helpers_opening();
    crate::status::event::stamp(crate::host::event::HELPERS, &mut now, 2);
    assert!(d.mailbox.event(crate::host::event::HELPERS, now));
    d.settle();
    assert!(known(&mut d), "the new core's own");
    assert!(d.models.workspace.read_with(d.cx, |w, _| w.held_by_opening("h-done")));
}

/// A first list of helpers the core could not give is asked for again while
/// that core is up: a quiet core sends none of its own, and Delete would wait
/// on it for good.
#[gpui::test]
fn a_failed_first_list_of_helpers_is_asked_for_again(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.fail(cmd::BACKGROUND_HELPERS, Some("busy")));
    let known = |d: &mut D| d.models.workspace.read_with(d.cx, |w, _| w.helpers_known());
    assert!(!known(&mut d));
    d.host.fail(cmd::BACKGROUND_HELPERS, None);
    d.host.answer(cmd::BACKGROUND_HELPERS, json!([]));
    d.cx.executor().advance_clock(crate::workspace::HELPERS_RETRY_FIRST);
    d.settle();
    assert!(known(&mut d), "asked again");
}

/// A first list the core never answers, connected all the while, counts as
/// failed past `HELPERS_ASK` and is asked for again.
#[gpui::test]
fn an_unanswered_first_list_of_helpers_is_asked_for_again(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(cmd::BACKGROUND_HELPERS));
    let asked = |d: &mut D| d.calls(cmd::BACKGROUND_HELPERS).len();
    let first = asked(&mut d);
    d.cx.executor().advance_clock(crate::workspace::HELPERS_ASK + crate::workspace::HELPERS_RETRY_FIRST);
    d.settle();
    assert!(asked(&mut d) > first, "asked again");
    assert!(d.host.resolve_newest(cmd::BACKGROUND_HELPERS, Ok(json!([]))));
    d.settle();
    assert!(d.models.workspace.read_with(d.cx, |w, _| w.helpers_known()));
}

/// With the core down, Delete says so, in the dialog as it opens and on the
/// click, and asks nothing of the host; once it is back, the words go.
#[cfg(debug_assertions)]
#[gpui::test]
fn delete_says_when_the_core_is_down(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |_| {});
    let down = CoreState { state: LinkState::Down, core: None, error: None, revision: 2, ..Default::default() };
    assert!(d.mailbox.event(crate::host::event::CORE_STATE, serde_json::to_value(down).unwrap()));
    d.settle();
    let seam = d.models.workspace.read_with(d.cx, |w, _| w.seams.delete_chat.clone()).expect("the dialog plugs in");
    d.cx.update(|window, cx| seam("c-notes".into(), window, cx));
    d.settle();
    d.click("delete-yes");
    let error = |d: &mut D| match d.dialog() {
        Some(Dialog::Delete(v)) => v.read_with(d.cx, |v, _| v.error.clone()),
        _ => panic!("the dialog stays"),
    };
    assert_eq!(error(&mut d).as_deref(), Some(super::delete::NO_CORE));
    assert!(d.calls(cmd::DELETE_SESSION).is_empty());
    assert!(d.state().find("c-notes").is_some());
    new_core(&mut d, 3);
    assert_eq!(error(&mut d), None, "the core is back");
}

#[cfg(debug_assertions)]
#[gpui::test]
fn delete_closes_the_dialog_and_unlists_the_chat_before_the_core_answers(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(cmd::DELETE_SESSION));
    d.models.workspace.update(d.cx, |w, cx| {
        w.state.boards[1].slots[2][0] = Some("c-parser".into());
        cx.notify();
    });
    d.settle();
    assert!(d.drawn("row-c-parser"));
    assert!(d.drawn("pane-1-menu"));
    d.drive("dialog", "delete c-parser");
    d.click("delete-yes");

    assert_eq!(d.name(), None);
    assert!(!d.drawn("row-c-parser"));
    let state = d.state();
    assert!(state.find("c-parser").is_none());
    assert!(state.boards.iter().flat_map(|b| b.slots.iter().flatten().flatten()).all(|id| id.local() != Some("c-parser")));
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-parser" })]);
    assert_eq!(d.models.workspace.read_with(d.cx, |w, _| w.admitted_for_tests()), 1);
    let names = || d.calls(crate::host::cmd::CHAT_NAMES);
    assert!(names().last().unwrap()["names"]["c-parser"].is_string(), "the core can still name a worktree removal");
    assert!(d.host.resolve(cmd::DELETE_SESSION, Ok(Value::Null)));
    d.settle();
    assert!(d.calls(crate::host::cmd::CHAT_NAMES).last().unwrap()["names"]["c-parser"].is_null());
}

/// A periodic look can run while the core is still deleting a chat's session.
#[gpui::test]
fn a_chat_is_known_to_orphan_scans_until_the_core_answers_its_delete(cx: &mut TestAppContext) {
    use std::sync::atomic::{AtomicBool, Ordering};

    let running = Arc::new(AtomicBool::new(true));
    let session_running = running.clone();
    let mut d = open_as(cx, move |host| {
        host.answer(cmd::BACKGROUND_HELPERS, json!([]));
        host.defer(cmd::DELETE_SESSION);
        host.respond(ORPHAN_SESSIONS, move |args| {
            if session_running.load(Ordering::Relaxed) && !args["known"].as_array().unwrap().contains(&json!("c-notes")) {
                json!([{ "id": "c-notes", "provider": "claude", "cwd": "C:\\w", "accountPath": "C:\\a" }])
            } else {
                json!([])
            }
        });
    });
    let scans = d.calls(ORPHAN_SESSIONS).len();
    d.drive("dialog", "delete c-notes");
    d.drive("deletechat", "yes");
    assert_eq!(d.name(), None);
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-notes" })]);
    assert!(d.state().find("c-notes").is_none());
    d.models.status.update(d.cx, |v, cx| v.scan(cx));
    d.settle();
    let calls = d.calls(ORPHAN_SESSIONS);
    assert_eq!(calls.len(), scans + 1);
    assert!(calls.last().unwrap()["known"].as_array().unwrap().contains(&json!("c-notes")));
    assert!(d.models.status.read_with(d.cx, |v, _| v.orphans().is_empty()));

    running.store(false, Ordering::Relaxed);
    assert!(d.host.resolve(cmd::DELETE_SESSION, Ok(Value::Null)));
    d.settle();
    assert_eq!(d.name(), None);
    assert!(d.state().find("c-notes").is_none());
    let calls = d.calls(ORPHAN_SESSIONS);
    assert_eq!(calls.len(), scans + 2);
    assert!(!calls.last().unwrap()["known"].as_array().unwrap().contains(&json!("c-notes")));
    assert!(d.models.status.read_with(d.cx, |v, _| v.orphans().is_empty()));
}

#[gpui::test]
fn a_delete_with_a_lost_reply_stays_known_until_a_different_core_comes_up(cx: &mut TestAppContext) {
    use std::sync::atomic::{AtomicBool, Ordering};

    let running = Arc::new(AtomicBool::new(true));
    let session_running = running.clone();
    let mut d = open_as(cx, move |host| {
        host.defer(cmd::DELETE_SESSION);
        host.respond(ORPHAN_SESSIONS, move |args| {
            if session_running.load(Ordering::Relaxed) && !args["known"].as_array().unwrap().contains(&json!("c-notes")) {
                json!([{ "id": "c-notes", "provider": "claude", "cwd": "C:\\w", "accountPath": "C:\\a" }])
            } else {
                json!([])
            }
        });
    });
    let chat = d.state().find("c-notes").unwrap().clone();
    d.drive("dialog", "delete c-notes");
    d.drive("deletechat", "yes");
    // The failed transport can answer before the core publishes a new state.
    assert!(d.host.resolve(cmd::DELETE_SESSION, Err("the core stopped".into())));
    d.settle();
    assert!(d.state().find("c-notes").is_none());
    d.models.workspace.read_with(d.cx, |w, _| {
        assert_eq!(w.admitted_for_tests(), 0, "the update's last write can proceed");
        assert!(!w.notices().iter().any(|n| n.key == "delete"), "the core did not refuse");
    });
    let mut core = crate::demo::core();
    core_up_as(&mut d, core.clone(), 2);
    d.models.status.update(d.cx, |v, cx| v.scan(cx));
    d.settle();
    assert!(d.calls(ORPHAN_SESSIONS).last().unwrap()["known"].as_array().unwrap().contains(&json!("c-notes")));
    assert!(d.models.status.read_with(d.cx, |v, _| v.orphans().is_empty()));
    let calls = d.calls(crate::host::cmd::CHAT_NAMES);
    assert_eq!(calls.last().unwrap()["names"]["c-notes"], json!(chat.name));
    assert_eq!(calls.last().unwrap()["groups"]["c-notes"], json!(chat.board));

    // The same PID under a new start time is a different core process.
    running.store(false, Ordering::Relaxed);
    core.started += 1;
    core_up_as(&mut d, core, 3);
    assert!(!d.calls(ORPHAN_SESSIONS).last().unwrap()["known"].as_array().unwrap().contains(&json!("c-notes")));
    assert!(d.calls(crate::host::cmd::CHAT_NAMES).last().unwrap()["names"]["c-notes"].is_null());
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-notes" })]);
}

#[gpui::test]
fn a_failed_delete_shows_a_notice_and_leaves_the_session_to_the_orphan_scan(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.defer(cmd::DELETE_SESSION);
        host.defer(cmd::BACKGROUND_DELETE);
        host.respond(ORPHAN_SESSIONS, |args| {
            if args["known"].as_array().unwrap().contains(&json!("c-parser")) {
                json!([])
            } else {
                json!([{ "id": "c-parser", "provider": "claude", "cwd": "C:\\w", "accountPath": "C:\\a" }])
            }
        });
    });
    let name = d.state().find("c-parser").unwrap().name.clone();
    d.drive("dialog", "delete c-parser");
    d.drive("deletechat", "helpers");
    d.drive("deletechat", "yes");
    assert!(d.models.status.read_with(d.cx, |v, _| v.orphans().is_empty()));
    assert_eq!(d.calls(cmd::BACKGROUND_DELETE), vec![json!({ "id": "h-done", "stopWorking": false, "ofChat": "c-parser" })]);
    let error = "the core is not taking input: 512 KB waiting to be written";
    assert!(d.host.resolve(cmd::DELETE_SESSION, Err(error.into())));
    d.settle();
    assert_eq!(d.name(), None);
    assert!(d.state().find("c-parser").is_none());
    d.models.workspace.read_with(d.cx, |w, _| {
        let notice = w.notices().into_iter().find(|n| n.key == "delete").expect("delete failure notice");
        assert_eq!(notice.text, format!("Could not delete \"{name}\": {error}"));
        assert!(notice.ok);
    });
    assert!(d.models.status.read_with(d.cx, |v, _| v.orphans().iter().any(|o| o.id == "c-parser")));
    assert!(d.host.resolve(cmd::BACKGROUND_DELETE, Ok(Value::Null)));
    d.settle();
}

#[gpui::test]
fn another_dialog_can_open_and_another_chat_can_be_deleted_during_a_delete(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(cmd::DELETE_SESSION));
    d.drive("dialog", "delete c-notes");
    d.drive("deletechat", "yes");

    d.drive("dialog", "delete c-codex");
    assert_eq!(d.name(), Some("delete"));
    d.cx.dispatch_action(super::Confirm);
    d.settle();
    assert_eq!(d.name(), None);
    assert!(d.state().find("c-codex").is_none());
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-notes" }), json!({ "id": "c-codex" })]);

    d.new_chat();
    assert!(d.host.resolve_newest(cmd::DELETE_SESSION, Ok(Value::Null)));
    d.settle();
    let calls = d.calls(ORPHAN_SESSIONS);
    let known = calls.last().unwrap()["known"].as_array().unwrap();
    assert!(known.contains(&json!("c-notes")));
    assert!(!known.contains(&json!("c-codex")));
    assert!(d.host.resolve(cmd::DELETE_SESSION, Ok(Value::Null)));
    d.settle();
    assert_eq!(d.name(), Some("new-chat"), "the replies leave the new dialog up");
}

/// A delete is work an update's last write waits for until the core has
/// answered, even when the row is already off the list.
#[cfg(debug_assertions)]
#[gpui::test]
fn an_update_waits_for_the_cores_word_on_a_delete(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(cmd::BACKGROUND_HELPERS, json!([]));
        host.defer(cmd::DELETE_SESSION);
    });
    let admitted = |d: &mut D| d.models.workspace.read_with(d.cx, |w, _| w.admitted_for_tests());
    let delete = |d: &mut D, id: &str| {
        let seam = d.models.workspace.read_with(d.cx, |w, _| w.seams.delete_chat.clone()).expect("the dialog plugs in");
        let id = id.to_owned();
        d.cx.update(|window, cx| seam(id, window, cx));
        d.settle();
        d.click("delete-yes");
        d.settle();
    };
    delete(&mut d, "c-notes");
    assert_eq!(admitted(&mut d), 1, "held until the core answers");
    d.models.workspace.update(d.cx, |w, cx| w.freeze(cx));
    let refusal = format!("c-notes {}; it can be deleted once it has opened or is back with its agent", super::rows::HELD_AS_HELPER);
    assert!(d.host.resolve(cmd::DELETE_SESSION, Err(refusal)));
    d.settle();
    assert_eq!(admitted(&mut d), 0);
    assert!(d.state().find("c-notes").is_none(), "a failure does not put back the row");
    assert!(d.models.workspace.read_with(d.cx, |w, _| {
        w.notices().iter().any(|n| n.key == "delete" && n.text == "Could not delete \"Notes\": the session stays with its helper.")
    }));
    d.models.workspace.update(d.cx, |w, cx| w.thaw(cx));
    d.settle();
    let other = d.state().chats().map(|c| c.id.clone()).find(|id| id != "c-notes").expect("another row");
    delete(&mut d, &other);
    assert_eq!(admitted(&mut d), 1);
    d.models.workspace.update(d.cx, |w, cx| w.freeze(cx));
    let saved = Rc::new(RefCell::new(None));
    let told = saved.clone();
    d.models.workspace.update(d.cx, |w, cx| w.save_for_install(move |result, _| *told.borrow_mut() = Some(result), cx));
    d.cx.executor().advance_clock(std::time::Duration::from_secs(13));
    d.settle();
    assert_eq!(*saved.borrow(), None, "the last write still waits for the delete");
    assert!(!d.models.workspace.read_with(d.cx, |w, _| w.sealed()));
    assert_eq!(admitted(&mut d), 1);
    assert!(d.host.resolve(cmd::DELETE_SESSION, Ok(Value::Null)));
    d.settle();
    assert!(d.state().find(&other).is_none(), "an admitted delete can finish while frozen");
    assert_eq!(admitted(&mut d), 0);
    assert_eq!(*saved.borrow(), Some(Ok(())));
    assert!(d.models.workspace.read_with(d.cx, |w, _| w.sealed()));
    let last = d.host.sends_of(crate::host::cmd::SAVE_WINDOW_STATE).pop().expect("sent");
    assert!(!last["text"].as_str().unwrap().contains(&format!("\"{other}\"")), "the saved list omits the chat");
}

/// A row taken off the list while its opening is tried again is never said
/// made: the core hears it was not, and the helper stays its agent's.
#[gpui::test]
fn a_row_gone_meanwhile_is_never_said_made(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        promote_h_done(host);
        host.fail(cmd::BACKGROUND_PROMOTED, Some("the core went away"));
    });
    open_h_done(&mut d);
    d.models.workspace.update(d.cx, |w, cx| w.unlist_promoted("h-done", cx));
    d.host.fail(cmd::BACKGROUND_PROMOTED, None);
    d.host.answer(cmd::BACKGROUND_PROMOTED, json!(false));
    d.cx.executor().advance_clock(std::time::Duration::from_secs(1));
    d.settle();
    let told = d.calls(cmd::BACKGROUND_PROMOTED);
    let last = told.last().unwrap();
    assert!(last["error"].as_str().is_some_and(|e| e.contains("taken off the list")), "{told:?}");
}

/// A core that came up while an update froze the list is settled once the
/// update is called off.
#[gpui::test]
fn openings_held_off_by_an_update_are_settled_when_it_is_called_off(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, with_promoted_row());
        host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
    });
    let before = d.calls(cmd::BACKGROUND_PROMOTED).len();
    d.models.workspace.update(d.cx, |w, cx| w.freeze(cx));
    d.host.answer(cmd::BACKGROUND_HELPERS, helpers_opening());
    new_core(&mut d, 2);
    assert_eq!(d.calls(cmd::BACKGROUND_PROMOTED).len(), before, "nothing while frozen");
    d.models.workspace.update(d.cx, |w, cx| w.thaw(cx));
    d.settle();
    assert!(d.calls(cmd::BACKGROUND_PROMOTED).contains(&json!({ "id": "h-done", "error": null })));
    assert!(d.state().shown().contains(&"h-done".into()));
}

/// A row every word of whose opening went unanswered, the core up all the
/// while, is settled by the next list of helpers, not left until a restart.
#[gpui::test]
fn an_unsettled_row_is_settled_by_a_later_list(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        promote_h_done(host);
        host.fail(cmd::BACKGROUND_PROMOTED, Some("busy"));
    });
    open_h_done(&mut d);
    d.escape();
    d.cx.executor().advance_clock(std::time::Duration::from_secs(130));
    d.settle();
    assert!(!d.state().shown().contains(&"h-done".into()), "not yet");
    d.host.fail(cmd::BACKGROUND_PROMOTED, None);
    d.host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
    assert!(d.mailbox.event(crate::host::event::HELPERS, helpers_opening()));
    d.settle();
    assert!(d.state().shown().contains(&"h-done".into()));
}

/// Past VIEW_KEEP the oldest messages go; a reader away from the end keeps
/// the text they read where it was.
#[gpui::test]
fn a_watch_keeps_its_reader_in_place_as_old_messages_go(cx: &mut TestAppContext) {
    let msgs = |from: usize, n: usize| -> Vec<Value> {
        (from..from + n).map(|i| json!({ "role": "assistant", "text": format!("line {i}") })).collect()
    };
    let first = msgs(0, super::helpers::VIEW_KEEP);
    let mut d = open_as(cx, |host| {
        host.answer(cmd::BACKGROUND_TRANSCRIPT, json!({ "messages": first, "cursor": 1, "file": "h.jsonl", "running": true }));
    });
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "watch h-review");
    let view = match d.dialog() {
        Some(Dialog::Helpers(v)) => v,
        _ => panic!("no helpers popover"),
    };
    let scroll = view.read_with(d.cx, |v, _| v.watch_scroll()).expect("watching");
    d.host.answer(cmd::BACKGROUND_TRANSCRIPT, json!({ "messages": [], "cursor": 1, "file": "h.jsonl", "running": true }));
    d.cx.executor().advance_clock(super::helpers::TAIL_RUNNING);
    d.settle();
    let max = f32::from(scroll.max_offset().y);
    scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(-max / 2.)));
    d.cx.update(|window, _| window.refresh());
    d.settle();
    let top = |i: usize| f32::from(scroll.bounds_for_item(i).expect("laid out").origin.y);
    let gone = top(20) - top(0);
    assert!(gone > 0.);
    let before = f32::from(scroll.offset().y);
    d.host.answer(cmd::BACKGROUND_TRANSCRIPT, json!({ "messages": msgs(1000, 20), "cursor": 2, "file": "h.jsonl", "running": true }));
    d.cx.executor().advance_clock(super::helpers::TAIL_RUNNING);
    d.settle();
    let after = f32::from(scroll.offset().y);
    assert!((after - (before + gone)).abs() < 1., "moved up by what went: {before} + {gone}, now {after}");
}

/// A core silent at a word of an opening, `at`, holds an update's last write
/// no longer than `OPENING_HELD`, and is told the opening failed.
fn silent_at(cx: &mut TestAppContext, at: &str, first: impl FnOnce(&FakeHost)) {
    let mut d = open_as(cx, first);
    open_h_done(&mut d);
    d.escape();
    let admitted = |d: &mut D| d.models.workspace.read_with(d.cx, |w, _| w.admitted_for_tests());
    assert_eq!(admitted(&mut d), 1, "{at}");
    d.cx.executor().advance_clock(super::helpers::OPENING_HELD);
    d.settle();
    assert_eq!(admitted(&mut d), 0, "{at}: let go within OPENING_HELD");
    let told = d.calls(cmd::BACKGROUND_PROMOTED);
    let opening = d.calls(cmd::BACKGROUND_PROMOTE)[0]["opening"].clone();
    assert!(opening.is_string(), "{at}: the begin names its opening");
    assert!(
        told.iter().any(|w| w["error"].is_string() && w["opening"] == opening),
        "{at}: the core is told it failed, of which opening: {told:?}"
    );
    assert!(d.state().find("h-done").is_none(), "{at}: no row");
}

/// The first word, the helper asked for: unanswered, the core may hold it by
/// now, and hears the opening failed.
#[gpui::test]
fn a_core_silent_at_the_first_word_lets_an_update_go_in_time(cx: &mut TestAppContext) {
    silent_at(cx, "the helper asked for", |host| host.defer(cmd::BACKGROUND_PROMOTE));
}

/// The word that the row could not be saved, which comes last.
#[gpui::test]
fn a_core_silent_at_the_word_that_it_failed_lets_an_update_go_in_time(cx: &mut TestAppContext) {
    silent_at(cx, "the word that it failed", |host| {
        promote_h_done(host);
        host.fail(crate::cmd::FLUSH_WINDOW_STATE, Some("disk full"));
        host.defer(cmd::BACKGROUND_PROMOTED);
    });
}

/// A core that never answers holds an update's last write no longer than
/// the held tries take, each word bounded (`SETTLE_CALL`).
#[gpui::test]
fn a_silent_core_does_not_hold_an_update_past_its_limit(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        promote_h_done(host);
        host.defer(cmd::BACKGROUND_PROMOTED);
    });
    open_h_done(&mut d);
    d.escape();
    let admitted = |d: &mut D| d.models.workspace.read_with(d.cx, |w, _| w.admitted_for_tests());
    assert_eq!(admitted(&mut d), 1);
    d.cx.executor().advance_clock(crate::workspace::SETTLE_LIMIT - std::time::Duration::from_secs(1));
    d.settle();
    assert_eq!(admitted(&mut d), 0, "let go within SETTLE_LIMIT");
}

/// A settling begun as the window starts is work an update's last write
/// waits for, as a click's opening is.
#[gpui::test]
fn a_settling_under_way_holds_the_updates_last_write(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, with_promoted_row());
        host.answer(cmd::BACKGROUND_HELPERS, helpers_opening());
        host.defer(cmd::BACKGROUND_PROMOTED);
    });
    let admitted = |d: &mut D| d.models.workspace.read_with(d.cx, |w, _| w.admitted_for_tests());
    assert_eq!(admitted(&mut d), 2, "h-done's word and h-half's");
    assert!(d.host.resolve(cmd::BACKGROUND_PROMOTED, Ok(json!(true))));
    assert!(d.host.resolve(cmd::BACKGROUND_PROMOTED, Ok(json!(false))));
    d.settle();
    assert_eq!(admitted(&mut d), 0);
    assert!(d.state().shown().contains(&"h-done".into()));
}

/// With the core quiet, the helpers popover's own looks settle what is
/// left of an opening.
#[gpui::test]
fn the_popovers_looks_settle_what_is_left_of_an_opening(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(crate::cmd::WINDOW_STATE, with_promoted_row());
        host.answer(cmd::BACKGROUND_HELPERS, helpers_opening());
        host.fail(cmd::BACKGROUND_PROMOTED, Some("busy"));
    });
    d.cx.executor().advance_clock(std::time::Duration::from_secs(30));
    d.settle();
    assert!(!d.state().shown().contains(&"h-done".into()), "the start's tries went unanswered");
    d.host.fail(cmd::BACKGROUND_PROMOTED, None);
    d.host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    assert!(d.state().shown().contains(&"h-done".into()));
}

/// Until the core has listed its helpers, no chat is deleted: a row a window
/// gone left of an opening looks like any chat until then.
#[cfg(debug_assertions)]
#[gpui::test]
fn no_chat_is_deleted_before_the_helpers_are_listed(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(cmd::BACKGROUND_HELPERS));
    let seam = d.models.workspace.read_with(d.cx, |w, _| w.seams.delete_chat.clone()).expect("the dialog plugs in");
    d.cx.update(|window, cx| seam("c-notes".into(), window, cx));
    d.settle();
    d.click("delete-yes");
    assert!(d.calls(cmd::DELETE_SESSION).is_empty());
    assert!(d.state().find("c-notes").is_some());
    while d.host.resolve(cmd::BACKGROUND_HELPERS, Ok(demo::helpers())) {}
    d.settle();
    d.click("delete-yes");
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-notes" })]);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn a_run_that_did_not_end_by_itself_is_told_at_start(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(cmd::CRASH_REPORT, json!({ "reason": "a panic: index out of bounds at src/board.rs:212", "at": "2026-11-19 14:02:11", "log": "C:\\Luna\\luna.log" }));
    });
    assert_eq!(d.name(), Some("crash"));
    assert!(d.drawn("crash-reason") && d.drawn("crash-log"));
    d.click("crash-restart");
    assert_eq!(d.calls(cmd::RESTART_WINDOW).len(), 1);
    d.click("crash-continue");
    assert_eq!(d.name(), None);
}

#[gpui::test]
fn the_accounts_models_are_not_waited_for(cx: &mut TestAppContext) {
    // Asking the CLI for its models takes seconds: the dialog is usable without them meanwhile.
    let mut d = open_as(cx, |host| host.defer(cmd::CLAUDE_MODELS));
    let v = d.new_chat();
    assert!(v.read_with(d.cx, |v, _| v.can_create()));
    assert_eq!(v.read_with(d.cx, |v, _| v.model_entries().len()), 1, "no model is made up");
    assert!(d.host.resolve(
        cmd::CLAUDE_MODELS,
        Ok(json!([{ "slug": "opus", "displayName": "Opus", "efforts": ["low", "high"], "defaultEffort": "low" }]))
    ));
    d.settle();
    assert_eq!(v.read_with(d.cx, |v, _| v.model_entries().len()), 2);
    assert_eq!(shown(&mut d, &v, "effort"), None, "a list's default is not an alias's");
    v.update(d.cx, |v, cx| v.pick("effort", Some("max"), cx));
    assert_eq!(v.read_with(d.cx, |v, _| v.claude.picked.effort.clone()), "max", "picked, it is passed whatever the list says");
}

/// While an update installs (the chat list frozen until it is installed or
/// called off), no chat is made, quick or not, none is deleted and no helper
/// is opened as one: each is refused before anything is asked of the host,
/// so nothing happens that the list's last write would not hold. Thawed, the
/// same clicks go through.
#[cfg(debug_assertions)]
#[gpui::test]
fn while_an_update_installs_no_chat_is_made_deleted_or_promoted(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| {
        host.answer(
            cmd::BACKGROUND_PROMOTE,
            json!({ "id": "h-done", "provider": "codex", "accountPath": "C:\\accounts\\openai\\personal", "folder": "C:\\work\\parser", "worktreePath": null,
                    "sessionId": "s-1", "name": "write-tests", "settings": {}, "tools": true }),
        );
        host.answer(cmd::BACKGROUND_PROMOTED, json!(true));
    });
    let before = chat_ids(&d.state());
    d.models.workspace.update(d.cx, |w, cx| w.freeze(cx));
    d.settle();

    // The new-chat dialog: Create says why, and asks the host nothing.
    d.new_chat();
    let checks = d.calls(cmd::CHAT_FOLDER_CHECK).len();
    d.click("newchat-create");
    assert_eq!(d.name(), Some("new-chat"), "the dialog stays, with the reason");
    assert!(d.cx.debug_bounds("newchat-error").is_some());
    assert_eq!(d.calls(cmd::CHAT_FOLDER_CHECK).len(), checks);
    d.escape();
    // A quick chat: refused, it falls back to the dialog, nothing made.
    d.cx.dispatch_action(crate::keys::QuickChat);
    d.settle();
    d.escape();
    assert_eq!(chat_ids(&d.state()), before);

    // Delete: refused before the session is stopped.
    let seam = d.models.workspace.read_with(d.cx, |w, _| w.seams.delete_chat.clone()).expect("the dialog plugs in");
    d.cx.update(|window, cx| seam("c-notes".into(), window, cx));
    d.settle();
    d.click("delete-yes");
    assert!(d.calls(cmd::DELETE_SESSION).is_empty());
    assert!(d.state().find("c-notes").is_some());
    d.escape();

    // A helper opened as a chat: not taken from its agent.
    d.cx.update(|window, cx| super::open_helpers(Some("c-parser"), window, cx));
    d.settle();
    d.drive("helpers", "tab idle");
    d.click("helper-open-h-done");
    d.click("helpers-ask-yes");
    assert!(d.calls(cmd::BACKGROUND_PROMOTE).is_empty());
    assert!(d.state().find("h-done").is_none());
    d.escape();

    // Called off: the list takes changes again.
    d.models.workspace.update(d.cx, |w, cx| w.thaw(cx));
    d.settle();
    d.cx.update(|window, cx| seam("c-notes".into(), window, cx));
    d.settle();
    d.click("delete-yes");
    assert_eq!(d.calls(cmd::DELETE_SESSION), vec![json!({ "id": "c-notes" })]);
    assert!(d.state().find("c-notes").is_none());
}

#[gpui::test]
#[cfg(debug_assertions)]
fn held_requests_use_only_the_originating_native_link(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open_as(cx, |host| host.answer(cmd::HELD_ANSWER, Value::Null));
    let event = crate::event::DOCKER_HELD;
    let mut sample = super::held::sample();
    sample["name"] = json!("a".repeat(crate::identity::MAX_ENVIRONMENT_NAME));
    assert!(!crate::guest_wire::valid_event(event, &sample, 16384));
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("b".repeat(32)).unwrap());
    d.mailbox.attachment(1, "guest".into(), guest.clone());
    d.settle();
    d.mailbox.scoped_event(guest.binding(), event, sample.clone(), 256, || true);
    d.settle();
    assert_eq!(d.name(), None);
    for _ in 0..2 {
        d.mailbox.event(event, sample.clone());
    }
    d.settle();
    assert_eq!(d.name(), Some("docker-held"));
    let models = d.cx.update(|_, cx| crate::target_models(&guest.binding().target, cx).unwrap());
    d.cx.update(|window, cx| crate::focus_target(models, None, window, cx));
    d.cx.dispatch_action(super::Confirm);
    d.settle();
    assert!(d.calls(cmd::HELD_ANSWER).is_empty());
    d.arm_approval();
    d.click("held-allow");
    assert_eq!(d.name(), None);
    let answers = d.calls(cmd::HELD_ANSWER);
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0], serde_json::json!({"environment":"a".repeat(32),"id":"c".repeat(32),"allow":true}));
}

#[gpui::test]
#[cfg(debug_assertions)]
fn a_helpers_request_is_allowed_by_an_explicit_click_alone(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let event = crate::event::HELPER_APPROVAL;
    let sample = super::approval::sample(false);
    // Sent again, as a core does to every window that connects: asked once.
    for _ in 0..2 {
        d.mailbox.event(event, sample.clone());
    }
    d.settle();
    assert_eq!(d.name(), Some("helper-approval"));
    assert_eq!(d.host.desktop.notices.lock().unwrap().len(), 1, "told on the desktop, for a window that is hidden");
    d.cx.dispatch_action(super::Confirm);
    d.settle();
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty(), "Enter allows nothing");
    // Nor does a click meant for what was there before.
    d.click("approval-allow");
    assert_eq!(d.name(), Some("helper-approval"));
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty());
    d.arm_approval();
    d.click("approval-allow");
    assert_eq!(d.name(), None);
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "e".repeat(32), "allow": true })]);

    // Esc is a no.
    d.mailbox.event(event, super::approval::sample(true));
    d.settle();
    d.escape();
    assert_eq!(d.name(), None);
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER)[1], json!({ "id": "e".repeat(32), "allow": false }));
}

/// The second click of a double one lands on the request that came up behind
/// the first, and allows nothing there.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_double_click_allows_one_request(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let event = crate::event::HELPER_APPROVAL;
    let mut second = super::approval::sample(false);
    second["id"] = json!("f".repeat(32));
    d.mailbox.event(event, super::approval::sample(false));
    d.mailbox.event(event, second);
    d.settle();
    d.arm_approval();
    d.click("approval-allow");
    d.click("approval-allow");
    assert_eq!(d.name(), Some("helper-approval"), "the second is up, and waits");
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "e".repeat(32), "allow": true })]);
    d.arm_approval();
    d.click("approval-allow");
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER)[1], json!({ "id": "f".repeat(32), "allow": true }));
}

/// A popover holds nothing begun, so it gives way.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_request_comes_up_over_a_popover_which_is_back_after_it(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    d.drive("dialog", "helpers all");
    d.mailbox.event(crate::event::HELPER_APPROVAL, super::approval::sample(false));
    d.settle();
    assert_eq!(d.name(), Some("helper-approval"), "it does not wait for the popover to be closed");
    // Opened over it, the popover waits: the request stays in sight.
    d.drive("dialog", "helpers all");
    assert_eq!(d.name(), Some("helper-approval"));
    d.arm_approval();
    d.click("approval-allow");
    assert_eq!(d.name(), Some("helpers"));
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "e".repeat(32), "allow": true })]);
    d.escape();
    assert_eq!(d.name(), None);
}

/// The popover shows no banner, so one opened over New chat, which did, has the
/// request over it.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_popover_opened_while_a_request_waits_does_not_hide_it(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    d.new_chat();
    d.mailbox.event(crate::event::HELPER_APPROVAL, super::approval::sample(false));
    d.settle();
    assert!(d.name() == Some("new-chat") && d.drawn("approval-show"));
    d.drive("dialog", "helpers all");
    assert_eq!(d.name(), Some("helper-approval"));
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty(), "nothing is answered for it");
    d.escape();
    assert_eq!(d.name(), Some("helpers"));
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "e".repeat(32), "allow": false })]);
}

/// What was begun in New chat is neither lost to a request nor hides it.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_request_shows_over_new_chat_with_its_time_and_gives_the_draft_back(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let draft = d.new_chat();
    let mut second = super::approval::sample(true);
    second["id"] = json!("f".repeat(32));
    d.mailbox.event(crate::event::HELPER_APPROVAL, super::approval::sample(false));
    d.mailbox.event(crate::event::HELPER_APPROVAL, second);
    d.settle();
    assert_eq!(d.name(), Some("new-chat"), "it is not taken from under the person");
    assert!(d.drawn("approval-show"));
    d.click("approval-show");
    assert_eq!(d.name(), Some("helper-approval"));
    d.escape();
    assert!(matches!(d.dialog(), Some(Dialog::NewChat(v)) if v == draft), "the same dialog, as it was left");
    assert!(d.drawn("approval-show"), "the second still waits");
    let answers = d.calls(cmd::HELPER_APPROVAL_ANSWER);
    assert_eq!(answers, vec![json!({ "id": "e".repeat(32), "allow": false })]);
    // A chat made while a request is over its dialog answers nothing.
    d.click("approval-show");
    let layer = d.view.read_with(d.cx, |v, _| v.dialogs.clone());
    let id = draft.entity_id();
    d.cx.update(|window, cx| layer.update(cx, |l, cx| l.close_done(id, window, cx)));
    d.settle();
    assert_eq!(d.name(), Some("helper-approval"));
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER).len(), 1);
    d.escape();
    assert_eq!(d.name(), None, "the dialog that was done does not come back");
}

/// A New chat whose target comes back while a request is over it is not left
/// on what it was before.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_target_that_comes_back_reaches_new_chat_under_a_request(cx: &mut TestAppContext) {
    let mut d = open(cx);
    d.new_chat();
    let down = CoreState { state: LinkState::Down, core: None, error: None, revision: 2, ..Default::default() };
    assert!(d.mailbox.event(crate::host::event::CORE_STATE, serde_json::to_value(down).unwrap()));
    d.settle();
    d.mailbox.event(crate::event::HELPER_APPROVAL, super::approval::sample(false));
    d.settle();
    d.click("approval-show");
    assert_eq!(d.name(), Some("helper-approval"));
    new_core(&mut d, 3);
    d.escape();
    let Some(Dialog::NewChat(v)) = d.dialog() else { panic!("New chat is back") };
    assert!(v.read_with(d.cx, |v, _| v.can_create()), "it is a dialog of the target as it is now");
}

/// A dialog put in a request's place does not answer it: it waits again, with
/// the time it had left.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_request_another_dialog_replaces_waits_again(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let mut short = super::approval::sample(false);
    short["leftMs"] = json!(60_000);
    d.mailbox.event(crate::event::HELPER_APPROVAL, short);
    d.settle();
    let until = |d: &mut D<'_>| {
        let Some(Dialog::HelperApproval(v)) = d.dialog() else { panic!("the request is up") };
        v.read_with(d.cx, |v, _| v.unanswered().unwrap().until())
    };
    let first = until(&mut d);
    d.drive("dialog", "new-chat");
    assert_eq!(d.name(), Some("new-chat"));
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty());
    assert!(d.drawn("approval-show"));
    d.escape();
    assert_eq!(d.name(), Some("helper-approval"), "up again with nothing over it");
    assert_eq!(until(&mut d), first, "with no more time than it had");
}

/// A request longer than the dialog is allowed only once its end was seen.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_long_request_is_allowed_only_once_read_to_its_end(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let mut long = super::approval::sample(false);
    long["question"]["details"][0]["value"] = json!("echo one\n".repeat(400));
    d.mailbox.event(crate::event::HELPER_APPROVAL, long);
    d.settle();
    d.arm_approval();
    d.click("approval-allow");
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty());
    assert!(d.drawn("approval-more"), "it says why Allow is closed");
    let Some(Dialog::HelperApproval(view)) = d.dialog() else { panic!("the request is up") };
    let scroll = view.read_with(d.cx, |v, cx| v.keys.read(cx).scroll.clone());
    assert!(f32::from(scroll.max_offset().y) > 100., "it does not fit");
    view.update(d.cx, |_, cx| {
        scroll.scroll_to_bottom();
        cx.notify();
    });
    d.settle();
    view.update(d.cx, |_, cx| cx.notify());
    d.settle();
    assert!(!d.drawn("approval-more"));
    d.click("approval-allow");
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER).len(), 1);
}

/// Every kind of request is answered without the mouse: Tab goes round its
/// buttons and never out of the dialog, Enter and Space press the one it is on.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_request_is_answered_from_the_keyboard(cx: &mut TestAppContext) {
    use super::keys::Stop;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let mut settings = super::approval::settings_sample();
    settings["question"]["changes"].as_array_mut().unwrap().truncate(1);
    for (ask, key) in [(super::approval::sample(false), "enter"), (super::approval::sample(true), "space"), (settings, "enter")] {
        d.mailbox.event(crate::event::HELPER_APPROVAL, ask);
        d.settle();
        assert_eq!(d.on_button(), None, "it starts on no button");
        d.arm_approval();
        assert_eq!(d.on_button(), None, "nor does it go to Allow as that opens");
        for stop in [Stop::Deny, Stop::Allow, Stop::Close, Stop::Deny, Stop::Allow] {
            d.press("tab");
            assert_eq!(d.on_button(), Some(stop));
        }
        d.press("shift-tab");
        assert_eq!(d.on_button(), Some(Stop::Deny));
        d.press("tab");
        d.wait(500);
        d.press(key);
        assert_eq!(d.name(), None);
    }
    let answers = d.calls(cmd::HELPER_APPROVAL_ANSWER);
    assert_eq!(answers.len(), 3);
    assert!(answers.iter().all(|a| a["allow"] == json!(true)), "{answers:?}");
    // Deny and the close box, both a no.
    for (tabs, key) in [(1, "space"), (3, "enter")] {
        d.mailbox.event(crate::event::HELPER_APPROVAL, super::approval::sample(false));
        d.settle();
        d.arm_approval();
        for _ in 0..tabs {
            d.press("tab");
        }
        d.press(key);
        assert_eq!(d.name(), None);
        assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER).last().unwrap()["allow"], json!(false));
    }
}

/// The keys scroll a long request, and its end seen that way opens Allow; until
/// then Tab passes that by.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_long_request_is_read_and_allowed_from_the_keyboard(cx: &mut TestAppContext) {
    use super::keys::Stop;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let long = |id: &str| {
        let mut long = super::approval::sample(false);
        long["id"] = json!(id.repeat(32));
        long["question"]["details"][0]["value"] = json!("echo one\n".repeat(100));
        long
    };
    d.mailbox.event(crate::event::HELPER_APPROVAL, long("a"));
    d.settle();
    d.arm_approval();
    d.press("tab");
    d.press("tab");
    assert_eq!(d.on_button(), Some(Stop::Close), "Allow is closed");
    let at = |d: &mut D<'_>| d.scrolled();
    d.press("down");
    let line = at(&mut d);
    assert!(line > gpui::px(0.));
    d.press("pagedown");
    let page = at(&mut d);
    assert!(page > line * 2.);
    d.press("up");
    assert!(at(&mut d) < page);
    d.press("home");
    assert_eq!(at(&mut d), gpui::px(0.));
    assert!(d.drawn("approval-more"));
    let pages = (0..100).take_while(|_| {
        d.press("pagedown");
        d.drawn("approval-more")
    });
    assert!((1..99).contains(&pages.count()), "page by page to its end");
    assert_eq!(d.on_button(), Some(Stop::Close), "scrolling leaves the keyboard where it was");
    d.press("shift-tab");
    assert_eq!(d.on_button(), Some(Stop::Allow));
    d.wait(500);
    d.press("enter");
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "a".repeat(32), "allow": true })]);

    d.mailbox.event(crate::event::HELPER_APPROVAL, long("b"));
    d.settle();
    d.arm_approval();
    d.press("end");
    assert!(!d.drawn("approval-more"));
    assert_eq!(d.on_button(), None);
}

/// A Docker request comes up under the same hands: the same keys, for its two
/// yeses, and a click counts for either only once the request could be read.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_docker_request_goes_by_the_keys_of_every_request(cx: &mut TestAppContext) {
    use super::keys::Stop;
    let mut d = open_as(cx, |host| host.answer(cmd::HELD_ANSWER, Value::Null));
    let ask = |d: &mut D<'_>, id: &str, long: bool| {
        let mut ask = super::held::sample();
        ask["id"] = json!(id.repeat(32));
        ask["question"]["id"] = ask["id"].clone();
        if long {
            ask["question"]["fields"] = json!(vec!["Windows path E:\\fixtures mounted at /data (read-only)"; 60]);
        }
        d.mailbox.event(crate::event::DOCKER_HELD, ask);
        d.settle();
        assert_eq!(d.name(), Some("docker-held"));
    };
    // A chat's mode switched, or a list walked, and the draft sent.
    ask(&mut d, "1", false);
    for (after, key) in
        [(300, "shift-tab"), (250, "shift-tab"), (150, "shift-tab"), (80, "enter"), (80, "tab"), (450, "tab"), (80, "enter")]
    {
        d.wait(after);
        d.press(key);
        d.unanswered(key);
        assert_eq!(d.on_button(), None, "asleep all along: {key}");
    }
    // Awake, round its buttons, and straight after a Tab neither yes counts.
    d.wait(500);
    for stop in [Stop::Deny, Stop::Allow, Stop::Remember] {
        d.press("tab");
        assert_eq!(d.on_button(), Some(stop));
        if stop != Stop::Deny {
            d.press("enter");
            d.unanswered("straight after Tab");
        }
    }
    d.wait(500);
    d.press("enter");
    let answer = |id: &str, allow: bool| json!({ "environment": "a".repeat(32), "id": id.repeat(32), "allow": allow });
    let mut remembered = answer("1", true);
    remembered["remember"] = json!(true);
    let mut answers = vec![remembered];
    assert_eq!(d.calls(cmd::HELD_ANSWER), answers);
    for (id, tabs, allow) in [("2", 2, true), ("3", 1, false), ("4", 4, false)] {
        ask(&mut d, id, false);
        d.wait(500);
        for _ in 0..tabs {
            d.press("tab");
        }
        d.wait(500);
        d.press("space");
        answers.push(answer(id, allow));
        assert_eq!((d.name(), d.calls(cmd::HELD_ANSWER)), (None, answers.clone()));
    }
    // A long one: End and Home, or a held key, typed for a chat read nothing.
    ask(&mut d, "5", true);
    for (after, key) in [(100, "end"), (100, "home"), (450, "end"), (450, "home")] {
        d.wait(after);
        d.press(key);
    }
    for _ in 0..60 {
        d.key_down("down", true);
        d.wait(30);
    }
    d.key_up("down");
    assert_eq!(d.scrolled(), gpui::px(0.));
    d.wait(500);
    assert!(d.drawn("held-more"));
    for id in ["held-allow", "held-remember"] {
        d.click(id);
        assert_eq!((d.name(), d.calls(cmd::HELD_ANSWER).len()), (Some("docker-held"), answers.len()), "{id}: not read to its end");
    }
    d.wait(500);
    for stop in [Stop::Deny, Stop::Close] {
        d.press("tab");
        assert_eq!(d.on_button(), Some(stop), "Tab passes both by");
    }
    d.press("end");
    assert!(!d.drawn("held-more"));
    d.click("held-allow");
    answers.push(answer("5", true));
    assert_eq!((d.name(), d.calls(cmd::HELD_ANSWER)), (None, answers.clone()));
    // A second click, meant for the one before.
    ask(&mut d, "6", false);
    d.click("held-allow");
    assert_eq!((d.name(), d.calls(cmd::HELD_ANSWER).len()), (Some("docker-held"), answers.len()));
}

/// While a yes that Luna keeps is on its way nothing takes the dialog down, so
/// that a save that failed is always told.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_docker_yes_on_its_way_is_not_closed_over_its_error(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(cmd::HELD_ANSWER));
    let sample = super::held::sample();
    d.mailbox.event(crate::event::DOCKER_HELD, sample.clone());
    d.settle();
    d.wait(500);
    d.click("held-remember");
    assert_eq!(d.calls(cmd::HELD_ANSWER).len(), 1);
    for stop in ["tab", "tab", "shift-tab"] {
        d.wait(500);
        d.press(stop);
        assert_eq!(d.on_button(), None, "no button takes a click");
        d.press("enter");
    }
    d.press("escape");
    d.click("held-deny");
    d.click("docker-held-close");
    // The question is over for the core, and another takes its place.
    let mut next = sample.clone();
    next["id"] = json!("e".repeat(32));
    next["question"]["id"] = next["id"].clone();
    d.mailbox.event(crate::event::DOCKER_HELD, next);
    d.settle();
    assert_eq!((d.name(), d.calls(cmd::HELD_ANSWER).len()), (Some("docker-held"), 1));
    assert!(d.host.resolve(cmd::HELD_ANSWER, Err("the disk is full".into())));
    d.settle();
    assert_eq!(d.name(), Some("docker-held"));
    let error = |d: &mut D<'_>| {
        let Some(Dialog::Held(v)) = d.dialog() else { panic!("a question is up") };
        v.read_with(d.cx, |v, _| v.error().map(str::to_owned))
    };
    assert_eq!(error(&mut d).as_deref(), Some("the disk is full"));
    // Read, it goes, and the one that waited comes up.
    d.press("escape");
    assert_eq!((d.name(), error(&mut d)), (Some("docker-held"), None));
    // One that is never answered does not stay for good.
    d.wait(500);
    d.click("held-remember");
    d.press("escape");
    // Nor does New chat take its place: it comes after it.
    d.cx.dispatch_action(crate::keys::NewChat);
    d.settle();
    assert_eq!(error(&mut d), None);
    d.wait(10_000);
    assert!(error(&mut d).unwrap().starts_with(super::approval::UNANSWERED));
    d.press("escape");
    assert_eq!(d.name(), Some("new-chat"));
}

/// The same for a helper's request: its no closes nothing over "Allowing...".
#[gpui::test]
#[cfg(debug_assertions)]
fn a_helpers_yes_on_its_way_is_not_closed_over_its_error(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.defer(cmd::HELPER_APPROVAL_ANSWER));
    let error = |d: &mut D<'_>| {
        let Some(Dialog::HelperApproval(v)) = d.dialog() else { panic!("the request is up") };
        v.read_with(d.cx, |v, _| v.error().map(str::to_owned))
    };
    for (id, answer) in [("1", Some("the request is over")), ("2", None)] {
        d.mailbox.event(crate::event::HELPER_APPROVAL, short(id));
        d.settle();
        d.wait(500);
        d.click("approval-allow");
        d.wait(500);
        d.press("tab");
        assert_eq!(d.on_button(), None, "no button takes a click");
        d.press("enter");
        d.press("escape");
        d.click("approval-deny");
        d.click("helper-approval-close");
        // The core tells every window that it is over before it answers this one.
        d.mailbox.event(crate::event::HELPER_APPROVAL, json!({ "id": id.repeat(32) }));
        d.settle();
        assert_eq!(error(&mut d), None);
        match answer {
            Some(why) => assert!(d.host.resolve(cmd::HELPER_APPROVAL_ANSWER, Err(why.into()))),
            None => d.wait(10_000),
        }
        d.settle();
        assert_eq!(error(&mut d).as_deref(), Some(answer.unwrap_or(super::approval::UNANSWERED)));
        d.press("escape");
        assert_eq!(d.name(), None);
    }
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER).len(), 2, "two yeses and no no");
}

/// The driver's `keys` presses a button as a person does, pauses included.
#[gpui::test]
#[cfg(debug_assertions)]
fn the_drivers_keys_press_a_button_of_a_request(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    d.mailbox.event(crate::event::HELPER_APPROVAL, short("1"));
    d.settle();
    let keys = |d: &mut D<'_>, keys: &str| {
        d.cx.update(|window, cx| assert!(super::drive("keys", keys, window, cx)));
        d.settle();
    };
    d.wait(500);
    keys(&mut d, "tab tab enter");
    d.unanswered("straight after Tab");
    d.wait(500);
    keys(&mut d, "enter");
    assert_eq!((d.name(), d.calls(cmd::HELPER_APPROVAL_ANSWER).len()), (None, 1));
}

/// What takes the focus behind a dialog gives it back, and no key reaches it.
#[gpui::test]
#[cfg(debug_assertions)]
fn what_is_behind_a_dialog_takes_no_keyboard(cx: &mut TestAppContext) {
    use super::keys::Stop;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let behind = d.models.home.clone();
    d.mailbox.event(crate::event::HELPER_APPROVAL, short("1"));
    d.settle();
    d.wait(500);
    d.press("tab");
    assert_eq!(d.on_button(), Some(Stop::Deny));
    // Taken between two frames: it keeps the button it was on.
    d.cx.update(|window, cx| behind.focus(window, cx));
    d.settle();
    assert_eq!(d.on_button(), Some(Stop::Deny));
    // A key that comes before the next frame is nobody's.
    let layer = d.view.read_with(d.cx, |v, _| v.dialogs.clone());
    d.cx.update(|window, cx| {
        behind.focus(window, cx);
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-n").unwrap(), cx);
        assert!(layer.read(cx).focus.contains_focused(window, cx));
    });
    d.settle();
    assert_eq!(d.name(), Some("helper-approval"), "no binding had it");
    // It is the person's to answer as before.
    d.wait(500);
    d.press("tab");
    d.wait(500);
    while d.on_button() != Some(Stop::Allow) {
        d.press("tab");
    }
    d.wait(500);
    d.press("enter");
    assert_eq!((d.name(), d.calls(cmd::HELPER_APPROVAL_ANSWER).len()), (None, 1));
}

/// The request `id`, short enough to be read at once.
#[cfg(debug_assertions)]
fn short(id: &str) -> Value {
    let mut ask = super::approval::sample(false);
    ask["id"] = json!(id.repeat(32));
    ask
}

/// The request `id`, longer than the dialog.
#[cfg(debug_assertions)]
fn long(id: &str) -> Value {
    let mut ask = short(id);
    ask["question"]["details"][0]["value"] = json!("echo one\n".repeat(100));
    ask
}

/// A chat's mode switched and its draft sent as a request comes up: none of
/// those keys is the dialog's, however fast they come.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_chats_mode_switched_and_its_draft_sent_allow_nothing(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let sequences: [&[(u64, &'static str)]; 5] = [
        &[(300, "shift-tab"), (250, "shift-tab"), (150, "shift-tab"), (80, "enter")],
        &[(300, "tab"), (250, "tab"), (80, "enter")],
        // Woken by a pause, and on Allow: the draft goes all the same.
        &[(600, "shift-tab"), (250, "shift-tab"), (150, "shift-tab"), (80, "enter")],
        &[(600, "tab"), (150, "tab"), (80, "enter"), (80, "enter")],
        &[(499, "tab"), (499, "tab"), (499, "tab"), (499, "space")],
    ];
    for (i, keys) in sequences.into_iter().enumerate() {
        let id = ["a", "b", "c", "d", "e"][i];
        d.mailbox.event(crate::event::HELPER_APPROVAL, short(id));
        d.settle();
        for (after, key) in keys {
            d.wait(*after);
            d.press(key);
            d.unanswered(&format!("{keys:?}"));
        }
        if keys[0].0 < 500 {
            assert_eq!(d.on_button(), None, "asleep all along: {keys:?}");
        }
        d.mailbox.event(crate::event::HELPER_APPROVAL, json!({ "id": id.repeat(32) }));
        d.settle();
        assert_eq!(d.name(), None);
    }
}

/// A list is not read by keys typed for a chat, nor by one held since before.
#[gpui::test]
#[cfg(debug_assertions)]
fn keys_typed_for_a_chat_read_no_list(cx: &mut TestAppContext) {
    use super::keys::Stop;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let unread = |d: &mut D<'_>, why: &str| {
        assert_eq!(d.scrolled(), gpui::px(0.), "{why}");
        d.wait(500);
        assert!(d.drawn("approval-more"), "{why}");
        for stop in [Stop::Deny, Stop::Close] {
            d.press("tab");
            assert_eq!(d.on_button(), Some(stop), "Tab passes the closed Allow: {why}");
        }
        d.unanswered(why);
    };
    d.mailbox.event(crate::event::HELPER_APPROVAL, long("a"));
    d.settle();
    for (after, key) in [(100, "end"), (100, "home"), (450, "end"), (450, "home")] {
        d.wait(after);
        d.press(key);
    }
    unread(&mut d, "End, then Home");
    // Held since before: its repeats, the first of them late as well.
    for (before, id, key, first) in
        [("a", "b", "down", 0), ("b", "c", "pagedown", 30), ("c", "d", "down", 990), ("d", "e", "pagedown", 990)]
    {
        d.mailbox.event(crate::event::HELPER_APPROVAL, json!({ "id": before.repeat(32) }));
        d.mailbox.event(crate::event::HELPER_APPROVAL, long(id));
        d.settle();
        d.wait(first);
        for _ in 0..60 {
            d.key_down(key, true);
            d.wait(30);
        }
        d.key_up(key);
        unread(&mut d, key);
    }
    // One pressed while the dialog is awake scrolls for as long as it is held.
    d.wait(500);
    d.key_down("down", false);
    for _ in 0..200 {
        d.key_down("down", true);
    }
    d.key_up("down");
    assert!(!d.drawn("approval-more"));
}

/// The keyboard sleeps till nobody has typed for half a second, and again after
/// a key that is none of the dialog's.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_key_meant_for_something_else_allows_nothing(cx: &mut TestAppContext) {
    use super::keys::Stop;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let event = crate::event::HELPER_APPROVAL;
    let to_allow = |d: &mut D<'_>| {
        d.wait(500);
        d.press("tab");
        d.press("tab");
        assert_eq!(d.on_button(), Some(Stop::Allow));
    };
    d.cx.update(|window, _| window.activate_window());
    d.settle();
    d.mailbox.event(event, short("a"));
    d.settle();
    // A key each 400 ms: it never wakes.
    for key in ["shift-tab", "f", "tab", "i", "tab", "x", "space", "tab", "enter", "end"] {
        d.wait(400);
        d.press(key);
        d.unanswered("typed for a chat");
        assert!(!d.ringed(), "{key}");
    }
    // Awake, on Allow: straight after a Tab, a scroll key or itself, no yes.
    to_allow(&mut d);
    d.press("enter");
    d.unanswered("straight after Tab");
    d.wait(499);
    d.press("enter");
    d.unanswered("straight after Enter");
    d.wait(500);
    d.press("down");
    d.wait(300);
    d.press("enter");
    d.unanswered("straight after a scroll key");
    assert_eq!(d.on_button(), Some(Stop::Allow), "the keyboard is still there");
    // Text and the window's own chords take it away.
    let zoom: &'static str = Box::leak(crate::keys::primary_chord("=").into_boxed_str());
    for key in ["x", "ctrl-enter", "shift-end", "shift-f6", zoom] {
        d.press(key);
        assert!(!d.ringed(), "{key}");
        d.wait(499);
        d.press("tab");
        assert_eq!(d.on_button(), None, "asleep after {key}");
        to_allow(&mut d);
    }
    // Held down, since before or on the button.
    d.wait(500);
    d.key_down("enter", true);
    d.key_up("enter");
    d.unanswered("a key down since before");
    assert_eq!(d.on_button(), None, "and it puts the keyboard to sleep");
    to_allow(&mut d);
    d.wait(500);
    d.key_down("enter", false);
    d.wait(600);
    d.key_down("enter", true);
    d.key_up("enter");
    d.unanswered("a key held on Allow");
    // A platform that tells no repeat from a press.
    d.wait(300);
    d.key_down("enter", false);
    d.wait(600);
    d.key_down("enter", false);
    d.key_up("enter");
    d.unanswered("a key held on Allow, pressed too early");
    // Let go of where it did not go down.
    d.press("shift-tab");
    d.wait(500);
    d.key_down("enter", false);
    d.press("tab");
    d.key_up("enter");
    d.unanswered("a key that went down on Deny");
    d.wait(500);
    d.key_down("enter", false);
    d.key_up("space");
    d.unanswered("another key let go of");
    d.key_up("enter");
    d.unanswered("a key whose press was over");
    // Down on one request, let go of on the next, which sleeps again.
    d.wait(500);
    d.key_down("enter", false);
    d.mailbox.event(event, json!({ "id": "a".repeat(32) }));
    d.mailbox.event(event, short("b"));
    d.settle();
    d.key_up("enter");
    for key in ["tab", "tab", "enter", "end"] {
        d.wait(400);
        d.press(key);
        d.unanswered("a key meant for the request before");
        assert_eq!(d.on_button(), None);
    }
    // And the person's own way still allows.
    to_allow(&mut d);
    d.wait(500);
    d.press("enter");
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "b".repeat(32), "allow": true })]);
}

/// A window that hung is no pause: the keys typed meanwhile come after it, each
/// with the time it went down.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_key_that_waited_for_a_hung_window_came_when_it_was_pressed(cx: &mut TestAppContext) {
    use super::keys::Stop;
    use crate::diagnostics::keys::MESSAGE_AGE;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let late = |d: &mut D<'_>, key: &'static str, ms: u64| {
        d.wait(ms);
        MESSAGE_AGE.set(std::time::Duration::from_millis(ms - 80));
        d.press(key);
        MESSAGE_AGE.set(std::time::Duration::ZERO);
    };
    d.mailbox.event(crate::event::HELPER_APPROVAL, short("a"));
    d.settle();
    late(&mut d, "tab", 580);
    assert_eq!(d.on_button(), None, "typed 80 ms after the request came up");
    d.wait(500);
    d.press("tab");
    d.press("tab");
    assert_eq!(d.on_button(), Some(Stop::Allow));
    late(&mut d, "enter", 580);
    d.unanswered("typed 80 ms after Tab");
    // That one went down 500 ms ago.
    d.press("enter");
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "a".repeat(32), "allow": true })]);
}

/// The half second starts when the dialog is first drawn, not when it is made.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_request_drawn_late_sleeps_from_then(cx: &mut TestAppContext) {
    use super::keys::Stop;
    let mut d = open(cx);
    let layer = d.view.read_with(d.cx, |v, _| v.dialogs.clone());
    let made = layer.update(d.cx, |l, cx| {
        l.approvals.push_back(super::approval::example("", crate::host::Attachment::capture(&l.models.host)));
        l.next_approval(cx).expect("a request")
    });
    d.wait(900);
    d.cx.update(|window, cx| layer.update(cx, |l, cx| l.show(made, window, cx)));
    d.settle();
    d.wait(400);
    d.press("tab");
    assert_eq!(d.on_button(), None, "400 ms after it was seen");
    d.wait(400);
    d.cx.update(|window, _| window.refresh());
    d.wait(100);
    d.press("tab");
    assert_eq!(d.on_button(), Some(Stop::Deny), "drawing it again starts nothing anew");
}

/// Where the mouse was used or the window left, no ring stays on a button that
/// no key presses.
#[gpui::test]
#[cfg(debug_assertions)]
fn the_ring_goes_with_the_keyboard(cx: &mut TestAppContext) {
    use super::keys::Stop;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    d.cx.update(|window, _| window.activate_window());
    d.mailbox.event(crate::event::HELPER_APPROVAL, short("a"));
    d.settle();
    let to_allow = |d: &mut D<'_>| {
        d.wait(500);
        d.press("tab");
        d.press("tab");
        assert_eq!(d.on_button(), Some(Stop::Allow));
        assert!(d.ringed());
        d.wait(500);
    };
    let words = d.cx.debug_bounds("helper-approval").unwrap().origin + gpui::point(gpui::px(60.), gpui::px(60.));
    // A click on the text, and one begun on the button and let go of outside.
    for from in [words, d.cx.debug_bounds("approval-allow").unwrap().center()] {
        to_allow(&mut d);
        d.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        d.cx.simulate_mouse_move(words, Some(MouseButton::Left), Modifiers::none());
        d.cx.simulate_mouse_up(words, MouseButton::Left, Modifiers::none());
        d.settle();
        assert!(!d.ringed());
        d.press("space");
        d.unanswered("after a click");
        assert!(!d.ringed());
    }
    to_allow(&mut d);
    d.key_down("enter", false);
    d.cx.deactivate_window();
    d.settle();
    assert!(!d.ringed());
    d.key_up("enter");
    d.cx.update(|window, _| window.activate_window());
    d.settle();
    assert!(!d.ringed());
    d.wait(400);
    d.press("tab");
    assert_eq!(d.on_button(), None, "asleep again as it comes back");
    d.unanswered("let go of once the window was left");
    // The mouse still answers.
    d.click("approval-allow");
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER).len(), 1);
}

/// A chat's changes are one question: read to the end, one click for all, and
/// taken from This PC's core alone.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_chats_changes_to_the_settings_are_allowed_as_one_list(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    d.cx.simulate_resize(gpui::size(gpui::px(683.), gpui::px(400.)));
    let guest = attached_guest(&mut d);
    let event = crate::event::HELPER_APPROVAL;
    d.mailbox.scoped_event(guest.binding(), event, super::approval::settings_sample(), 1024, || true);
    d.settle();
    assert_eq!(d.name(), None, "no environment asks about This PC's settings");
    d.mailbox.event(event, super::approval::settings_sample());
    d.settle();
    let notices = d.host.desktop.notices.lock().unwrap().clone();
    assert!(format!("{notices:?}").contains("A chat wants to change Luna's settings"), "{notices:?}");
    d.arm_approval();
    d.click("approval-allow");
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty(), "the last change is out of sight");
    assert!(d.drawn("approval-more"), "and the dialog says to scroll to it");
    let Some(Dialog::HelperApproval(view)) = d.dialog() else { panic!("the request is up") };
    let scroll = view.read_with(d.cx, |v, cx| v.keys.read(cx).scroll.clone());
    view.update(d.cx, |_, cx| {
        scroll.scroll_to_bottom();
        cx.notify();
    });
    d.settle();
    view.update(d.cx, |_, cx| cx.notify());
    d.settle();
    d.click("approval-allow");
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "e".repeat(32), "allow": true })]);
}

/// A list withdrawn as it was being read, and another in its place at once: a
/// click meant for the first does not allow the second.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_list_in_place_of_one_that_was_being_read_opens_its_allow_later(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let event = crate::event::HELPER_APPROVAL;
    let list = |id: &str| {
        let mut ask = super::approval::settings_sample();
        ask["id"] = json!(id.repeat(32));
        ask["question"]["changes"].as_array_mut().unwrap().truncate(1);
        ask
    };
    d.mailbox.event(event, list("a"));
    d.settle();
    d.arm_approval();
    assert!(!d.drawn("approval-after"));
    d.mailbox.event(event, json!({ "id": "a".repeat(32) }));
    d.mailbox.event(event, list("b"));
    d.settle();
    assert!(d.name() == Some("helper-approval") && d.drawn("approval-after"));
    d.arm_approval();
    d.click("approval-allow");
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty(), "too soon for it");
    d.cx.executor().advance_clock(super::approval::ARM_AFTER);
    d.settle();
    d.click("approval-allow");
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "b".repeat(32), "allow": true })]);
}

/// A yes covers the skill it names: a long name goes on over more lines, and
/// none of it past the dialog's edge.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_long_name_in_a_request_about_settings_is_there_whole(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |_| {});
    let mut ask = super::approval::settings_sample();
    d.mailbox.event(crate::event::HELPER_APPROVAL, ask.clone());
    d.settle();
    let short = d.cx.debug_bounds("approval-item").expect("the skill's name");
    d.mailbox.event(crate::event::HELPER_APPROVAL, json!({ "id": "e".repeat(32) }));
    d.settle();
    ask["id"] = json!("f".repeat(32));
    ask["question"]["changes"][0]["item"] = json!("release-notes-".repeat(18));
    d.mailbox.event(crate::event::HELPER_APPROVAL, ask);
    d.settle();
    let long = d.cx.debug_bounds("approval-item").expect("the skill's name");
    let dialog = d.cx.debug_bounds("helper-approval").expect("the dialog");
    assert!(long.size.height > short.size.height * 2., "{long:?} beside {short:?}");
    assert!(long.left() > dialog.left() && long.right() < dialog.right(), "{long:?} in {dialog:?}");
}

/// Who asks and where stand below the request, and need not be read for it: at
/// the smallest screen a short one is allowed as it opens.
#[gpui::test]
#[cfg(debug_assertions)]
fn a_short_request_is_allowed_unscrolled_on_a_small_screen(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    d.cx.simulate_resize(gpui::size(gpui::px(683.), gpui::px(400.)));
    for spawn in [false, true] {
        d.mailbox.event(crate::event::HELPER_APPROVAL, super::approval::sample(spawn));
        d.settle();
        let Some(Dialog::HelperApproval(view)) = d.dialog() else { panic!("the request is up") };
        let scroll = view.read_with(d.cx, |v, cx| v.keys.read(cx).scroll.clone());
        assert!(f32::from(scroll.max_offset().y) > 0., "the lines about it do not fit");
        d.arm_approval();
        d.click("approval-allow");
        assert_eq!(d.name(), None, "spawn {spawn}");
    }
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER).len(), 2);
}

#[gpui::test]
#[cfg(debug_assertions)]
fn a_helpers_request_goes_with_its_core_and_its_link(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.reconnect(1));
    let event = crate::event::HELPER_APPROVAL;
    let over = json!({ "id": "e".repeat(32) });
    d.mailbox.event(event, super::approval::sample(false));
    d.settle();
    assert_eq!(d.name(), Some("helper-approval"));
    d.mailbox.event(event, over.clone());
    d.settle();
    assert_eq!(d.name(), None, "answered in another window, or out of time");
    // One that waited behind another dialog goes unseen.
    d.new_chat();
    d.mailbox.event(event, super::approval::sample(false));
    d.settle();
    d.mailbox.event(event, over);
    d.settle();
    d.escape();
    assert_eq!(d.name(), None);
    // A link replaced takes no answer.
    d.mailbox.event(event, super::approval::sample(false));
    d.settle();
    d.arm_approval();
    d.host.reconnect(2);
    d.click("approval-allow");
    d.escape();
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty());
}

#[gpui::test]
#[cfg(debug_assertions)]
fn a_guests_helper_request_is_answered_to_that_guest(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("a".repeat(32)).unwrap());
    guest.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null);
    d.mailbox.attachment(1, "work".into(), guest.clone());
    d.settle();
    let event = crate::event::HELPER_APPROVAL;
    let sample = super::approval::sample(true);
    assert!(crate::guest_wire::valid_event(event, &sample, 16384));
    d.mailbox.scoped_event(guest.binding(), event, sample, 1024, || true);
    d.settle();
    d.arm_approval();
    d.click("approval-allow");
    assert_eq!(guest.calls_of(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "e".repeat(32), "allow": true })]);
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty(), "This PC's core heard nothing of it");
}

/// Two cores may give their requests the same id.
#[gpui::test]
#[cfg(debug_assertions)]
fn requests_of_one_id_are_answered_each_to_its_own_core_after_a_change_of_focus(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open_as(cx, |host| host.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null));
    let guest = attached_guest(&mut d);
    guest.answer(cmd::HELPER_APPROVAL_ANSWER, Value::Null);
    let event = crate::event::HELPER_APPROVAL;
    d.mailbox.scoped_event(guest.binding(), event, super::approval::sample(false), 1024, || true);
    d.settle();
    d.mailbox.event(event, super::approval::sample(false));
    d.settle();
    d.arm_approval();
    d.click("approval-allow");
    assert_eq!(guest.calls_of(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "e".repeat(32), "allow": true })]);
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty());
    assert_eq!(d.name(), Some("helper-approval"), "this PC's is up next");
    let models = d.cx.update(|_, cx| crate::target_models(&guest.binding().target, cx).unwrap());
    d.cx.update(|window, cx| crate::focus_target(models, None, window, cx));
    d.settle();
    d.escape();
    assert_eq!(guest.calls_of(cmd::HELPER_APPROVAL_ANSWER).len(), 1);
    assert_eq!(d.calls(cmd::HELPER_APPROVAL_ANSWER), vec![json!({ "id": "e".repeat(32), "allow": false })]);
}

#[gpui::test]
#[cfg(debug_assertions)]
fn a_queued_request_does_not_take_the_link_at_display_time(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.reconnect(1));
    d.new_chat();
    d.mailbox.event(crate::event::HELPER_APPROVAL, super::approval::sample(false));
    d.settle();
    assert!(d.drawn("approval-show"));
    d.host.reconnect(2);
    d.escape();
    assert_eq!(d.name(), None);
    assert!(d.calls(cmd::HELPER_APPROVAL_ANSWER).is_empty());
}

#[gpui::test]
#[cfg(debug_assertions)]
fn changing_boards_keeps_open_dialogs_and_reserves_requests_per_target(cx: &mut TestAppContext) {
    use crate::Host;
    let mut d = open(cx);
    d.new_chat();
    let guest = attached_guest(&mut d);
    let event = crate::event::HELPER_APPROVAL;
    let most = super::approval::PER_TARGET;
    for n in 0..=most {
        let mut ask = super::approval::sample(false);
        ask["id"] = json!(format!("{n:032x}"));
        d.mailbox.scoped_event(guest.binding(), event, ask, 64, || true);
    }
    d.mailbox.event(event, super::approval::sample(false));
    d.settle();
    let models = d.cx.update(|_, cx| crate::target_models(&guest.binding().target, cx).unwrap());
    d.cx.update(|window, cx| crate::focus_target(models, None, window, cx));
    d.settle();
    assert_eq!(d.name(), Some("new-chat"));
    assert_eq!(d.view.read_with(d.cx, |v, cx| v.dialogs.read(cx).approvals.len()), most + 1, "the guest's full share, and this PC's");
    d.escape();
    assert_eq!(d.name(), Some("helper-approval"));
}

#[cfg(debug_assertions)]
fn attached_guest(d: &mut D<'_>) -> Arc<FakeHost> {
    let guest = FakeHost::new();
    guest.session_paths_as(crate::SessionPaths::GuestLinux(1));
    *guest.target.lock().unwrap() = crate::identity::Target::Docker(crate::identity::EnvironmentId::try_from("a".repeat(32)).unwrap());
    d.mailbox.attachment(1, "work".into(), guest.clone());
    d.settle();
    guest
}

#[gpui::test]
#[cfg(debug_assertions)]
fn held_requests_expire_and_cannot_follow_a_reconnect(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.reconnect(1));
    let event = crate::event::DOCKER_HELD;
    d.mailbox.event(event, super::held::sample());
    d.settle();
    d.mailbox.event(event, serde_json::json!({"id":"c".repeat(32)}));
    d.settle();
    assert_eq!(d.name(), None);
    d.mailbox.event(event, super::held::sample());
    d.settle();
    d.arm_approval();
    d.host.reconnect(2);
    d.click("held-allow");
    assert!(d.calls(cmd::HELD_ANSWER).is_empty());
}

#[gpui::test]
#[cfg(debug_assertions)]
fn host_read_remember_uses_the_held_id_and_host_connection(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELD_ANSWER, Value::Null));
    d.mailbox.event(crate::event::DOCKER_HELD, super::held::sample());
    d.settle();
    d.arm_approval();
    d.click("held-remember");
    assert_eq!(d.name(), None);
    assert_eq!(d.calls(cmd::HELD_ANSWER), vec![json!({"environment":"a".repeat(32),"id":"c".repeat(32),"allow":true,"remember":true})]);

    let mut sample = super::held::sample();
    sample["question"].as_object_mut().unwrap().remove("remember_folders");
    d.mailbox.event(crate::event::DOCKER_HELD, sample);
    d.settle();
    assert!(!d.drawn("held-remember"));
}

#[gpui::test]
#[cfg(debug_assertions)]
fn net_join_dialog_approves_the_held_request_with_no_implicit_folder_grant(cx: &mut TestAppContext) {
    let mut d = open_as(cx, |host| host.answer(cmd::HELD_ANSWER, Value::Null));
    let mut sample = super::held::sample();
    sample["question"]["joins_network"] = json!(true);
    sample["question"]["networks"] = json!([{"id":"d".repeat(64),"name":"dev-dependencies"}]);
    d.mailbox.event(crate::event::DOCKER_HELD, sample);
    d.settle();
    d.arm_approval();
    d.click("held-allow");
    assert_eq!(d.name(), None);
    assert_eq!(d.calls(cmd::HELD_ANSWER), vec![json!({"environment":"a".repeat(32),"id":"c".repeat(32),"allow":true})]);
}
