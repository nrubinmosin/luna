//! Settings, clicked through as a person does: what each control sends, and
//! what a page says when something could not be read or done.

use super::*;
use crate::environments::{Doing, EnvironmentWork};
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

/// Else its next click would send the old value back over the chat's.
#[gpui::test]
fn an_open_page_reads_again_what_a_chat_changed(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = on(&mut f, Page::Helpers);
    f.host.answer(cmd::HELPER_SETTINGS, json!({ "maxHelpers": 4, "min": 1, "max": 64, "delegateAutoCompactTokens": 0 }));
    f.host.answer(cmd::COPY_ON_SELECT, json!("on"));
    tell(&mut f, crate::event::SETTINGS_CHANGED, Value::Null);
    assert_eq!(s.read_with(f.cx, |v, _| v.copy_on_select.clone()).as_deref(), Some("on"));
    hit(&mut f, "settings-helpers-dec");
    assert_eq!(f.calls(cmd::SET_MAX_HELPERS), [json!({ "n": 3 })]);

    let mut library = open(cx);
    library.library();
    let before = library.calls(cmd::LIBRARY_OVERVIEW).len();
    tell(&mut library, crate::event::SETTINGS_CHANGED, Value::Null);
    assert_eq!(library.calls(cmd::LIBRARY_OVERVIEW).len(), before + 1);

    let mut accounts = open(cx);
    let panel = accounts.accounts();
    accounts.host.answer(cmd::AGENT_BLOCKED_ACCOUNTS, json!(["claude/work"]));
    tell(&mut accounts, crate::event::SETTINGS_CHANGED, Value::Null);
    assert_eq!(panel.read_with(accounts.cx, |v, _| v.blocked.clone()), Some(vec!["claude/work".to_owned()]));
    let asked = accounts.calls(cmd::AGENT_BLOCKED_ACCOUNTS).len();
    accounts.cx.simulate_keystrokes("escape");
    tell(&mut accounts, crate::event::SETTINGS_CHANGED, Value::Null);
    assert_eq!(accounts.calls(cmd::AGENT_BLOCKED_ACCOUNTS).len(), asked + 1, "the status bar marks them too, with no page open");
}

/// The core answers in no order: a look from before the click is not shown
/// over what the click set.
#[gpui::test]
fn a_look_that_a_click_overtook_is_taken_again(cx: &mut TestAppContext) {
    let helpers = |n: u32| json!({ "maxHelpers": n, "min": 1, "max": 64, "delegateAutoCompactTokens": 0 });
    let mut f = open(cx);
    let s = on(&mut f, Page::Helpers);
    let shown = |f: &mut Fixture<'_>| s.read_with(f.cx, |v, _| v.helpers.as_ref().map(|h| h.max_helpers));
    f.host.defer(cmd::HELPER_SETTINGS);
    tell(&mut f, crate::event::SETTINGS_CHANGED, Value::Null);
    f.host.answer(cmd::SET_MAX_HELPERS, helpers(7));
    hit(&mut f, "settings-helpers-dec");
    assert_eq!(shown(&mut f), Some(7));
    assert!(f.host.resolve(cmd::HELPER_SETTINGS, Ok(helpers(20))));
    f.cx.run_until_parked();
    assert_eq!(shown(&mut f), Some(7), "the old number is not shown");
    assert!(f.host.resolve(cmd::HELPER_SETTINGS, Ok(helpers(6))), "and it is asked for again");
    f.cx.run_until_parked();
    assert_eq!(shown(&mut f), Some(6));

    let mut f = open(cx);
    let panel = f.library();
    let library = panel.read_with(f.cx, |v, _| v.library.clone());
    let looks = |f: &Fixture<'_>| f.calls(cmd::LIBRARY_OVERVIEW).len();
    let before = looks(&f);
    f.host.defer(cmd::LIBRARY_OVERVIEW);
    tell(&mut f, crate::event::SETTINGS_CHANGED, Value::Null);
    assert_eq!(looks(&f), before + 1);
    // Answered first, and with no overview.
    f.host.answer(cmd::LIBRARY_SET_ACCOUNTS, Value::Null);
    let click = json!({ "skill": "review", "accounts": [] });
    library.update(f.cx, |l, cx| l.run(cmd::LIBRARY_SET_ACCOUNTS, click, cx).detach());
    f.cx.run_until_parked();
    assert!(f.host.resolve(cmd::LIBRARY_OVERVIEW, Ok(json!({}))));
    f.cx.run_until_parked();
    assert_eq!(looks(&f), before + 2);
}

/// Its chats have no such tools, whatever this window starts with.
#[gpui::test]
fn an_older_core_has_no_switch_for_chats(cx: &mut TestAppContext) {
    let mut f = open(cx);
    on(&mut f, Page::Helpers);
    assert!(drawn(&mut f, "settings-agent-settings"));
    f.host.answer(cmd::HELPER_SETTINGS, json!({ "maxHelpers": 4, "min": 1, "max": 64, "delegateAutoCompactTokens": 0 }));
    tell(&mut f, crate::event::SETTINGS_CHANGED, Value::Null);
    assert!(drawn(&mut f, "settings-helpers-inc") && !drawn(&mut f, "settings-agent-settings"));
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

/// The environment's core says something.
fn guest_tells(f: &mut Fixture<'_>, guest: &FakeHost, event: &str, payload: Value) {
    f.mailbox.local(crate::Host::binding(guest).target, event, payload);
    f.cx.run_until_parked();
}

/// What the core of a place was asked to change: `(updates, ways back)`.
fn done(host: &FakeHost) -> (Vec<Value>, Vec<Value>) {
    (host.calls_of(cmd::CLI_UPDATE_NOW), host.calls_of(cmd::CLI_ROLL_BACK))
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
    hit(&mut f, "settings-agent-settings");
    hit(&mut f, "settings-agent-settings");
    assert_eq!(f.calls(cmd::SET_AGENT_SETTINGS), [json!({ "on": false }), json!({ "on": true })]);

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

    hit(&mut f, "settings-cli-rollback-claude");
    let (_, body) = asked(&mut f, &s).unwrap();
    assert!(body.starts_with("On This PC. "), "{body}");
    hit(&mut f, "settings-ask-yes");
    assert_eq!(f.calls(cmd::CLI_ROLL_BACK), [json!({ "provider": "claude", "from": "2.1.330" })]);
    assert_eq!(guest.calls_of(cmd::CLI_ROLL_BACK).len(), 1);

    hit(&mut f, "settings-update-install");
    assert!(f.open().is_none(), "the bar's confirmation is not under the panel");
    let this_pc = f.cx.update(|_, cx| crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap());
    assert_eq!(this_pc.status.read_with(f.cx, |v, _| v.popover()), Some(Popover::Update));
}

/// A CLI without a copy that works: its button is Try again, and fetches it
/// for the place it is listed under.
#[gpui::test]
fn try_again_fetches_a_missing_cli_where_it_is_missing(cx: &mut TestAppContext) {
    let codex = || vec![json!({ "provider": "codex" })];
    let (mut f, guest, id) = with_environment(cx);
    demo::troubled_clis(&guest);
    let s = on(&mut f, Page::Updates);
    let say = s.read_with(f.cx, |v, cx| v.updates_say(cx));
    assert!(say.contains("**Codex** has no working copy on dev-box yet."), "{say}");
    assert!(!say.contains("on This PC"), "{say}");
    hit(&mut f, &format!("settings-cli-check-codex-{id}"));
    assert_eq!((done(&guest).0, done(&f.host).0), (codex(), vec![]));
}

#[gpui::test]
fn try_again_on_this_pc_leaves_an_environment_alone(cx: &mut TestAppContext) {
    let (mut f, guest, _) = with_environment(cx);
    demo::troubled_clis(&f.host);
    let s = on(&mut f, Page::Updates);
    let say = s.read_with(f.cx, |v, cx| v.updates_say(cx));
    assert!(say.contains("**Codex** has no working copy on This PC yet.") && !say.contains("dev-box"), "{say}");
    hit(&mut f, "settings-cli-check-codex");
    assert_eq!((done(&f.host).0, done(&guest).0), (vec![json!({ "provider": "codex" })], vec![]));
}

/// What an environment's core says of its CLIs is that environment's alone,
/// and what this PC's says is this PC's.
#[gpui::test]
fn a_pass_is_followed_where_it_runs(cx: &mut TestAppContext) {
    let (mut f, guest, id) = with_environment(cx);
    let s = on(&mut f, Page::Updates);
    let phases = |f: &mut Fixture<'_>| {
        let of = |clis: &[crate::settings::CliState; 2]| clis[1].status.as_ref().unwrap().phase.clone();
        s.read_with(f.cx, |v, _| (of(&v.clis), of(&v.guest_clis[&id].clis)))
    };
    let status =
        |phase: &str| json!({ "provider": "codex", "phase": phase, "version": "0.170.0", "latest": "0.171.0", "got": 5, "total": 10 });
    let versions = |host: &FakeHost| host.calls_of(cmd::CLI_VERSIONS).len();
    let (here, there) = (versions(&f.host), versions(&guest));
    guest_tells(&mut f, &guest, super::super::event::CLI_STATUS, status("downloading"));
    assert_eq!(phases(&mut f), ("idle".into(), "downloading".into()));
    guest_tells(&mut f, &guest, super::super::event::CLI_STATUS, status("idle"));
    assert_eq!((versions(&f.host), versions(&guest)), (here, there + 1));
    tell(&mut f, super::super::event::CLI_STATUS, status("downloading"));
    assert_eq!(phases(&mut f), ("downloading".into(), "idle".into()));
}

/// What a question about `dev-box` says once its ground is gone: by what
/// became of it.
const STOPPED: &str = "dev-box has stopped or lost its connection. Nothing was changed.";
const ANEW: &str =
    "Luna has connected to dev-box anew since it asked you this. Nothing was changed. Close this and choose Go back once more.";
const REMOVED: &str = "dev-box is not there any more. Nothing was changed.";
const UNREAD: &str = "Luna is reading the list of environments again. Nothing was changed.";

/// The question up about a CLI of `dev-box`, once `dev-box` is gone from
/// under it: it says so, and there is only a way out. Nothing is asked of a
/// core.
fn gone_from_under(f: &mut Fixture<'_>, s: &Entity<SettingsPanel>, guest: &FakeHost, cli: &str, why: &str) {
    let (title, body) = asked(f, s).expect("the question stays, and says why");
    assert!(title.starts_with(&format!("Go back to {cli} ")), "{title}");
    assert_eq!(body, why);
    // A click that was on its way as it went.
    s.update_in(f.cx, |v, window, cx| v.answer_yes(window, cx));
    f.cx.run_until_parked();
    assert_eq!(asked(f, s).map(|(_, body)| body).as_deref(), Some(why));
    assert!(!drawn(f, "settings-ask-yes"));
    hit(f, "settings-ask-no");
    assert_eq!(asked(f, s), None);
    assert_eq!((done(guest), done(&f.host)), ((vec![], vec![]), (vec![], vec![])));
}

/// An environment that stops while the page is open: its versions and buttons
/// go, and a question about it says that it is gone.
#[gpui::test]
fn an_environment_that_stops_takes_its_buttons_with_it(cx: &mut TestAppContext) {
    let (mut f, guest, id) = with_environment(cx);
    let s = on(&mut f, Page::Updates);
    let (check, back) = (format!("settings-cli-check-claude-{id}"), format!("settings-cli-rollback-claude-{id}"));
    let (check, back): (&'static str, &'static str) = (Box::leak(check.into()), Box::leak(back.into()));
    assert!(drawn(&mut f, check) && drawn(&mut f, back));
    hit(&mut f, back);
    assert!(asked(&mut f, &s).unwrap().1.starts_with("On dev-box. "));
    guest_tells(&mut f, &guest, crate::event::CORE_STATE, json!({ "state": "stopped", "revision": 2 }));
    assert!(!drawn(&mut f, check) && !drawn(&mut f, back));
    assert!(drawn(&mut f, Box::leak(format!("settings-cli-claude-{id}-start").into())), "Start is there instead");
    gone_from_under(&mut f, &s, &guest, "Claude Code", STOPPED);
    assert!(drawn(&mut f, "settings-cli-check-claude"), "This PC's stay");
}

/// What keeps an environment from answering is said as it is: something done
/// with it now, or an update it needs, is neither stopped nor lost.
#[gpui::test]
fn a_way_back_says_what_an_environment_is_busy_with_or_needs(cx: &mut TestAppContext) {
    let (mut f, guest, id) = with_environment(cx);
    let s = on(&mut f, Page::Updates);
    hit(&mut f, &format!("settings-cli-rollback-claude-{id}"));
    let core = f.cx.update(|_, cx| crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap().core);
    let work = |f: &mut Fixture<'_>, doing: Option<Doing>| {
        core.update(f.cx, |core, cx| {
            match doing {
                Some(doing) => core.environment_work.insert(id.clone(), EnvironmentWork::Pending(doing)),
                None => core.environment_work.remove(&id),
            };
            cx.notify();
        });
        f.cx.run_until_parked();
    };
    work(&mut f, Some(Doing::Stopping));
    assert_eq!(asked(&mut f, &s).unwrap().1, "Another action on dev-box is not finished: Stopping… Nothing was changed.");
    assert!(!drawn(&mut f, "settings-ask-yes"));
    work(&mut f, None);
    assert!(asked(&mut f, &s).unwrap().1.starts_with("On dev-box. "), "over with, it can be answered again");
    guest_tells(&mut f, &guest, crate::event::CORE_STATE, json!({ "state": "mismatch", "core": crate::demo::core(), "revision": 2 }));
    gone_from_under(&mut f, &s, &guest, "Claude Code", "dev-box needs an update before Luna can connect to it. Nothing was changed.");
}

/// Lost, and there again before the answer: what the person was asked about
/// was read before, so it is not gone back from. Asked anew, it is.
#[gpui::test]
fn a_way_back_asked_about_before_contact_was_lost_is_asked_about_again(cx: &mut TestAppContext) {
    let (mut f, guest, id) = with_environment(cx);
    let s = on(&mut f, Page::Updates);
    let back = format!("settings-cli-rollback-claude-{id}");
    hit(&mut f, &back);
    let state = |state: &str, revision: u64| json!({ "state": state, "core": crate::demo::core(), "revision": revision });
    guest_tells(&mut f, &guest, crate::event::CORE_STATE, state("down", 2));
    assert_eq!(asked(&mut f, &s).unwrap().1, STOPPED);
    guest.reconnect(3);
    guest_tells(&mut f, &guest, crate::event::CORE_STATE, state("up", 3));
    gone_from_under(&mut f, &s, &guest, "Claude Code", ANEW);
    hit(&mut f, &back);
    hit(&mut f, "settings-ask-yes");
    assert_eq!((done(&guest).1.len(), done(&f.host).1.len()), (1, 0));
}

/// The link goes, or is another, before the window hears of it: the click
/// that comes between the two is not lost in silence either.
#[gpui::test]
fn a_way_back_clicked_before_the_window_hears_of_the_lost_link_says_so(cx: &mut TestAppContext) {
    let (mut f, guest, id) = with_environment(cx);
    let s = on(&mut f, Page::Updates);
    let back = format!("settings-cli-rollback-claude-{id}");
    let tells = |f: &mut Fixture<'_>, state: &str, revision: u64| {
        guest_tells(f, &guest, crate::event::CORE_STATE, json!({ "state": state, "core": crate::demo::core(), "revision": revision }));
    };
    let asks = |f: &mut Fixture<'_>| {
        hit(f, &back);
        assert!(asked(f, &s).unwrap().1.starts_with("On dev-box. "));
    };
    asks(&mut f);
    guest.disconnect();
    hit(&mut f, "settings-ask-yes");
    assert_eq!(asked(&mut f, &s).unwrap().1, STOPPED);
    tells(&mut f, "down", 2);
    gone_from_under(&mut f, &s, &guest, "Claude Code", STOPPED);
    guest.reconnect(3);
    tells(&mut f, "up", 3);

    asks(&mut f);
    guest.reconnect(4);
    hit(&mut f, "settings-ask-yes");
    assert_eq!(asked(&mut f, &s).unwrap().1, ANEW);
    tells(&mut f, "up", 4);
    gone_from_under(&mut f, &s, &guest, "Claude Code", ANEW);
}

/// The list read again takes no ground away: once `dev-box` is in it as it
/// was, the question is back and does what it says. Out of it, it is gone.
#[gpui::test]
fn a_way_back_outlives_a_reading_of_the_list_but_not_its_environment(cx: &mut TestAppContext) {
    let (mut f, guest, id) = with_environment(cx);
    let s = on(&mut f, Page::Updates);
    let back = format!("settings-cli-rollback-claude-{id}");
    let list = crate::Host::call(&*f.host, cmd::ENVIRONMENT_LIST, json!({}));
    let list = futures::executor::block_on(list).unwrap();
    hit(&mut f, &back);
    f.host.defer(cmd::ENVIRONMENT_LIST);
    f.connect(2);
    assert_eq!(asked(&mut f, &s).unwrap().1, UNREAD);
    assert!(f.host.resolve(cmd::ENVIRONMENT_LIST, Ok(list)));
    f.cx.run_until_parked();
    assert!(asked(&mut f, &s).unwrap().1.starts_with("On dev-box. "));
    hit(&mut f, "settings-ask-yes");
    assert_eq!((asked(&mut f, &s), done(&guest).1.len(), done(&f.host).1.len()), (None, 1, 0));

    let (mut f, guest, id) = with_environment(cx);
    let s = on(&mut f, Page::Updates);
    hit(&mut f, &format!("settings-cli-rollback-claude-{id}"));
    f.host.answer(cmd::ENVIRONMENT_LIST, json!({ "revision": 2, "available": true, "canCreate": true, "environments": [] }));
    f.connect(2);
    gone_from_under(&mut f, &s, &guest, "Claude Code", REMOVED);
}

/// This PC's own question is not an environment's: it stays as it is.
#[gpui::test]
fn a_way_back_on_this_pc_does_not_go_by_an_environment(cx: &mut TestAppContext) {
    let (mut f, guest, _) = with_environment(cx);
    let s = on(&mut f, Page::Updates);
    hit(&mut f, "settings-cli-rollback-claude");
    guest_tells(&mut f, &guest, crate::event::CORE_STATE, json!({ "state": "stopped", "revision": 2 }));
    assert!(asked(&mut f, &s).unwrap().1.starts_with("On This PC. "));
    hit(&mut f, "settings-ask-yes");
    assert_eq!((done(&guest).1.len(), done(&f.host).1.len()), (0, 1));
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

#[gpui::test]
fn try_again_for_this_pc_does_not_ask_an_environment(cx: &mut TestAppContext) {
    let (mut f, guest, _) = with_environment(cx);
    f.host.fail(cmd::CLI_STATUS, Some("no answer in time"));
    on(&mut f, Page::Updates);
    let (here, there) = (f.calls(cmd::CLI_STATUS).len(), guest.calls_of(cmd::CLI_STATUS).len());
    f.host.fail(cmd::CLI_STATUS, None);
    hit(&mut f, "settings-read-again");
    assert!(!drawn(&mut f, "settings-unread"));
    assert_eq!((f.calls(cmd::CLI_STATUS).len(), guest.calls_of(cmd::CLI_STATUS).len()), (here + 2, there));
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
    let none = serde_json::to_value(crate::dto::Core { sessions: 0, ..crate::demo::core() }).unwrap();
    for (revision, state, core, line) in [
        (1, "mismatch", none, "the core is of another build"),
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
    // There is one thing left to do with it.
    assert!(f.cx.debug_bounds("settings-ask-yes").is_none());
    hit(&mut f, "settings-ask-no");
    assert!(asked(&mut f, &s).is_none() && restarts(&f).is_empty());
    hit(&mut f, "settings-core-restart");
    hit(&mut f, "settings-ask-yes");
    assert_eq!(restarts(&f), [json!({ "revision": 2 })]);
}

/// Before the restart, the question says that an armed rule ends; with none,
/// nothing of it, and where that is not known, that one may.
#[gpui::test]
fn the_restart_question_says_that_an_armed_rule_ends(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = on(&mut f, Page::Updates);
    for (revision, action, said) in [
        (1, None, None),
        (2, Some("shutdown"), Some("The armed shutdown is canceled by this. Arm it again afterwards.")),
        (3, Some("restart"), Some("The armed restart of the PC is canceled by this. Arm it again afterwards.")),
    ] {
        let armed = action.map(|action| json!({ "action": action, "quietS": 300 }));
        tell(&mut f, status_event::POWER_STATE, json!({ "keepAwake": true, "armed": armed, "revision": revision }));
        hit(&mut f, "settings-core-restart");
        let (_, body) = asked(&mut f, &s).unwrap();
        assert_eq!(body.contains("armed"), said.is_some(), "{body}");
        assert!(said.is_none_or(|said| body.contains(said)), "{body}");
        hit(&mut f, "settings-ask-no");
    }
    // No word from a core: one there may hold a rule all the same, whether it
    // is to be restarted or, the link to it lost, started.
    let core = serde_json::to_value(crate::demo::core()).unwrap();
    for (revision, state, core, title) in
        [(2, "mismatch", core, "Restart what runs your sessions?"), (3, "down", Value::Null, "Start what runs your sessions?")]
    {
        tell(&mut f, crate::event::CORE_STATE, json!({ "state": state, "core": core, "revision": revision }));
        hit(&mut f, "settings-core-restart");
        let (asked, body) = asked(&mut f, &s).unwrap();
        assert_eq!(asked, title);
        assert!(body.contains("Luna cannot tell whether a shutdown or sleep of the PC is armed. If one is, this cancels it"), "{body}");
        assert!(f.host.calls_of(crate::host::cmd::CORE_RESTART).is_empty());
        hit(&mut f, "settings-ask-no");
    }
    hit(&mut f, "settings-core-restart");
    hit(&mut f, "settings-ask-yes");
    assert_eq!(f.host.calls_of(crate::host::cmd::CORE_RESTART), [json!({ "revision": 3 })]);
    // The last core has exited for certain: a rule in it went with it.
    tell(&mut f, crate::event::CORE_STATE, json!({ "state": "down", "gone": true, "revision": 4 }));
    hit(&mut f, "settings-core-restart");
    assert!(asked(&mut f, &s).is_none());
    assert_eq!(f.host.calls_of(crate::host::cmd::CORE_RESTART).last(), Some(&json!({ "revision": 4 })));
}

/// A core of this build that refused the restart is still up: its row says
/// why, until the link says otherwise.
#[gpui::test]
fn a_refused_restart_says_why_with_a_core_of_this_build(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = on(&mut f, Page::Updates);
    let core = serde_json::to_value(crate::demo::core()).unwrap();
    let row = |f: &mut Fixture<'_>| s.read_with(f.cx, |v, cx| v.core_words(cx).1);
    let up = |error: Value, revision: u64| json!({ "state": "up", "core": core, "error": error, "revision": revision });
    tell(&mut f, crate::event::CORE_STATE, up(json!("An operation is in progress."), 2));
    let said = row(&mut f);
    assert!(said.starts_with("Luna's core 0.20.0") && said.ends_with(" It did not restart: An operation is in progress."), "{said}");
    tell(&mut f, crate::event::CORE_STATE, up(Value::Null, 3));
    let said = row(&mut f);
    assert!(said.starts_with("Luna's core 0.20.0") && !said.contains("restart"), "{said}");
    // One started as administrator says it as well.
    let elevated = |error: Value, revision: u64| json!({ "state": "elevated", "core": core, "error": error, "revision": revision });
    tell(&mut f, crate::event::CORE_STATE, elevated(json!("An operation is in progress."), 4));
    let said = row(&mut f);
    assert!(said.contains("started as administrator") && said.ends_with(" It did not restart: An operation is in progress."), "{said}");
    tell(&mut f, crate::event::CORE_STATE, elevated(Value::Null, 5));
    let said = row(&mut f);
    assert!(said.ends_with("Restart it to run them as usual."), "{said}");
}

/// A core whose start is no instant is named without one.
#[gpui::test]
fn a_core_with_no_start_time_is_named_without_one(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let s = on(&mut f, Page::Updates);
    let mut core = serde_json::to_value(crate::demo::core()).unwrap();
    for (revision, started) in [(2, u64::MAX), (3, i64::MAX as u64)] {
        core["started"] = json!(started);
        tell(&mut f, crate::event::CORE_STATE, json!({ "state": "up", "core": core, "revision": revision }));
        assert_eq!(s.read_with(f.cx, |v, cx| v.core_words(cx).1), "Luna's core 0.20.0.", "{started}");
    }
}

/// Luna's settings file that does not read opens from Settings and from
/// Accounts, which say so where it does not; there is none to open once it is
/// gone.
#[gpui::test]
fn the_unread_settings_file_opens_where_it_is_told_of(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.fail(cmd::LIST_ACCOUNTS, Some("Luna cannot read its settings")));
    let opened = |f: &Fixture<'_>| f.calls(crate::cmd::OPEN_TEXT_FILE_EDITOR);
    assert!(f.mailbox.event(crate::event::SETTINGS_UNREAD, crate::demo::settings_unread()));
    let path = json!({ "path": crate::demo::settings_unread()["path"] });
    let s = on(&mut f, Page::Helpers);
    hit(&mut f, "settings-core-open");
    assert_eq!(opened(&f), std::slice::from_ref(&path));
    f.accounts();
    f.host.fail(crate::cmd::OPEN_TEXT_FILE_EDITOR, Some("no editor"));
    hit(&mut f, "accounts-settings-open");
    assert_eq!(opened(&f), [path.clone(), path]);
    let core = s.read_with(f.cx, |v, _| v.models.core.clone());
    assert_eq!(core.read_with(f.cx, |c, _| c.settings_open_failed().map(str::to_owned)).as_deref(), Some("no editor"));
    assert!(f.mailbox.event(crate::event::SETTINGS_UNREAD, crate::demo::settings_gone()));
    f.cx.run_until_parked();
    assert!(!drawn(&mut f, "accounts-settings-open"));
    on(&mut f, Page::Helpers);
    assert!(!drawn(&mut f, "settings-core-open"));
}
