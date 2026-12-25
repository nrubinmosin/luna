use super::*;
use crate::{
    Host,
    identity::{EnvironmentId, Target},
    models::Models,
};

pub(super) fn add(f: &mut Fixture<'_>, name: &str, hex: char, state: &str) -> (Models, Arc<FakeHost>) {
    let host = FakeHost::new();
    demo::answer_all(&host);
    let id = EnvironmentId::try_from(hex.to_string().repeat(32)).unwrap();
    let target = Target::Docker(id);
    *host.target.lock().unwrap() = target.clone();
    host.session_paths_as(crate::SessionPaths::GuestLinux(1));
    host.reconnect(1);
    host.answer(crate::cmd::CORE_STATE, json!({"state":state,"core":crate::demo::core(),"revision":1}));
    host.answer(crate::cmd::WINDOW_STATE, crate::demo::kept(&crate::demo::chats_state(1, true)));
    host.answer(crate::cmd::SESSIONS_META, json!([]));
    host.answer(crate::cmd::ENSURE_CLAUDE_SESSION, crate::demo::attached("", 1));
    host.answer(crate::cmd::ENSURE_CODEX_SESSION, crate::demo::attached("", 1));
    host.answer(crate::dialogs::cmd::BACKGROUND_HELPERS, json!([]));
    f.mailbox.attachment(1, name.into(), host.clone());
    f.cx.run_until_parked();
    (f.cx.update(|_, cx| crate::target_models(&target, cx).unwrap()), host)
}

/// The panel on the place called `name`, unless a window of its keeps it
/// where it is.
pub(super) fn choose(f: &mut Fixture<'_>, name: &str) -> Entity<AccountsPlace> {
    f.cx.update(|w, cx| assert!(super::super::drive("accounts-target", name, w, cx)));
    f.cx.run_until_parked();
    f.accounts()
}

fn rename_work(f: &mut Fixture<'_>, panel: &Entity<AccountsPlace>) {
    panel.update_in(f.cx, |v, w, cx| v.rename_nth(0, w, cx));
    f.cx.run_until_parked();
    panel.update_in(f.cx, |v, w, cx| v.rename_to("office", w, cx));
    f.cx.run_until_parked();
}

#[gpui::test]
fn this_pc_account_rename_names_guests_without_changing_their_rules(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, work) = add(&mut f, "project", 'b', "up");
    let (_, lab) = add(&mut f, "lab", 'c', "up");
    let (_, stopped) = add(&mut f, "stopped", 'd', "stopped");
    f.accounts();
    let pc = choose(&mut f, "This PC");
    rename_work(&mut f, &pc);
    assert_eq!(f.calls(cmd::RENAME_ACCOUNT).len(), 1);
    for guest in [work, lab, stopped] {
        assert!(guest.calls_of(cmd::LIBRARY_MOVE_FOLDER_RULES).is_empty());
    }
    assert!(f.calls(cmd::LIBRARY_MOVE_FOLDER_RULES).is_empty());
    assert!(f.cx.update(|_, cx| {
        crate::target_models(&Target::ThisPc, cx)
            .unwrap()
            .workspace
            .read(cx)
            .notices()
            .iter()
            .any(|n| n.key == "selectors" && ["project", "lab", "stopped"].iter().all(|name| n.text.contains(name)))
    }));
}

#[gpui::test]
fn accounts_ask_each_place_of_its_own_and_leave_one_that_is_down_alone(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let pc = f.accounts();
    let (_, stopped) = add(&mut f, "staging", 'c', "stopped");
    let (models, guest) = add(&mut f, "work", 'b', "up");
    assert!(pc.read_with(f.cx, |v, cx| v.belongs_to(&crate::target_models(&Target::ThisPc, cx).unwrap())));
    assert_eq!(
        f.cx.update(|_, cx| cx.global::<crate::Targets>().0.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>()),
        ["This PC", "work", "staging"]
    );
    let calls = stopped.calls().len();
    let staging = choose(&mut f, "staging");
    assert!(staging.read_with(f.cx, |v, _| v.accounts.is_none()));
    assert_eq!(stopped.calls().len(), calls);
    let panel = choose(&mut f, "work");
    assert!(panel.read_with(f.cx, |v, _| v.belongs_to(&models) && v.sync.is_some()));
    let work = account_of(&mut f, &panel, 0);
    panel.update(f.cx, |v, cx| {
        v.ask_limits(&work, true, cx);
        v.set_agents_may(&work, false, cx);
        v.set_parent(Provider::Claude, None, cx);
        v.set_sync_on_start(true, cx);
        v.sync_now(Provider::Codex, cx);
        v.set_root("/other".into(), cx);
    });
    f.cx.run_until_parked();
    assert_eq!(guest.calls_of(cmd::ACCOUNT_LIMITS).last().unwrap()["force"], true);
    assert!(!f.host.calls_of(cmd::ACCOUNT_LIMITS).iter().any(|a| a["force"] == true));
    for cmd in [cmd::SET_AGENT_ACCOUNT, cmd::SET_ACCOUNTS_ROOT] {
        assert!(guest.calls_of(cmd).is_empty(), "{cmd}");
    }
    for cmd in [cmd::SETTINGS_SYNC_STATE, cmd::SET_SETTINGS_PARENT, cmd::SET_SETTINGS_SYNC_ON_START, cmd::SYNC_SETTINGS_NOW] {
        assert_eq!(guest.calls_of(cmd).len(), 1, "{cmd}");
    }
    f.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"down","revision":2,"error":"Engine unavailable"}));
    f.cx.run_until_parked();
    assert!(panel.read_with(f.cx, |v, _| v.accounts.is_none()));
    assert_eq!(choose(&mut f, "This PC"), pc);
    assert!(pc.read_with(f.cx, |v, _| v.accounts.is_some()), "the others are as they were");
    assert_eq!(choose(&mut f, "work"), panel);
    assert!(f.host.calls_of(cmd::ENVIRONMENT_START).is_empty());
}

/// Beside a stopped environment stands Start, and beside one in trouble the
/// way to its page.
#[cfg(debug_assertions)]
#[gpui::test]
fn accounts_start_a_stopped_environment_and_lead_to_one_in_trouble(cx: &mut TestAppContext) {
    let id = "b".repeat(32);
    let mut f = open_as(cx, |host| {
        host.answer(
            cmd::ENVIRONMENT_LIST,
            json!({"revision":7,"available":true,"canCreate":true,"environments":[
                {"id":id,"name":"work","fingerprint":"fp","status":"Stopped","containerId":"container","volume":"work-luna"}
            ]}),
        );
        host.defer(cmd::ENVIRONMENT_START);
    });
    let (_, guest) = add(&mut f, "work", 'b', "stopped");
    f.accounts();
    choose(&mut f, "This PC");
    press(&mut f, "accounts-place-1-start");
    assert_eq!(f.calls(cmd::ENVIRONMENT_START).len(), 1);
    assert!(f.cx.debug_bounds("accounts-place-1-start").is_none(), "it is starting");
    assert!(f.host.resolve(cmd::ENVIRONMENT_START, Err("no engine".into())));
    f.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"down","revision":2}));
    f.cx.run_until_parked();
    press(&mut f, "accounts-place-1-open");
    let Some(Open::Environments(panel)) = f.open() else { panic!("its page is not up") };
    assert!(panel.read_with(f.cx, |v, cx| v.said("work", cx)).is_some_and(|(say, _)| say == "work did not start."));
}

/// Turns the wheel, down and then up, to where `selector` shows, and presses it.
#[cfg(debug_assertions)]
fn reach(f: &mut Fixture<'_>, selector: &'static str) {
    for step in [-80.; 60].into_iter().chain([80.; 60]) {
        let at = f.cx.debug_bounds(selector).unwrap_or_else(|| panic!("no {selector} drawn")).center();
        let shown = crate::selector::clips::of(selector).expect("a probe in it");
        if shown.contains(&at) {
            return press(f, selector);
        }
        f.cx.simulate_event(gpui::ScrollEvent {
            position: shown.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(step))),
            ..Default::default()
        });
        f.cx.run_until_parked();
    }
    panic!("{selector} never came into view");
}

/// Each environment's CLIs stand beside this PC's in Settings, and what is
/// pressed there is asked of that environment.
#[cfg(debug_assertions)]
#[gpui::test]
fn settings_check_the_clis_of_the_environment_they_are_listed_for(cx: &mut TestAppContext) {
    let (up, off) = ("b".repeat(32), "c".repeat(32));
    let mut f = open_as(cx, |host| {
        host.answer(
            cmd::ENVIRONMENT_LIST,
            json!({"revision":7,"available":true,"canCreate":true,"environments":[
                {"id":up,"name":"work","fingerprint":"fp","status":"Running","containerId":"container"},
                {"id":off,"name":"staging","fingerprint":"fp","status":"Stopped","containerId":"other"}
            ]}),
        );
    });
    let (_, guest) = add(&mut f, "work", 'b', "up");
    let (_, stopped) = add(&mut f, "staging", 'c', "stopped");
    f.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(2400.)));
    f.settings();
    f.cx.update(|window, cx| assert!(super::super::drive("page", "updates", window, cx)));
    f.cx.run_until_parked();
    let id = |id: String| -> &'static str { Box::leak(id.into_boxed_str()) };
    reach(&mut f, id(format!("settings-cli-check-codex-{up}")));
    assert_eq!(guest.calls_of(cmd::CLI_UPDATE_NOW), [json!({"provider":"codex"})]);
    assert!(f.calls(cmd::CLI_UPDATE_NOW).is_empty());
    assert!(stopped.calls_of(cmd::CLI_VERSIONS).is_empty());
    reach(&mut f, id(format!("settings-cli-codex-{off}-start")));
    assert_eq!(f.calls(cmd::ENVIRONMENT_START).len(), 1);
    reach(&mut f, "settings-open-environments");
    assert!(matches!(f.open(), Some(Open::Environments(_))));
}

#[gpui::test]
fn guest_focus_selects_accounts_but_settings_and_library_always_edit_this_pc(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (models, guest) = add(&mut f, "work", 'b', "up");
    f.cx.update(|window, cx| crate::focus_target(models.clone(), Some("c-parser"), window, cx));
    f.cx.run_until_parked();
    let panel = f.accounts();
    assert!(panel.read_with(f.cx, |v, _| v.belongs_to(&models)));
    let settings = f.settings();
    settings.update(f.cx, |v, cx| v.set_max_helpers(9, cx));
    f.cx.run_until_parked();
    let lib = f.library().read_with(f.cx, |v, _| v.library.clone());
    lib.update(f.cx, |l, cx| l.set_reach(&Entry::Skill("review".into()), vec!["claude/work".into()], cx).detach());
    f.cx.run_until_parked();
    for cmd in [cmd::HELPER_SETTINGS, cmd::SET_MAX_HELPERS, cmd::LIBRARY_OVERVIEW, cmd::LIBRARY_SET_ACCOUNTS] {
        assert!(!f.host.calls_of(cmd).is_empty(), "{cmd}");
        assert!(guest.calls_of(cmd).is_empty(), "{cmd}");
    }
}

#[gpui::test]
fn closing_or_losing_a_login_ends_it_on_its_own_link(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    f.accounts();
    for i in [0, 2] {
        let panel = choose(&mut f, "work");
        panel.update_in(f.cx, |v, w, cx| v.sign_in_nth(i, w, cx));
        f.cx.run_until_parked();
        assert!(panel.read_with(f.cx, |v, _| v.login().is_some()));
        if i == 0 {
            assert_eq!(choose(&mut f, "This PC"), panel, "the sign-in is over the panel");
            assert!(!panel.update_in(f.cx, |v, window, cx| v.may_close(window, cx)));
            f.cx.run_until_parked();
        } else {
            guest.disconnect();
            f.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"down","revision":2}));
            f.cx.run_until_parked();
        }
        assert!(panel.read_with(f.cx, |v, _| v.login().is_none()));
    }
    // Closing can send a kill. The dropped reader cannot. The guest
    // core owns cancellation on EOF, never the replacement reader.
    assert_eq!(guest.calls_of(crate::cmd::KILL_SESSION), [json!({"id":"login:claude:work"})]);
    assert!(f.calls(crate::cmd::KILL_SESSION).is_empty());
}

#[gpui::test]
fn a_guests_editor_and_delete_ask_the_guest_alone(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    demo::account_editor(&guest, "accounts-editor-json");
    f.accounts();
    let panel = choose(&mut f, "work");
    panel.update_in(f.cx, |v, w, cx| v.edit_nth(0, w, cx));
    f.cx.run_until_parked();
    assert_eq!(guest.calls_of(cmd::READ_ACCOUNT_CONFIG).len(), 1);
    assert!(f.calls(cmd::READ_ACCOUNT_CONFIG).is_empty());
    f.escape();
    panel.update(f.cx, |v, cx| v.ask_delete(0, cx));
    f.cx.run_until_parked();
    assert!(panel.read_with(f.cx, |v, _| v.asking_delete().is_some()));
    assert_eq!(choose(&mut f, "This PC"), panel, "its question is over the panel");
    panel.update(f.cx, |v, cx| v.answer_yes(cx));
    f.cx.run_until_parked();
    assert_eq!(guest.calls_of(cmd::DELETE_ACCOUNT_CHECKED).len(), 1);
    assert!(f.calls(cmd::DELETE_ACCOUNT_CHECKED).is_empty());
}

#[gpui::test]
fn accounts_rename_asks_only_for_shared_names_and_keeps_or_moves_them(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    f.accounts();
    let panel = choose(&mut f, "This PC");
    rename_work(&mut f, &panel);
    assert!(panel.read_with(f.cx, |v, _| v.rules_question().is_none()));
    assert_eq!(f.calls(cmd::RENAME_ACCOUNT).len(), 1);
    f.host.answer(cmd::ACCOUNT_SELECTORS, json!({"revision":"revision","from":["agent block"],"to":[]}));
    rename_work(&mut f, &panel);
    assert!(panel.read_with(f.cx, |v, _| v.rules_question().unwrap().contains("This PC, work")));
    panel.update(f.cx, |v, cx| v.decide_rules(false, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::RENAME_ACCOUNT)[1]["selectors"], json!({"revision":"revision","moveShared":false}));
    let panel = choose(&mut f, "work");
    for moving in [false, true] {
        rename_work(&mut f, &panel);
        assert!(panel.read_with(f.cx, |v, _| v.rules_question().unwrap().contains("This PC, work")));
        panel.update(f.cx, |v, cx| v.decide_rules(moving, cx));
        f.cx.run_until_parked();
        assert_eq!(f.calls(cmd::MOVE_ACCOUNT_SELECTORS).len(), usize::from(moving));
    }
    assert_eq!(guest.calls_of(cmd::RENAME_ACCOUNT).len(), 2);
    assert!(guest.calls_of(cmd::RENAME_ACCOUNT).iter().all(|args| args.get("selectors").is_none()));
    assert!(guest.calls_of(cmd::ACCOUNT_SELECTORS).is_empty());
    assert!(guest.calls_of(cmd::MOVE_ACCOUNT_SELECTORS).is_empty());
    assert_eq!(f.calls(cmd::MOVE_ACCOUNT_SELECTORS), [json!({"provider":"claude","name":"work","to":"office","revision":"revision"})]);
}

#[gpui::test]
fn a_selector_answer_cannot_follow_either_link_to_a_replacement(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    f.host.answer(cmd::ACCOUNT_SELECTORS, json!({"revision":"revision","from":["agent block"],"to":[]}));
    f.accounts();
    let panel = choose(&mut f, "work");
    for host in [f.host.clone(), guest.clone()] {
        rename_work(&mut f, &panel);
        assert!(panel.read_with(f.cx, |v, _| v.rules_question().is_some()));
        host.reconnect(3);
        panel.update(f.cx, |v, cx| v.decide_rules(true, cx));
        f.cx.run_until_parked();
    }
    assert!(guest.calls_of(cmd::RENAME_ACCOUNT).is_empty());
    assert!(f.calls(cmd::MOVE_ACCOUNT_SELECTORS).is_empty());
}

#[gpui::test]
fn failed_shared_move_still_follows_the_guest_folder_and_warns_after_panel_close(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (guest_models, guest) = add(&mut f, "work", 'b', "up");
    f.host.answer(cmd::ACCOUNT_SELECTORS, json!({"revision":"revision","from":["agent block"],"to":[]}));
    guest.defer(cmd::RENAME_ACCOUNT);
    f.accounts();
    let panel = choose(&mut f, "work");
    rename_work(&mut f, &panel);
    panel.update(f.cx, |v, cx| v.decide_rules(true, cx));
    f.cx.run_until_parked();
    f.escape();
    f.host.reconnect(3);
    assert!(guest.resolve(cmd::RENAME_ACCOUNT, Ok(json!({"name":"untrusted"}))));
    f.cx.run_until_parked();
    assert!(f.calls(cmd::MOVE_ACCOUNT_SELECTORS).is_empty());
    assert!(guest_models.workspace.read_with(f.cx, |w, _| !w.chats_on(Provider::Claude.into(), "office").is_empty()
        && w.notices().iter().any(|n| n.key == "selectors")));
}

#[gpui::test]
fn destination_rules_name_existing_accounts_and_unchecked_registrations(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "other", 'b', "up");
    let (_, busy) = add(&mut f, "busy", 'd', "up");
    guest.answer(cmd::LIST_ACCOUNTS, json!([{"provider":"claude","name":"office","path":"/office"}]));
    f.host.answer(
        cmd::ENVIRONMENT_LIST,
        json!({"pendingMaintenance":["d".repeat(32)],"environments":[
            {"id":"c".repeat(32),"name":"old","status":"Archived"},
            {"id":"d".repeat(32),"name":"busy","status":"Running"}
        ]}),
    );
    f.host.answer(cmd::ACCOUNT_SELECTORS, json!({"revision":"r","from":[],"to":["agent block","skill review"]}));
    f.accounts();
    let panel = choose(&mut f, "This PC");
    let calls = busy.calls_of(cmd::LIST_ACCOUNTS).len();
    rename_work(&mut f, &panel);
    let text = panel.read_with(f.cx, |v, _| v.rules_question().unwrap().to_owned());
    assert!(text.contains("claude/office is on other.") && text.contains("kept from helpers, skill review"), "{text}");
    assert!(text.contains("Could not check: old (Archived), busy"), "{text}");
    assert_eq!(busy.calls_of(cmd::LIST_ACCOUNTS).len(), calls);
    panel.update(f.cx, |v, cx| v.decide_rules(false, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::RENAME_ACCOUNT)[0]["selectors"], json!({"revision":"r","moveShared":false}));
}

#[gpui::test]
fn a_changed_rule_refuses_the_guest_rename_before_the_folder_moves(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    f.host.answer(cmd::ACCOUNT_SELECTORS, json!({"revision":"old","from":["agent block"],"to":[]}));
    f.accounts();
    let panel = choose(&mut f, "work");
    rename_work(&mut f, &panel);
    assert!(panel.read_with(f.cx, |v, _| v.rules_question().unwrap().contains("By that name: kept from helpers.")));
    f.host.answer(cmd::ACCOUNT_SELECTORS, json!({"revision":"new","from":[],"to":["skill review"]}));
    panel.update(f.cx, |v, cx| v.decide_rules(true, cx));
    f.cx.run_until_parked();
    assert!(guest.calls_of(cmd::RENAME_ACCOUNT).is_empty());
    assert!(panel.read_with(f.cx, |v, _| v.error.as_ref().unwrap().contains("changed")));
}

#[gpui::test]
fn only_an_uncertain_guest_rename_leaves_a_notice_after_reconnect(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (models, guest) = add(&mut f, "work", 'b', "up");
    f.accounts();
    let panel = choose(&mut f, "work");
    guest.answer(cmd::RENAME_ACCOUNT, json!({"refused":"in use"}));
    rename_work(&mut f, &panel);
    assert!(panel.read_with(f.cx, |v, _| v.error.as_deref() == Some("in use")));
    assert!(!models.workspace.read_with(f.cx, |w, _| w.notices().iter().any(|n| n.key == "selectors")));
    guest.defer(cmd::RENAME_ACCOUNT);
    rename_work(&mut f, &panel);
    guest.reconnect(3);
    f.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"down","revision":3}));
    f.cx.run_until_parked();
    assert!(guest.resolve(cmd::RENAME_ACCOUNT, Ok(json!({"name":"office"}))));
    f.cx.run_until_parked();
    assert!(models.workspace.read_with(f.cx, |w, _| {
        w.notices()
            .iter()
            .any(|n| n.key == "selectors" && n.text.contains("may have been renamed") && n.text.contains("chats and shared rules"))
    }));
}

#[gpui::test]
fn a_shared_agent_block_without_a_local_folder_can_be_cleared_on_this_pc(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    f.host.answer(cmd::AGENT_BLOCKED_ACCOUNTS, json!(["claude/work", "codex/only-there"]));
    f.accounts();
    choose(&mut f, "This PC");
    let panel = f.accounts_panel();
    assert_eq!(panel.read_with(f.cx, |v, cx| v.closed(cx)), [(Provider::Codex, "only-there".to_string())]);
    f.host.answer(cmd::SET_AGENT_ACCOUNT, json!(["claude/work"]));
    let native = f.accounts();
    native.update(f.cx, |v, cx| v.set_access(Provider::Codex, "only-there", true, cx));
    f.cx.run_until_parked();
    assert!(panel.read_with(f.cx, |v, cx| v.closed(cx).is_empty()));
    assert_eq!(f.calls(cmd::SET_AGENT_ACCOUNT), [json!({"provider":"codex","name":"only-there","allowed":true})]);
    assert!(guest.calls_of(cmd::SET_AGENT_ACCOUNT).is_empty());
}
