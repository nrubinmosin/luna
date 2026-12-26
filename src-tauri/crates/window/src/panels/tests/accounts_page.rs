//! The Accounts panel by its clicks: the list, an account's page and what
//! each control of it asks, the settings a CLI's accounts share, and the
//! windows and menus over the panel.

use super::accounts_targets::{add, choose};
use super::*;
use crate::library::AccountRef;

const WORK: &str = "C:\\Users\\me\\luna-accounts\\anthropic\\work";

fn shown(f: &mut Fixture<'_>) -> Option<String> {
    let panel = f.accounts_panel();
    panel.read_with(f.cx, |v, _| v.shown())
}

fn there(f: &mut Fixture<'_>, selector: &'static str) -> bool {
    f.cx.debug_bounds(selector).is_some()
}

fn said(f: &mut Fixture<'_>) -> Option<String> {
    let place = f.accounts();
    place.read_with(f.cx, |v, _| v.said.clone())
}

fn wide(f: &mut Fixture<'_>) {
    f.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(1600.)));
    f.cx.run_until_parked();
}

/// The folders of the demo, in its order: one Claude Code asks about again,
/// one still trusted through the first, one Luna cannot tell of, and one
/// Claude Code never read.
#[gpui::test]
fn trust_taken_back_says_what_claude_code_does_next(cx: &mut TestAppContext) {
    let mut f = open(cx);
    f.accounts();
    wide(&mut f);
    let read = f.calls(cmd::CLAUDE_TRUSTED_FOLDERS).len();
    let folder = "E:\\Projects\\Studio";
    let table = [
        ("accounts-untrust-0", folder, "claude/work asks again before it works in E:\\Projects\\Studio."),
        (
            "accounts-untrust-1",
            "E:\\Projects\\Studio\\Shop\\shop-app",
            "claude/work still works in E:\\Projects\\Studio\\Shop\\shop-app without asking: it trusts E:\\Projects\\Studio.",
        ),
        (
            "accounts-untrust-2",
            "\\\\files\\team\\site",
            "claude/work no longer trusts \\\\files\\team\\site by name. Claude Code may still trust it all the same.",
        ),
        ("accounts-untrust-3", "e:/projects/old", "e:/projects/old is off the list of claude/work. Claude Code did not use this one."),
    ];
    for (i, (button, folder, says)) in table.into_iter().enumerate() {
        press(&mut f, button);
        assert_eq!(f.calls(cmd::CLAUDE_UNTRUST_FOLDER).last(), Some(&json!({ "accountPath": WORK, "folder": folder })));
        assert_eq!(said(&mut f).as_deref(), Some(says));
        assert_eq!(f.calls(cmd::CLAUDE_TRUSTED_FOLDERS).len(), read + i + 1, "the list is read again");
    }
    // Taken back elsewhere meanwhile: nothing is claimed of what follows.
    f.host.answer(cmd::CLAUDE_UNTRUST_FOLDER, json!(false));
    press(&mut f, "accounts-untrust-0");
    assert_eq!(said(&mut f).as_deref(), Some("claude/work had taken its trust in E:\\Projects\\Studio back already."));
    // A refusal is said in its place.
    f.host.fail(cmd::CLAUDE_UNTRUST_FOLDER, Some("Claude Code is writing its file. Try again."));
    press(&mut f, "accounts-untrust-0");
    assert_eq!(said(&mut f), None);
    assert!(there(&mut f, "accounts-error"));
}

/// One at a time: the core rewrites one file.
#[gpui::test]
fn a_second_folder_waits_for_the_first(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.defer(cmd::CLAUDE_UNTRUST_FOLDER));
    f.accounts();
    wide(&mut f);
    press(&mut f, "accounts-untrust-0");
    press(&mut f, "accounts-untrust-1");
    assert_eq!(f.calls(cmd::CLAUDE_UNTRUST_FOLDER).len(), 1);
    assert!(f.host.resolve(cmd::CLAUDE_UNTRUST_FOLDER, Ok(json!(true))));
    f.cx.run_until_parked();
    press(&mut f, "accounts-untrust-1");
    assert_eq!(f.calls(cmd::CLAUDE_UNTRUST_FOLDER).len(), 2);
}

/// Codex has one list for all its accounts, which Settings changes.
#[gpui::test]
fn the_trusted_folders_of_codex_lead_to_settings(cx: &mut TestAppContext) {
    let mut f = open(cx);
    f.accounts();
    wide(&mut f);
    press(&mut f, "accounts-row-0-2");
    assert_eq!(shown(&mut f).as_deref(), Some("codex/main"));
    press(&mut f, "accounts-open-trusted");
    let Some(Open::Settings(settings)) = f.open() else { panic!("Settings is up") };
    assert_eq!(settings.read_with(f.cx, |v, _| v.page()), Page::Trust);
}

/// Library opens on the account's hooks, and with the form of a new one.
#[gpui::test]
fn hooks_lead_to_library_and_add_opens_its_form(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        demo::account_hooks(host, "claude");
        host.answer(cmd::LIST_ACCOUNTS, demo::accounts());
    });
    f.accounts();
    wide(&mut f);
    press(&mut f, "accounts-hooks");
    let Some(Open::Library(lib)) = f.open() else { panic!("Library is up") };
    assert!(matches!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Hook(_))));
    assert!(lib.read_with(f.cx, |v, cx| v.hook_form_text(cx)).is_none());
    f.accounts();
    press(&mut f, "accounts-hook-add");
    let Some(Open::Library(lib)) = f.open() else { panic!("Library is up") };
    let (_, on) = lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx));
    assert_eq!(on, "claude/work");
}

/// Whose settings the others copy, when, and now; and the copy's own page
/// leads to where it is changed.
#[gpui::test]
fn shared_settings_ask_for_what_is_chosen(cx: &mut TestAppContext) {
    let mut f = open(cx);
    f.accounts();
    wide(&mut f);
    // One account of Codex shares with no other.
    assert!(!there(&mut f, "accounts-shared-0-codex"));
    press(&mut f, "accounts-shared-0-claude");
    assert_eq!(shown(&mut f).as_deref(), Some("shared claude"));
    press(&mut f, "accounts-sync-on-start");
    assert_eq!(f.calls(cmd::SET_SETTINGS_SYNC_ON_START), [json!({ "on": true })]);
    press(&mut f, "accounts-sync");
    press(&mut f, "accounts-copy-ask-yes");
    assert_eq!(f.calls(cmd::SYNC_SETTINGS_NOW), [json!({ "provider": "claude" })]);
    let place = f.accounts();
    assert_eq!(place.read_with(f.cx, |v, _| v.sync_note.get(&Provider::Claude).cloned()).as_deref(), Some("Copied to 1 account."));
    press(&mut f, "accounts-parent-claude");
    f.cx.simulate_keystrokes("escape");
    f.cx.run_until_parked();
    assert!(f.open().is_some(), "Esc closes the list alone");
    press(&mut f, "accounts-copy-0");
    assert_eq!(shown(&mut f).as_deref(), Some("claude/home"));
    press(&mut f, "accounts-open-parent");
    assert_eq!(shown(&mut f).as_deref(), Some("claude/work"));
}

/// Copy now keeps nothing of what it replaces: it says who loses what to
/// whom, copies only on a yes, and only between the accounts it named.
#[gpui::test]
fn copy_now_asks_first_and_names_the_accounts(cx: &mut TestAppContext) {
    let account = |cli: &str, name: &str| json!({ "provider": cli, "name": name, "path": format!("D:\\accounts\\{cli}\\{name}") });
    for (cli, provider, own) in [
        ("claude", Provider::Claude, [" own hooks and permission rules go too.", "Sign-ins and hooks from the Library stay."]),
        (
            "codex",
            Provider::Codex,
            [
                " own hooks in config.toml go too.",
                "Sign-ins, trusted projects, hook approvals, hooks in hooks.json and hooks from the Library stay.",
            ],
        ),
    ] {
        for others in [&["home"][..], &["home", "lab"][..]] {
            let mut list = vec![account(cli, "work")];
            list.extend(others.iter().map(|name| account(cli, name)));
            let first = json!(list);
            let mut f = open_as(cx, move |host| {
                host.answer(cmd::LIST_ACCOUNTS, first);
                let mut sync = json!({ "claude": null, "codex": null, "onStart": false });
                sync[cli] = json!("work");
                host.answer(cmd::SETTINGS_SYNC_STATE, sync);
            });
            let place = f.accounts();
            wide(&mut f);
            let asked = |f: &mut Fixture<'_>| place.read_with(f.cx, |v, _| v.copy_text());
            let copied = |f: &Fixture<'_>| f.calls(cmd::SYNC_SETTINGS_NOW).len();
            place.update(f.cx, |v, cx| v.ask_sync(provider, cx));
            f.cx.run_until_parked();
            let text = asked(&mut f).expect("it asks");
            let (who, verbs) = match others.len() {
                1 => (format!("{cli}/home"), ["loses", "gets"]),
                _ => (format!("{cli}/home and {cli}/lab"), ["lose", "get"]),
            };
            assert!(text.starts_with(&format!("{who} {} the settings ", verbs[0])), "{text}");
            assert!(text.contains(&format!("also those {cli}/work does not have, and {} the settings of {cli}/work.", verbs[1])), "{text}");
            assert!(own.iter().all(|own| text.contains(own)) && text.ends_with("It cannot be undone."), "{text}");
            for no in ["accounts-copy-ask-no", "escape"] {
                place.update(f.cx, |v, cx| v.ask_sync(provider, cx));
                f.cx.run_until_parked();
                if no == "escape" {
                    f.cx.simulate_keystrokes(no);
                    f.cx.run_until_parked();
                } else {
                    press(&mut f, no);
                }
                assert_eq!((asked(&mut f), copied(&f)), (None, 0), "{no}");
            }
            place.update(f.cx, |v, cx| v.ask_sync(provider, cx));
            f.cx.run_until_parked();
            press(&mut f, "accounts-copy-ask-yes");
            assert_eq!((asked(&mut f), f.calls(cmd::SYNC_SETTINGS_NOW)), (None, vec![json!({ "provider": cli })]));

            // One more account than it named, by the time of the yes.
            place.update(f.cx, |v, cx| {
                v.ask_sync(provider, cx);
                let mut more = v.accounts.clone().unwrap();
                more.push(serde_json::from_value(account(cli, "new")).unwrap());
                v.accounts = Some(more);
                v.answer_yes(cx);
            });
            f.cx.run_until_parked();
            assert_eq!((asked(&mut f), copied(&f)), (None, 1));
            let note = place.read_with(f.cx, |v, _| v.sync_note.get(&provider).cloned());
            assert_eq!(note.as_deref(), Some("The accounts changed while Luna asked, so nothing was copied."));
        }
    }
}

/// Rename and Delete are in More, which goes as one is picked.
#[gpui::test]
fn more_renames_and_deletes(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let place = f.accounts();
    wide(&mut f);
    press(&mut f, "accounts-more");
    press(&mut f, "accounts-rename");
    assert!(!there(&mut f, "accounts-rename"), "the menu is gone");
    assert!(place.read_with(f.cx, |v, _| v.rename_field().is_some()));
    f.escape();
    assert!(place.read_with(f.cx, |v, _| v.rename_field().is_none()));
    press(&mut f, "accounts-more");
    press(&mut f, "accounts-delete");
    assert_eq!(place.read_with(f.cx, |v, _| v.asking_delete().map(|a| a.name.clone())).as_deref(), Some("work"));
    f.escape();
    assert!(f.open().is_some(), "Esc takes the question alone");
    assert!(f.calls(cmd::DELETE_ACCOUNT_CHECKED).is_empty());
    press(&mut f, "accounts-more");
    f.escape();
    assert!(!there(&mut f, "accounts-rename") && f.open().is_some(), "Esc takes the menu alone");
}

/// The page follows its account to the new name, though the list with it
/// comes later.
#[gpui::test]
fn a_renamed_account_keeps_its_page(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let place = f.accounts();
    place.update_in(f.cx, |v, window, cx| v.rename_nth(0, window, cx));
    f.cx.run_until_parked();
    f.host.defer(cmd::LIST_ACCOUNTS);
    place.update_in(f.cx, |v, window, cx| v.rename_to("office", window, cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::RENAME_ACCOUNT).len(), 1);
    assert_eq!(shown(&mut f).as_deref(), Some("claude/office"));
    let mut accounts = demo::accounts();
    accounts[0]["name"] = json!("office");
    while f.host.resolve(cmd::LIST_ACCOUNTS, Ok(accounts.clone())) {}
    f.cx.run_until_parked();
    assert_eq!(shown(&mut f).as_deref(), Some("claude/office"));
}

/// Deleted here or gone from its folder: the first of the same place comes.
#[gpui::test]
fn the_page_of_an_account_that_is_gone_gives_way_to_the_first(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let place = f.accounts();
    wide(&mut f);
    press(&mut f, "accounts-row-0-1");
    assert_eq!(shown(&mut f).as_deref(), Some("claude/home"));
    let mut accounts = demo::accounts();
    accounts.as_array_mut().unwrap().remove(1);
    f.host.answer(cmd::LIST_ACCOUNTS, accounts);
    place.update(f.cx, |v, cx| v.load(cx));
    f.cx.run_until_parked();
    assert_eq!(shown(&mut f).as_deref(), Some("claude/work"));
}

/// Another accounts folder is asked about first, the one in use named.
#[gpui::test]
fn another_accounts_folder_waits_for_a_yes(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.answer(cmd::GET_ACCOUNTS_ROOT, json!({ "path": "D:\\accounts", "isDefault": false })));
    f.accounts();
    wide(&mut f);
    press(&mut f, "accounts-root");
    press(&mut f, "accounts-root-default");
    assert!(there(&mut f, "accounts-root-ask"));
    assert!(f.calls(cmd::SET_ACCOUNTS_ROOT).is_empty());
    f.escape();
    assert!(!there(&mut f, "accounts-root-ask") && f.open().is_some());
    press(&mut f, "accounts-root");
    press(&mut f, "accounts-root-change");
    *f.host.desktop.picked.lock().unwrap() = None;
    press(&mut f, "accounts-root-ask-yes");
    assert!(f.calls(cmd::SET_ACCOUNTS_ROOT).is_empty(), "no folder was picked");
    press(&mut f, "accounts-root");
    press(&mut f, "accounts-root-default");
    press(&mut f, "accounts-root-ask-yes");
    assert_eq!(f.calls(cmd::SET_ACCOUNTS_ROOT), [json!({ "path": "" })]);
}

/// The form keeps what was typed and says why a name will not do, before
/// anything is asked of the core.
#[gpui::test]
fn a_name_that_will_not_do_stays_in_the_form(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let panel = f.accounts_panel();
    wide(&mut f);
    press(&mut f, "accounts-add");
    press(&mut f, "accounts-add-codex");
    for (name, why) in [
        ("", "Give the account a name."),
        ("a/b", "A name cannot hold \\ / : * ? \" < > | or end in a dot."),
        ("main", "codex/main is there already."),
    ] {
        let field = panel.read_with(f.cx, |v, _| v.add_field()).expect("the form is up");
        field.update_in(f.cx, |field, window, cx| field.set_value(name, window, cx));
        press(&mut f, "accounts-add-ok");
        assert_eq!(panel.read_with(f.cx, |v, _| v.add_problem().map(str::to_owned)).as_deref(), Some(why), "{name}");
        assert_eq!(field.read_with(f.cx, |field, _| field.value().to_string()), name);
    }
    assert!(f.calls(cmd::CREATE_ACCOUNT).is_empty());
    press(&mut f, "accounts-add-cancel");
    assert!(panel.read_with(f.cx, |v, _| v.add_field().is_none()));
}

/// The place chosen in the form makes the account, and its page comes up.
#[gpui::test]
fn a_new_account_is_made_in_the_place_chosen(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "project", 'b', "up");
    add(&mut f, "staging", 'c', "stopped");
    guest.answer(
        cmd::CREATE_ACCOUNT,
        json!({ "provider": "claude", "name": "lab", "path": "/opt/luna/accounts/anthropic/lab", "id": "f00d:05" }),
    );
    let panel = f.accounts_panel();
    wide(&mut f);
    press(&mut f, "accounts-row-0-0");
    press(&mut f, "accounts-add");
    assert!(!there(&mut f, "accounts-add-where-2"), "a stopped place takes none");
    press(&mut f, "accounts-add-where-1");
    let field = panel.read_with(f.cx, |v, _| v.add_field()).unwrap();
    field.update_in(f.cx, |field, window, cx| field.set_value("lab", window, cx));
    press(&mut f, "accounts-add-ok");
    assert_eq!(guest.calls_of(cmd::CREATE_ACCOUNT), [json!({ "provider": "claude", "name": "lab" })]);
    assert!(f.calls(cmd::CREATE_ACCOUNT).is_empty());
    let place = f.accounts();
    assert!(place.read_with(f.cx, |v, _| v.login().is_some() && v.asking_delete().is_none()));
}

/// The accounts of every place are listed at once, and a click on one asks
/// its own place.
#[gpui::test]
fn the_accounts_of_two_places_stand_in_one_list(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let list =
            json!([{ "id": "b".repeat(32), "name": "project", "fingerprint": "fp", "status": "Running", "containerId": "container" }]);
        host.answer(cmd::ENVIRONMENT_LIST, json!({ "revision": 7, "available": true, "canCreate": true, "environments": list }));
    });
    let (_, guest) = add(&mut f, "project", 'b', "up");
    f.accounts();
    wide(&mut f);
    let native = f.calls(cmd::CLAUDE_TRUSTED_FOLDERS).len();
    press(&mut f, "accounts-row-1-1");
    let read = guest.calls_of(cmd::CLAUDE_TRUSTED_FOLDERS);
    assert_eq!(read.last(), Some(&json!({ "accountPath": "C:\\Users\\me\\luna-accounts\\anthropic\\home" })));
    assert_eq!(f.calls(cmd::CLAUDE_TRUSTED_FOLDERS).len(), native);
    // Who may use it goes by name and is This PC's to keep.
    press(&mut f, "accounts-helpers");
    assert_eq!(f.calls(cmd::SET_AGENT_ACCOUNT), [json!({ "provider": "claude", "name": "home", "allowed": true })]);
    assert!(guest.calls_of(cmd::SET_AGENT_ACCOUNT).is_empty());
    // A core older than the list of trusted folders: its environment's page.
    guest.fail(cmd::CLAUDE_TRUSTED_FOLDERS, Some("Luna's core has no command `claude_trusted_folders`"));
    press(&mut f, "accounts-row-1-0");
    press(&mut f, "accounts-trusted-environment");
    assert!(matches!(f.open(), Some(Open::Environments(_))));
}

/// A name kept from helpers with no account of it: its page gives it free.
#[gpui::test]
fn a_name_without_an_account_is_let_go_on_its_page(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.answer(cmd::AGENT_BLOCKED_ACCOUNTS, json!(["claude/home", "codex/gone"])));
    f.accounts();
    wide(&mut f);
    press(&mut f, "accounts-closed-0");
    assert_eq!(shown(&mut f).as_deref(), Some("closed codex/gone"));
    f.host.answer(cmd::SET_AGENT_ACCOUNT, json!(["claude/home"]));
    press(&mut f, "accounts-unblock");
    assert_eq!(f.calls(cmd::SET_AGENT_ACCOUNT), [json!({ "provider": "codex", "name": "gone", "allowed": true })]);
    assert!(!there(&mut f, "accounts-closed-0"));
    assert_eq!(shown(&mut f).as_deref(), Some("claude/work"));
}

/// A narrow window shows the list or the page.
#[gpui::test]
fn in_a_narrow_window_the_list_and_the_page_take_turns(cx: &mut TestAppContext) {
    let mut f = open(cx);
    f.accounts();
    f.cx.simulate_resize(gpui::size(gpui::px(683.), gpui::px(900.)));
    f.cx.run_until_parked();
    assert!(there(&mut f, "accounts-row-0-1") && !there(&mut f, "accounts-more"));
    press(&mut f, "accounts-row-0-1");
    assert!(!there(&mut f, "accounts-row-0-1") && there(&mut f, "accounts-more"));
    press(&mut f, "accounts-back");
    assert!(there(&mut f, "accounts-row-0-1") && !there(&mut f, "accounts-more"));
}

/// No account anywhere: each CLI's own way to the form.
#[gpui::test]
fn with_no_account_the_panel_says_what_one_is(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::LIST_ACCOUNTS, json!([]));
        host.answer(cmd::AGENT_BLOCKED_ACCOUNTS, json!([]));
    });
    let panel = f.accounts_panel();
    wide(&mut f);
    assert!(there(&mut f, "accounts-first") && !there(&mut f, "accounts-add"));
    press(&mut f, "accounts-first-codex");
    let field = panel.read_with(f.cx, |v, _| v.add_field()).unwrap();
    field.update_in(f.cx, |field, window, cx| field.set_value("spare", window, cx));
    press(&mut f, "accounts-add-ok");
    assert_eq!(f.calls(cmd::CREATE_ACCOUNT), [json!({ "provider": "codex", "name": "spare" })]);
}

/// The accounts cannot be listed: why, and another try; nothing says that
/// there are none.
#[gpui::test]
fn accounts_that_cannot_be_listed_are_tried_again(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.fail(cmd::LIST_ACCOUNTS, Some("The folder D:\\accounts is not there.")));
    f.accounts();
    wide(&mut f);
    assert!(there(&mut f, "accounts-over-0") && !there(&mut f, "accounts-first"));
    // Nor that a name kept from helpers has no account: it may be one of them.
    assert!(!there(&mut f, "accounts-closed-0"));
    f.host.fail(cmd::LIST_ACCOUNTS, None);
    press(&mut f, "accounts-again-0");
    assert!(!there(&mut f, "accounts-over-0"));
    assert_eq!(shown(&mut f).as_deref(), Some("claude/work"));
}

/// Another screen asks for the account form of its place.
#[gpui::test]
fn an_environment_asks_for_an_account_of_its_own(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (models, guest) = add(&mut f, "project", 'b', "up");
    f.cx.update(|window, cx| super::super::add_account(models, window, cx));
    f.cx.run_until_parked();
    let Some(Open::Accounts(panel)) = f.open() else { panic!("Accounts is up") };
    let field = panel.read_with(f.cx, |v, _| v.add_field()).expect("the form is up");
    field.update_in(f.cx, |field, window, cx| field.set_value("lab", window, cx));
    wide(&mut f);
    press(&mut f, "accounts-add-ok");
    assert_eq!(guest.calls_of(cmd::CREATE_ACCOUNT), [json!({ "provider": "claude", "name": "lab" })]);
}

/// The form of a new hook opens on an environment's account too.
#[gpui::test]
fn the_form_of_a_new_hook_opens_for_an_environments_account(cx: &mut TestAppContext) {
    let answers = FakeHost::new();
    let mut f = open_as(cx, |host| crate::library::demo::answer(host, &answers, "library"));
    let (models, guest) = add(&mut f, "dev-box", 'b', "up");
    crate::library::demo::answer(&FakeHost::new(), &guest, "library");
    let account = AccountRef { provider: Provider::Claude, name: "box".into() };
    let target = models.host.binding().target;
    f.cx.update(|window, cx| super::super::open_account_hooks(target, account, true, window, cx));
    f.cx.run_until_parked();
    let Some(Open::Library(lib)) = f.open() else { panic!("Library is up") };
    let (_, on) = lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx));
    assert_eq!(on, "claude/box in dev-box");
}

fn lates(f: &mut Fixture<'_>) -> Vec<String> {
    let panel = f.accounts_panel();
    panel.read_with(f.cx, |v, _| v.lates_said().into_iter().map(str::to_owned).collect())
}

fn copied_from(f: &mut Fixture<'_>) -> Option<(String, bool)> {
    let place = f.accounts();
    place.read_with(f.cx, |v, _| v.copied_from(Provider::Claude))
}

fn type_name(f: &mut Fixture<'_>, name: &str) {
    let panel = f.accounts_panel();
    let field = panel.read_with(f.cx, |v, _| v.add_field()).expect("the form is up");
    field.update_in(f.cx, |field, window, cx| field.set_value(name.to_owned(), window, cx));
}

/// The core has the account the others copy follow a rename: the pages go by
/// what it says then, not by the name of before.
#[gpui::test]
fn the_account_the_others_copy_is_read_again_after_its_rename(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let place = f.accounts();
    wide(&mut f);
    assert_eq!(copied_from(&mut f), Some(("work".into(), false)));
    place.update_in(f.cx, |v, window, cx| v.rename_nth(0, window, cx));
    f.cx.run_until_parked();
    let mut accounts = demo::accounts();
    accounts[0]["name"] = json!("office");
    f.host.answer(cmd::LIST_ACCOUNTS, accounts);
    f.host.answer(cmd::SETTINGS_SYNC_STATE, json!({ "claude": "office", "codex": null, "onStart": true }));
    place.update_in(f.cx, |v, window, cx| v.rename_to("office", window, cx));
    f.cx.run_until_parked();
    assert_eq!(copied_from(&mut f), Some(("office".into(), false)));
    assert_eq!(shown(&mut f).as_deref(), Some("claude/office"));
    assert!(!there(&mut f, "accounts-open-parent"), "it copies no other");
    press(&mut f, "accounts-row-0-1");
    press(&mut f, "accounts-open-parent");
    assert_eq!(shown(&mut f).as_deref(), Some("claude/office"));
}

/// Deleted, with a core that keeps the choice: nothing is said to be a copy
/// of it, nothing leads to it, and the choice can be cleared.
#[gpui::test]
fn an_account_that_is_gone_is_copied_by_none(cx: &mut TestAppContext) {
    let mut accounts = demo::accounts();
    let lab = json!({ "provider": "claude", "name": "lab", "path": "C:\\Users\\me\\luna-accounts\\anthropic\\lab" });
    accounts.as_array_mut().unwrap().push(lab);
    let mut f = open_as(cx, |host| host.answer(cmd::LIST_ACCOUNTS, accounts.clone()));
    let place = f.accounts();
    wide(&mut f);
    place.update(f.cx, |v, cx| v.ask_delete(0, cx));
    f.cx.run_until_parked();
    let asks = place.read_with(f.cx, |v, cx| v.asking_text(cx)).expect("it asks");
    assert!(asks.contains("The other Claude Code accounts copy their settings from this one."), "{asks}");
    let read = f.calls(cmd::SETTINGS_SYNC_STATE).len();
    accounts.as_array_mut().unwrap().remove(0);
    f.host.answer(cmd::LIST_ACCOUNTS, accounts);
    place.update(f.cx, |v, cx| v.answer_yes(cx));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::SETTINGS_SYNC_STATE).len(), read + 1);
    assert_eq!(copied_from(&mut f), Some(("work".into(), true)));
    assert_eq!(shown(&mut f).as_deref(), Some("claude/home"));
    assert!(!there(&mut f, "accounts-open-parent"));
    press(&mut f, "accounts-shared-0-claude");
    assert!(!there(&mut f, "accounts-sync"), "there is nothing to copy");
    press(&mut f, "accounts-parent-claude");
    press(&mut f, "accounts-parent-claude-0");
    assert_eq!(f.calls(cmd::SET_SETTINGS_PARENT), [json!({ "provider": "claude", "parent": null })]);
}

/// The question names the one account that copies this one, and says nothing
/// of copies where there are none.
#[gpui::test]
fn deleting_says_who_copies_the_account(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let place = f.accounts();
    for (nth, copies) in [(0, true), (1, false), (2, false)] {
        let account = account_of(&mut f, &place, nth);
        f.host.answer(cmd::ACCOUNT_IDENTITY, json!({ "path": account.path, "id": "f00d:01" }));
        place.update(f.cx, |v, cx| v.ask_delete(nth, cx));
        f.cx.run_until_parked();
        let asks = place.read_with(f.cx, |v, cx| v.asking_text(cx)).expect("it asks");
        assert_eq!(asks.contains("claude/home copies its settings from this one."), copies, "{asks}");
        assert_eq!(asks.contains("cop"), copies, "{asks}");
        f.escape();
    }
}

/// A form closed while its account is made says so, and the answer to it
/// leaves the next form alone and opens no sign-in.
#[gpui::test]
fn a_new_account_answered_late_leaves_the_next_form_alone(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "project", 'b', "up");
    let made = json!({ "provider": "claude", "name": "lab", "path": "/opt/luna/accounts/anthropic/lab", "id": "f00d:05" });
    guest.defer(cmd::CREATE_ACCOUNT);
    let panel = f.accounts_panel();
    wide(&mut f);
    for (answer, says) in [
        (Err("no room left".to_owned()), "claude/lab on project was not added: no room left"),
        (Ok(made), "claude/lab on project was added. Sign in on its page."),
    ] {
        press(&mut f, "accounts-row-1-0");
        press(&mut f, "accounts-add");
        type_name(&mut f, "lab");
        press(&mut f, "accounts-add-ok");
        press(&mut f, "accounts-add-cancel");
        assert_eq!(lates(&mut f), ["Luna is still adding claude/lab on project. It comes into the list once it is made."]);
        // The next goes to This PC, and says so: the place is still at work.
        press(&mut f, "accounts-add");
        assert!(there(&mut f, "accounts-add-not-at"));
        type_name(&mut f, "other");
        assert!(guest.resolve(cmd::CREATE_ACCOUNT, answer));
        f.cx.run_until_parked();
        assert_eq!(lates(&mut f), [says]);
        assert_eq!(panel.read_with(f.cx, |v, _| v.add_problem().map(str::to_owned)), None);
        let field = panel.read_with(f.cx, |v, _| v.add_field()).expect("the next form is up still");
        assert_eq!(field.read_with(f.cx, |field, _| field.value().to_string()), "other");
        press(&mut f, "accounts-add-cancel");
        let place = f.accounts();
        assert!(place.read_with(f.cx, |v, _| v.login().is_none()));
    }
    press(&mut f, "accounts-late-0-ok");
    assert!(lates(&mut f).is_empty());
}

/// A refusal that comes once another page is up names its account in a line
/// of its own; on the page that asked it stands there.
#[gpui::test]
fn a_late_refusal_is_not_said_of_another_account(cx: &mut TestAppContext) {
    const BUSY: &str = "Chats are running on this account — stop them first";
    let mut f = open(cx);
    add(&mut f, "project", 'b', "up");
    f.accounts();
    let place = choose(&mut f, "This PC");
    wide(&mut f);
    f.host.defer(cmd::RENAME_ACCOUNT);
    f.host.defer(cmd::DELETE_ACCOUNT_CHECKED);
    // Another account of the place, and one of another place.
    for (row, renames) in [("accounts-row-0-1", true), ("accounts-row-1-0", false)] {
        press(&mut f, "accounts-row-0-0");
        let command = if renames {
            place.update_in(f.cx, |v, window, cx| v.rename_nth(0, window, cx));
            f.cx.run_until_parked();
            place.update_in(f.cx, |v, window, cx| v.rename_to("office", window, cx));
            cmd::RENAME_ACCOUNT
        } else {
            place.update(f.cx, |v, cx| v.ask_delete(0, cx));
            f.cx.run_until_parked();
            place.update(f.cx, |v, cx| v.answer_yes(cx));
            cmd::DELETE_ACCOUNT_CHECKED
        };
        f.cx.run_until_parked();
        press(&mut f, row);
        assert!(f.host.resolve(command, Err(BUSY.into())), "{row}");
        f.cx.run_until_parked();
        assert_eq!(lates(&mut f), [format!("claude/work on This PC: {BUSY}")]);
        assert!(!there(&mut f, "accounts-error"), "not on {row}");
        press(&mut f, "accounts-late-0-ok");
    }
    press(&mut f, "accounts-row-0-0");
    place.update(f.cx, |v, cx| v.ask_delete(0, cx));
    f.cx.run_until_parked();
    place.update(f.cx, |v, cx| v.answer_yes(cx));
    f.cx.run_until_parked();
    assert!(f.host.resolve(cmd::DELETE_ACCOUNT_CHECKED, Err(BUSY.into())));
    f.cx.run_until_parked();
    assert!(there(&mut f, "accounts-error") && lates(&mut f).is_empty());
}

/// In a narrow window the page asked on is still the one chosen while the
/// list is up: a refusal is said over the list, and stays with another page
/// opened. One that came while the page was up is there on the way back.
#[gpui::test]
fn a_refusal_that_comes_over_the_list_alone_is_said_there(cx: &mut TestAppContext) {
    const BUSY: &str = "Chats are running on this account — stop them first";
    let mut f = open(cx);
    let place = f.accounts();
    f.cx.simulate_resize(gpui::size(gpui::px(683.), gpui::px(900.)));
    f.cx.run_until_parked();
    f.host.defer(cmd::DELETE_ACCOUNT_CHECKED);
    for list_up in [true, false] {
        press(&mut f, "accounts-row-0-0");
        place.update(f.cx, |v, cx| v.ask_delete(0, cx));
        f.cx.run_until_parked();
        place.update(f.cx, |v, cx| v.answer_yes(cx));
        f.cx.run_until_parked();
        if list_up {
            press(&mut f, "accounts-back");
        }
        assert!(f.host.resolve(cmd::DELETE_ACCOUNT_CHECKED, Err(BUSY.into())));
        f.cx.run_until_parked();
        if list_up {
            assert_eq!(lates(&mut f), [format!("claude/work: {BUSY}")]);
            press(&mut f, "accounts-row-0-1");
            assert!(there(&mut f, "accounts-late-0") && !there(&mut f, "accounts-error"));
            press(&mut f, "accounts-late-0-ok");
        } else {
            assert!(there(&mut f, "accounts-error") && lates(&mut f).is_empty());
        }
        press(&mut f, "accounts-back");
    }
    press(&mut f, "accounts-row-0-0");
    assert!(there(&mut f, "accounts-error"));
}

/// Why a sign-in ended is on the page of the account, and a refused one has
/// its limits' card with Refresh, though no limit was read.
#[gpui::test]
fn a_page_says_why_a_sign_in_ended_and_what_could_not_be_read(cx: &mut TestAppContext) {
    let mut accounts = demo::accounts();
    accounts[0]["blocked"] = json!({ "reason": "Verify your identity.", "lastSeenAtMs": 1_763_540_000_000u64 });
    let mut f = open_as(cx, |host| {
        host.answer(cmd::LIST_ACCOUNTS, accounts);
        host.respond(cmd::ACCOUNT_LIMITS, |args| {
            let home = args["accountPath"].as_str().is_some_and(|path| path.ends_with("home"));
            json!({ "signedIn": !home, "refreshError": home.then_some("sign-in expired — log in again") })
        });
    });
    f.accounts();
    wide(&mut f);
    press(&mut f, "accounts-row-0-0");
    assert!(there(&mut f, "accounts-limits") && there(&mut f, "accounts-refresh"));
    assert!(!there(&mut f, "accounts-signin-ended"));
    press(&mut f, "accounts-row-0-1");
    assert!(!there(&mut f, "accounts-limits") && there(&mut f, "accounts-signin-ended"));
}

/// A core's numbers that are no instant leave the time out of a page that is
/// drawn all the same.
#[gpui::test]
fn a_page_draws_whatever_numbers_its_times_are(cx: &mut TestAppContext) {
    for number in [json!(f64::MAX), json!(f64::MIN), json!(i64::MAX), json!(i64::MIN), json!(jiff::Timestamp::MAX.as_millisecond() + 1)] {
        let mut accounts = demo::accounts();
        accounts[0]["blocked"] = json!({ "reason": "Verify your identity.", "lastSeenAtMs": number.as_i64().unwrap_or(i64::MAX) });
        let mut f = open_as(cx, |host| {
            host.answer(cmd::LIST_ACCOUNTS, accounts);
            let number = number.clone();
            host.respond(cmd::ACCOUNT_LIMITS, move |args| {
                let home = args["accountPath"].as_str().is_some_and(|path| path.ends_with("home"));
                json!({ "signedIn": !home, "fetchedAtMs": number, "refreshError": home.then_some("sign-in expired — log in again") })
            });
        });
        f.accounts();
        wide(&mut f);
        press(&mut f, "accounts-row-0-0");
        assert!(there(&mut f, "accounts-limits") && there(&mut f, "accounts-signin"), "{number}: the line with the last refusal");
        press(&mut f, "accounts-row-0-1");
        assert!(there(&mut f, "accounts-signin-ended"), "{number}");
    }
}

/// Esc closes the window drawn on top: a question that came over the form
/// goes before it.
#[gpui::test]
fn escape_closes_what_is_on_top(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let panel = f.accounts_panel();
    let place = f.accounts();
    f.host.defer(cmd::ACCOUNT_IDENTITY);
    place.update(f.cx, |v, cx| v.ask_delete(0, cx));
    press(&mut f, "accounts-add");
    assert!(f.host.resolve(cmd::ACCOUNT_IDENTITY, Ok(json!({ "path": WORK, "id": "f00d:01" }))));
    f.cx.run_until_parked();
    assert!(place.read_with(f.cx, |v, _| v.asking_delete().is_some()));
    f.escape();
    assert!(place.read_with(f.cx, |v, _| v.asking_delete().is_none()));
    assert!(panel.read_with(f.cx, |v, _| v.add_field().is_some()));
    f.escape();
    assert!(panel.read_with(f.cx, |v, _| v.add_field().is_none()));
}
