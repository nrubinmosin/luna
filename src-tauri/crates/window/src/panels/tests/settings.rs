//! Settings, clicked through as a person does: what each control sends, and
//! what a page says when something could not be read or done.

use super::*;
use crate::status::{Popover, cmd as status_cmd, event as status_event};

fn hit(f: &mut Fixture<'_>, id: &str) {
    press(f, Box::leak(id.to_owned().into_boxed_str()));
}

fn drawn(f: &mut Fixture<'_>, id: &'static str) -> bool {
    f.cx.debug_bounds(id).is_some()
}

/// Settings on `page`, in a window with room for all of it.
fn on(f: &mut Fixture<'_>, page: Page) -> Entity<SettingsPanel> {
    f.cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(1300.)));
    let s = f.settings();
    hit(f, &format!("settings-page-{}", page.key()));
    s
}

fn tell(f: &mut Fixture<'_>, event: &str, payload: Value) {
    assert!(f.mailbox.event(event, payload));
    f.cx.run_until_parked();
}

fn power_is_known(f: &mut Fixture<'_>) {
    tell(f, status_event::POWER_STATE, json!({ "keepAwake": true, "holding": false }));
}

const BOX: char = 'b';

/// One environment, `dev-box`, that runs and is connected.
fn with_environment(cx: &mut TestAppContext) -> (Fixture<'_>, Arc<FakeHost>, String) {
    let id = BOX.to_string().repeat(32);
    let row = json!({ "id": id, "name": "dev-box", "status": "Running", "containerId": "c", "volume": "dev-box-luna", "fingerprint": "f" });
    let mut f = open_as(cx, |host| {
        host.answer(cmd::ENVIRONMENT_LIST, json!({ "revision": 1, "available": true, "canCreate": true, "environments": [row] }));
    });
    let (_, guest) = accounts_targets::add(&mut f, "dev-box", BOX, "up");
    (f, guest, id)
}

#[gpui::test]
fn every_switch_and_choice_of_settings_sends_its_own_command(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::HELPER_SETTINGS, json!({ "maxHelpers": 12, "min": 1, "max": 64, "delegateAutoCompactTokens": 400_000 }));
        host.answer(cmd::GET_ACCOUNTS_ROOT, json!({ "path": r"D:\accounts", "isDefault": false }));
        let mut library = demo::overview();
        library["isDefault"] = json!(false);
        host.answer(cmd::LIBRARY_OVERVIEW, library);
    });
    let s = on(&mut f, Page::Window);
    let last_prefs = |f: &Fixture<'_>| f.host.sends_of(cmd::SET_WINDOW_PREFS).last().map(|sent| sent["prefs"].clone()).unwrap();
    let scale = |f: &mut Fixture<'_>| s.read_with(f.cx, |v, cx| v.models.workspace.read(cx).state.ui_scale);
    let start = scale(&mut f);
    hit(&mut f, "settings-ui-scale-inc");
    assert!(scale(&mut f) > start);
    hit(&mut f, "settings-ui-scale-reset");
    hit(&mut f, "settings-ui-scale-dec");
    assert!(scale(&mut f) < start);
    hit(&mut f, "settings-ui-scale-reset");
    assert_eq!(scale(&mut f), start);
    let as_it_starts = json!({ "sound": true, "newChat": { "worktree": true, "tools": false }, "gsyncAsk": true, "editor": "" });
    let mut kept = as_it_starts.clone();
    hit(&mut f, "settings-sound");
    kept["sound"] = json!(false);
    assert_eq!(last_prefs(&f), kept);

    hit(&mut f, "settings-page-chats");
    hit(&mut f, "settings-new-worktree");
    kept["newChat"]["worktree"] = json!(false);
    assert_eq!(last_prefs(&f), kept);
    hit(&mut f, "settings-new-tools");
    kept["newChat"]["tools"] = json!(true);
    assert_eq!(last_prefs(&f), kept);
    for (i, value) in [(1, "on"), (2, "account"), (0, "off")] {
        hit(&mut f, &format!("settings-copy-on-select-{i}"));
        assert_eq!(f.calls(cmd::SET_COPY_ON_SELECT).last(), Some(&json!({ "value": value })));
    }
    let texts = json!(["AWAITING OPERATOR", "QUESTIONS:"]);
    hit(&mut f, "settings-waiting");
    hit(&mut f, "settings-waiting-save");
    assert_eq!(f.calls(cmd::SET_WAITING_TEXTS), [json!({ "value": { "on": false, "texts": texts } })], "nothing typed, nothing to save");
    f.cx.update(|window, cx| s.update(cx, |v, cx| v.type_waiting("NEEDS INPUT, QUESTIONS:", window, cx)));
    f.cx.run_until_parked();
    hit(&mut f, "settings-waiting-save");
    let typed = json!({ "value": { "on": false, "texts": ["NEEDS INPUT", "QUESTIONS:"] } });
    assert_eq!(f.calls(cmd::SET_WAITING_TEXTS).last(), Some(&typed));

    hit(&mut f, "settings-page-helpers");
    hit(&mut f, "settings-helpers-inc");
    assert_eq!(f.calls(cmd::SET_MAX_HELPERS), [json!({ "n": 13 })]);
    f.host.answer(cmd::SET_MAX_HELPERS, json!({ "maxHelpers": 12, "min": 1, "max": 64, "delegateAutoCompactTokens": 400_000 }));
    hit(&mut f, "settings-helpers-dec");
    assert_eq!(f.calls(cmd::SET_MAX_HELPERS).last(), Some(&json!({ "n": 31 })), "one less than the core answered");
    hit(&mut f, "settings-delegate-compact-step-inc");
    hit(&mut f, "settings-delegate-compact-step-dec");
    hit(&mut f, "settings-delegate-compact-0");
    let sizes = f.calls(cmd::SET_DELEGATE_AUTO_COMPACT_TOKENS);
    assert_eq!(sizes, [json!({ "tokens": 450_000 }), json!({ "tokens": 400_000 }), json!({ "tokens": 0 })]);

    hit(&mut f, "settings-page-trust");
    hit(&mut f, "settings-trust-codex-hooks");
    assert_eq!(f.calls(cmd::SET_TRUST_CODEX_HOOKS), [json!({ "on": false })]);
    hit(&mut f, "settings-trusted-remove-0");
    *f.host.desktop.picked.lock().unwrap() = Some(r"D:\work".into());
    hit(&mut f, "settings-trusted-add");
    let roots = f.calls(cmd::EDIT_CODEX_TRUSTED_ROOT);
    assert_eq!(roots, [json!({ "root": r"E:\Projects", "add": false }), json!({ "root": r"D:\work", "add": true })]);

    hit(&mut f, "settings-page-pc");
    power_is_known(&mut f);
    f.host.answer(status_cmd::SET_KEEP_AWAKE, json!({ "keepAwake": false }));
    hit(&mut f, "settings-keep-awake");
    assert_eq!(f.calls(status_cmd::SET_KEEP_AWAKE), [json!({ "on": false })]);
    hit(&mut f, "settings-accounts-root-change");
    hit(&mut f, "settings-ask-yes");
    hit(&mut f, "settings-accounts-root-own");
    hit(&mut f, "settings-ask-yes");
    assert_eq!(f.calls(cmd::SET_ACCOUNTS_ROOT), [json!({ "path": r"D:\work" }), json!({ "path": "" })]);
    f.host.fail(cmd::LIBRARY_SET_SOURCE, Some("not now"));
    hit(&mut f, "settings-library-change");
    hit(&mut f, "settings-library-own");
    assert_eq!(f.calls(cmd::LIBRARY_SET_SOURCE), [json!({ "path": r"D:\work" }), json!({ "path": "" })]);
}

#[gpui::test]
fn every_button_of_updates_asks_for_its_own_cli_and_place(cx: &mut TestAppContext) {
    let (mut f, guest, id) = with_environment(cx);
    let s = on(&mut f, Page::Updates);
    let updates = |host: &FakeHost| host.calls_of(cmd::CLI_UPDATE_NOW);
    hit(&mut f, "settings-cli-check-codex");
    assert_eq!((updates(&f.host), updates(&guest)), (vec![json!({ "provider": "codex" })], vec![]));
    hit(&mut f, &format!("settings-cli-check-claude-{id}"));
    assert_eq!((updates(&f.host).len(), updates(&guest)), (1, vec![json!({ "provider": "claude" })]));

    let checks = f.host.calls_of(crate::desktop::cmd::UPDATE_CHECK).len();
    assert!(drawn(&mut f, "settings-check-all-says"), "that it installs is said beside it");
    hit(&mut f, "settings-check-all");
    assert_eq!(f.host.calls_of(crate::desktop::cmd::UPDATE_CHECK).len(), checks + 1);
    assert_eq!((updates(&f.host).len(), updates(&guest).len()), (3, 3));

    hit(&mut f, "settings-cli-rollback-codex");
    assert_eq!(asked(&mut f, &s), None, "one that is refused takes no click");
    hit(&mut f, &format!("settings-cli-rollback-claude-{id}"));
    let (_, body) = asked(&mut f, &s).unwrap();
    assert!(body.starts_with("On dev-box. Sessions already running keep the version they run;"), "{body}");
    hit(&mut f, "settings-ask-yes");
    assert_eq!(guest.calls_of(cmd::CLI_ROLL_BACK), [json!({ "provider": "claude", "from": "2.1.330" })]);
    assert!(f.calls(cmd::CLI_ROLL_BACK).is_empty());

    hit(&mut f, "settings-update-install");
    assert!(f.open().is_none(), "the bar's confirmation is not under the panel");
    let this_pc = f.cx.update(|_, cx| crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap());
    assert_eq!(this_pc.status.read_with(f.cx, |v, _| v.popover()), Some(Popover::Update));
}

#[gpui::test]
fn the_ways_out_of_settings_lead_where_they_say(cx: &mut TestAppContext) {
    let (mut f, ..) = with_environment(cx);
    for (page, link, to) in
        [(Page::Helpers, "settings-open-accounts", Panel::Accounts), (Page::Updates, "settings-open-environments", Panel::Environments)]
    {
        on(&mut f, page);
        hit(&mut f, link);
        assert_eq!(f.open().map(|open| open.panel()), Some(to), "{link}");
    }
}

/// The core sweeps the version it went back from and keeps its mark alone.
#[gpui::test]
fn a_version_gone_back_from_is_told_by_its_mark(cx: &mut TestAppContext) {
    let mut f = open_as(cx, demo::troubled_clis);
    let s = on(&mut f, Page::Updates);
    let say = |f: &mut Fixture<'_>| s.read_with(f.cx, |v, cx| v.updates_say(cx));
    assert!(say(&mut f).contains("**Claude Code 2.1.330** did not work on This PC, so Luna went back to 2.1.328."));
    assert!(drawn(&mut f, "settings-claude-skipped-2.1.330"));
    assert!(!drawn(&mut f, "settings-cli-rollback-claude"), "nothing is kept to go back to");

    // One the person went back from asks for nothing, and is still named.
    f.host.respond(cmd::CLI_VERSIONS, |_| {
        json!({ "versions": [{ "dir": "2.1.328", "version": "2.1.328", "current": true }], "bad": { "2.1.330": "rolled back by hand" } })
    });
    tell(&mut f, super::super::event::CLI_CANARY, json!({ "provider": "claude", "version": "2.1.330" }));
    assert!(!say(&mut f).contains("did not work"), "{}", say(&mut f));
    assert!(drawn(&mut f, "settings-claude-skipped-2.1.330"));
}

#[gpui::test]
fn try_again_reads_again_what_an_environment_did_not_answer(cx: &mut TestAppContext) {
    let (mut f, guest, id) = with_environment(cx);
    guest.fail(cmd::CLI_STATUS, Some("no answer in time"));
    let s = on(&mut f, Page::Updates);
    assert!(drawn(&mut f, "settings-unread"));
    let status = |f: &mut Fixture<'_>| s.read_with(f.cx, |v, _| v.guest_clis[&id].clis[0].status.clone());
    assert_eq!(status(&mut f), None);
    let asked = guest.calls_of(cmd::CLI_STATUS).len();
    hit(&mut f, "settings-read-again");
    assert_eq!(guest.calls_of(cmd::CLI_STATUS).len(), asked + 2, "of both CLIs");
    assert!(drawn(&mut f, "settings-unread"), "it still does not answer");
    guest.fail(cmd::CLI_STATUS, None);
    hit(&mut f, "settings-read-again");
    assert!(!drawn(&mut f, "settings-unread"));
    assert!(status(&mut f).is_some());
}

/// The window's own preferences are on two pages, and each says why they are
/// not there.
#[gpui::test]
fn preferences_that_were_not_read_are_said_wherever_they_show(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.fail(cmd::WINDOW_PREFS, Some("window.json is in use")));
    let s = on(&mut f, Page::Window);
    assert!(drawn(&mut f, "settings-unread"));
    hit(&mut f, "settings-page-chats");
    assert!(drawn(&mut f, "settings-unread"));
    assert_eq!(s.read_with(f.cx, |v, _| v.prefs_not_known()), "Luna could not read it.");
    f.host.fail(cmd::WINDOW_PREFS, None);
    hit(&mut f, "settings-read-again");
    assert!(!drawn(&mut f, "settings-unread"));
    hit(&mut f, "settings-new-tools");
    assert_eq!(f.host.sends_of(cmd::SET_WINDOW_PREFS).len(), 1);
}

#[gpui::test]
fn a_stay_awake_that_was_not_kept_says_so(cx: &mut TestAppContext) {
    let mut f = open(cx);
    on(&mut f, Page::Pc);
    power_is_known(&mut f);
    f.host.fail(status_cmd::SET_KEEP_AWAKE, Some("settings.json is read-only"));
    hit(&mut f, "settings-keep-awake");
    assert!(drawn(&mut f, "settings-awake-failed"));
    f.host.fail(status_cmd::SET_KEEP_AWAKE, None);
    f.host.answer(status_cmd::SET_KEEP_AWAKE, json!({ "keepAwake": false }));
    hit(&mut f, "settings-keep-awake");
    assert!(!drawn(&mut f, "settings-awake-failed"));
}

/// Sessions in a core this window may not use still run: only one that is
/// not there runs none.
#[gpui::test]
fn no_session_can_run_is_said_only_where_none_can(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = on(&mut f, Page::Updates);
    let core = serde_json::to_value(crate::demo::core()).unwrap();
    for (revision, state, core, line) in [
        (2, "mismatch", core.clone(), "sessions run in another build"),
        (3, "elevated", core, "sessions run as administrator"),
        (4, "elevated", Value::Null, "no session can run now"),
        (5, "down", Value::Null, "no session can run now"),
    ] {
        tell(&mut f, crate::event::CORE_STATE, json!({ "state": state, "core": core, "error": "why", "revision": revision }));
        // Luna's own update comes before it in the list's one line.
        let say = s.read_with(f.cx, |v, cx| v.updates_say(cx));
        assert!(say.contains("See **What runs your sessions**."), "{state}: {say}");
        assert_eq!(say.contains("No session can run now."), line.starts_with("no session"), "{state}: {say}");
        assert!(s.read_with(f.cx, |v, cx| v.updates_lines(cx)).iter().any(|said| said == line), "{state}");
    }
}

#[gpui::test]
fn restart_says_nothing_is_working_only_once_all_of_it_is_known(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.defer(crate::dialogs::cmd::BACKGROUND_HELPERS));
    let s = on(&mut f, Page::Updates);
    power_is_known(&mut f);
    hit(&mut f, "settings-core-restart");
    let body = |f: &mut Fixture<'_>| asked(f, &s).unwrap().1;
    assert!(body(&mut f).starts_with("Luna does not know what works in it now."), "{}", body(&mut f));
    while f.host.resolve(crate::dialogs::cmd::BACKGROUND_HELPERS, Ok(json!([]))) {
        f.cx.run_until_parked();
    }
    assert!(body(&mut f).starts_with("Nothing in it is working now."), "{}", body(&mut f));
}

#[gpui::test]
fn a_core_replaced_since_the_question_is_not_restarted(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = on(&mut f, Page::Updates);
    let restarts = |f: &Fixture<'_>| f.host.calls_of(crate::host::cmd::CORE_RESTART);
    hit(&mut f, "settings-core-restart");
    f.connect(2);
    let (_, body) = asked(&mut f, &s).unwrap();
    assert!(body.starts_with("What runs your sessions has changed since you were asked"), "{body}");
    hit(&mut f, "settings-ask-yes");
    assert!(asked(&mut f, &s).is_none() && restarts(&f).is_empty());
    hit(&mut f, "settings-core-restart");
    hit(&mut f, "settings-ask-yes");
    assert_eq!(restarts(&f), [json!({ "revision": 2 })]);
}
