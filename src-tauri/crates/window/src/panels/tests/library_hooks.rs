//! The hooks of the accounts in Library: which are one entry, what can be
//! copied, and what happens while the accounts change.

use super::{accounts_targets::add, *};
use crate::identity::Target;
use crate::library::AccountRef;
use crate::panels::Provider;

fn hook(event: &str, runs: &str, more: Value) -> Value {
    let mut hook = json!({ "at": { "event": event, "group": 0, "handler": 0 }, "matcher": null, "kind": "command", "runs": runs,
        "timeout": null, "fields": [], "editable": true, "removable": true, "missing": null, "review": null });
    hook.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    hook
}

fn file(name: &str, hooks: Vec<Value>, more: Value) -> Value {
    let mut file = json!({ "file": name, "revision": "opened", "hooks": hooks, "error": null, "cut": false, "off": false,
        "willOverwriteOnSync": false });
    file.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    file
}

/// Hooks by the account's name; one not named has none.
fn answer(host: &FakeHost, hooks: impl Fn(&str) -> Option<Value> + Send + Sync + 'static) {
    host.respond(cmd::ACCOUNT_HOOKS, move |args| {
        let codex = args["provider"] == "codex";
        hooks(args["name"].as_str().unwrap()).unwrap_or_else(|| {
            if codex { json!([file("config.toml", vec![], json!({}))]) } else { json!([file("settings.json", vec![], json!({}))]) }
        })
    });
}

fn settings(hooks: Vec<Value>) -> Option<Value> {
    Some(json!([file("settings.json", hooks, json!({}))]))
}

const SAVED: &str = r#"{ "status": "saved", "revision": "saved", "willOverwriteOnSync": false, "durabilityError": null }"#;

fn saved() -> Value {
    serde_json::from_str(SAVED).unwrap()
}

/// This PC's accounts from now on, read again as after a change of them.
fn accounts_are(f: &mut Fixture<'_>, keep: impl Fn(&Value) -> bool) {
    let mut o = demo::overview();
    o["accounts"].as_array_mut().unwrap().retain(keep);
    f.host.answer(cmd::LIBRARY_OVERVIEW, o);
    let lib = f.library();
    lib.update(f.cx, |v, cx| v.library.update(cx, |l, cx| l.load(cx)));
    f.cx.run_until_parked();
}

fn no_copy(f: &mut Fixture<'_>) -> Option<&'static str> {
    f.library().read_with(f.cx, |v, cx| v.hook_no_copy(cx))
}

fn said(f: &mut Fixture<'_>) -> String {
    f.library().read_with(f.cx, |v, cx| v.sentence(cx))
}

fn to_fix(f: &mut Fixture<'_>) -> Vec<(String, String)> {
    f.library().read_with(f.cx, |v, cx| v.to_fix(cx))
}

fn from_accounts(f: &mut Fixture<'_>, nth: usize) -> Entity<LibraryPanel> {
    let accounts = f.accounts();
    accounts.update_in(f.cx, |v, window, cx| assert!(v.hooks_nth(nth, window, cx)));
    drop(accounts);
    f.cx.run_until_parked();
    let Some(Open::Library(lib)) = f.open() else { panic!("Library is up") };
    lib
}

/// What the form does not show counts too: two hooks that differ in it are
/// two entries, and one that has any is not offered for another account.
#[gpui::test]
fn hooks_that_differ_in_anything_are_two_and_only_a_whole_copy_is_offered(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        answer(host, |name| match name {
            "work" => settings(vec![
                hook("Stop", "plain.sh", json!({ "timeout": "5" })),
                hook("Stop", "args.sh", json!({ "fields": ["args [\"a\"]"], "others": "one" })),
                hook("Stop", "old.sh", json!({ "fields": ["async true"] })),
                hook("Stop", "a.sh\nb.sh", json!({ "editable": false })),
                hook("Notification", "say.sh", json!({})),
                hook("Stop", "both.sh", json!({})),
            ]),
            "home" => settings(vec![
                hook("Stop", "plain.sh", json!({ "timeout": "6" })),
                hook("Stop", "args.sh", json!({ "fields": ["args [\"a\"]"], "others": "two" })),
                hook("Stop", "old.sh", json!({ "fields": ["async true"] })),
                hook("Notification", "say.sh", json!({})),
                hook("Stop", "both.sh", json!({})),
            ]),
            _ => None,
        });
        host.answer(cmd::CHANGE_ACCOUNT_HOOK, saved());
        host.answer(cmd::ACCOUNT_HOOK_EFFECTS, json!({ "status": "effects", "effects": { "hooks": [] } }));
    });
    let lib = f.library();
    let listed = lib.read_with(f.cx, |v, cx| v.listed(cx));
    let of = |name: &str| listed.iter().filter(|(n, _)| n.starts_with(name)).map(|(_, short)| short.as_str()).collect::<Vec<_>>();
    for name in ["plain.sh", "args.sh", "old.sh"] {
        assert_eq!(of(name), ["claude/work", "claude/home"], "{name} is two hooks");
    }
    assert_eq!(of("both.sh"), ["claude/work and claude/home"]);
    let names: Vec<_> = listed.iter().map(|(n, _)| n.clone()).collect();
    let first = |start: &str| names.iter().find(|n| n.starts_with(start)).unwrap().clone();
    for (name, why) in [
        ("args.sh", Some("It has settings the form would leave out.")),
        ("old.sh", Some("It has settings the form would leave out.")),
        ("a.sh", Some("Its text does not fit the form.")),
        ("say.sh", Some("The other CLI has no such event.")),
        ("plain.sh", None),
    ] {
        hooks_act(&mut f, "find", &first(name));
        assert_eq!(no_copy(&mut f), why, "{name}");
        hooks_act(&mut f, "add", "like");
        assert_eq!(lib.read_with(f.cx, |v, cx| v.hook_form_open(cx)), why.is_none(), "{name}");
    }
    // Everyone but the one that has it is offered, and it arrives whole.
    let (offered, on) = lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx));
    assert_eq!((offered.as_slice(), on.as_str()), (["claude/home".to_owned(), "codex/main".into()].as_slice(), "claude/home"));
    hooks_act(&mut f, "save", "");
    let sent = f.calls(cmd::CHANGE_ACCOUNT_HOOK).remove(0);
    let hook = json!({ "event": "Stop", "matcher": "", "command": "plain.sh", "timeout": "5" });
    assert_eq!((&sent["name"], &sent["change"]), (&json!("home"), &json!({ "action": "add", "hook": hook })));
}

/// The form's fields are one line: a line break would be gone, so a command
/// with one is never put in them.
#[gpui::test]
fn a_command_of_several_lines_does_not_survive_the_forms_field(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let lib = f.library();
    let kept = lib.update_in(f.cx, |_, window, cx| {
        let field = cx.new(|cx| gpui_component::input::InputState::new(window, cx).default_value("a\nb"));
        field.read(cx).value().to_string()
    });
    assert_ne!(kept, "a\nb");
}

/// An environment is Linux: on another host a command of one side is not
/// offered to the other.
#[gpui::test]
fn a_command_is_not_offered_to_another_platform(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let mut o = demo::overview();
        o["accounts"].as_array_mut().unwrap().retain(|a| a["name"] == "work");
        host.answer(cmd::LIBRARY_OVERVIEW, o);
        answer(host, |name| settings(vec![hook("Stop", "pc.sh", json!({}))]).filter(|_| name == "work"));
    });
    let (_, guest) = add(&mut f, "dev-box", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_folder_scope_overview());
    answer(&guest, |_| None);
    let lib = f.library();
    lib.update(f.cx, |v, cx| v.hooks_apart(cx));
    hooks_act(&mut f, "find", "pc.sh");
    assert_eq!(no_copy(&mut f), Some("Its command is for another system."));
}

/// An answer is for the account it was asked of, wherever that now stands in
/// the list; one that is gone ends the change.
#[gpui::test]
fn an_add_in_flight_stays_with_its_account_or_ends(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        demo::account_hooks(host, "codex");
        answer(host, |_| None);
        host.answer(cmd::CHANGE_ACCOUNT_HOOK, saved());
        host.defer(cmd::ACCOUNT_HOOK_EFFECTS);
    });
    let effects = || Ok(json!({ "status": "effects", "effects": { "hooks": [] } }));
    let begin = |f: &mut Fixture<'_>| {
        hooks_act(f, "add", "");
        hooks_act(f, "account", "codex/main");
        hooks_act(f, "event", "Stop");
        hooks_act(f, "command", "done.sh");
        hooks_act(f, "save", "");
    };
    // The accounts before it go: another one has its place now.
    begin(&mut f);
    accounts_are(&mut f, |a| a["name"] != "work");
    assert!(f.host.resolve(cmd::ACCOUNT_HOOK_EFFECTS, effects()));
    f.cx.run_until_parked();
    let sent = f.calls(cmd::CHANGE_ACCOUNT_HOOK);
    assert_eq!((sent.len(), &sent[0]["provider"], &sent[0]["name"]), (1, &json!("codex"), &json!("main")));
    // Itself gone: nothing is written, to it or to any other.
    begin(&mut f);
    accounts_are(&mut f, |a| a["provider"] != "codex");
    assert!(f.host.resolve(cmd::ACCOUNT_HOOK_EFFECTS, effects()));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::CHANGE_ACCOUNT_HOOK).len(), 1);
    let (can_save, said) = hooks_state(&mut f);
    assert!(!can_save && said == "codex/main is no longer here, so nothing was saved.", "{said}");
}

/// A write whose account goes before the answer: whether it was made is not
/// known, and that is what is said.
#[gpui::test]
fn a_write_whose_account_goes_is_not_taken_for_done(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        demo::account_hooks(host, "claude");
        host.defer(cmd::CHANGE_ACCOUNT_HOOK);
    });
    hooks_act(&mut f, "find", "check_command.py");
    hooks_act(&mut f, "edit", "1");
    hooks_act(&mut f, "timeout", "45");
    hooks_act(&mut f, "save", "");
    accounts_are(&mut f, |a| a["name"] != "home");
    assert!(f.host.resolve(cmd::CHANGE_ACCOUNT_HOOK, Err("the core attachment changed; try again".into())));
    f.cx.run_until_parked();
    let (can_save, said) = hooks_state(&mut f);
    assert!(!can_save && said.starts_with("claude/home went away before it answered"), "{said}");
    assert_eq!(f.calls(cmd::CHANGE_ACCOUNT_HOOK).len(), 1);
}

/// The form and the question stay while other accounts come and go. The
/// form's own account gone, its text is there to take along, for another
/// account where the hook is new.
#[gpui::test]
fn a_form_and_a_question_outlast_other_accounts(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        demo::account_hooks(host, "claude");
        host.answer(cmd::CHANGE_ACCOUNT_HOOK, saved());
    });
    let lib = f.library();
    let typed = |f: &mut Fixture<'_>| lib.read_with(f.cx, |v, cx| v.hook_form_text(cx));
    hooks_act(&mut f, "find", "check_command.py");
    hooks_act(&mut f, "edit", "1");
    hooks_act(&mut f, "command", "mine.sh");
    accounts_are(&mut f, |a| a["name"] != "work");
    assert_eq!(typed(&mut f), Some(("mine.sh".into(), None)));
    assert!(hooks_state(&mut f).0);
    hooks_act(&mut f, "save", "");
    assert_eq!(f.calls(cmd::CHANGE_ACCOUNT_HOOK)[0]["name"], "home");
    // A question.
    hooks_act(&mut f, "find", "check_command.py");
    hooks_act(&mut f, "remove", "0");
    accounts_are(&mut f, |_| true);
    assert!(hooks_question(&mut f).is_some_and(|text| text.contains("The other accounts keep theirs.")));
    accounts_are(&mut f, |a| a["name"] != "home");
    assert!(hooks_question(&mut f).is_none());
    assert_eq!(hooks_state(&mut f).1, "claude/home is no longer here, so nothing was removed.");
    // A form of its own account.
    hooks_act(&mut f, "add", "");
    hooks_act(&mut f, "event", "Stop");
    hooks_act(&mut f, "command", "new.sh");
    accounts_are(&mut f, |a| a["name"] == "home");
    let (text, held) = typed(&mut f).expect("what was typed is still there");
    assert_eq!(text, "new.sh");
    assert!(held.is_some_and(|why| why.starts_with("claude/work is no longer here, so this cannot be saved.")));
    assert!(!hooks_state(&mut f).0);
    hooks_act(&mut f, "account", "claude/home");
    assert!(hooks_state(&mut f).0);
    hooks_act(&mut f, "save", "");
    let sent = f.calls(cmd::CHANGE_ACCOUNT_HOOK);
    assert_eq!((sent.len(), &sent[1]["name"], &sent[1]["change"]["hook"]["command"]), (2, &json!("home"), &json!("new.sh")));
    // One that is the last to have a hook leaves no others to speak of.
    hooks_act(&mut f, "find", "check_command.py");
    hooks_act(&mut f, "remove", "0");
    assert!(hooks_question(&mut f).is_some_and(|text| !text.contains("other accounts")));
}

/// An environment that comes back on another connection is the same account:
/// the form goes on with it, on the file as it then is.
#[gpui::test]
fn a_form_follows_its_account_to_a_new_connection(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "dev-box", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_folder_scope_overview());
    guest.answer(cmd::EDIT_ACCOUNT_IDENTITY, json!({ "path": "", "id": "f00d:01" }));
    guest.answer(cmd::CHANGE_ACCOUNT_HOOK, saved());
    answer(&guest, |_| None);
    let lib = f.library();
    hooks_act(&mut f, "add", "");
    let (offered, _) = lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx));
    let name = offered.iter().find(|n| n.starts_with("claude") && n.ends_with(" in dev-box")).expect("an account there").clone();
    hooks_act(&mut f, "account", &name);
    hooks_act(&mut f, "event", "Stop");
    hooks_act(&mut f, "command", "there.sh");
    answer(&guest, |_| Some(json!([file("settings.json", vec![], json!({ "revision": "later" }))])));
    guest.reconnect(2);
    let up = json!({ "state": "up", "core": crate::demo::core(), "revision": 2 });
    f.mailbox.local(crate::Host::binding(&*guest).target, crate::event::CORE_STATE, up);
    f.cx.run_until_parked();
    assert_eq!(lib.read_with(f.cx, |v, cx| v.hook_form_text(cx)), Some(("there.sh".into(), None)));
    hooks_act(&mut f, "save", "");
    let sent = guest.calls_of(cmd::CHANGE_ACCOUNT_HOOK);
    assert!(!sent.is_empty(), "{:?} {name}", hooks_state(&mut f));
    assert_eq!((sent.len(), &sent[0]["revision"]), (1, &json!("later")));
    assert!(f.calls(cmd::CHANGE_ACCOUNT_HOOK).is_empty());
}

/// Deleted and made again under its name, an account is another folder: what
/// was typed for the first is not written to it unasked.
#[gpui::test]
fn a_form_is_not_saved_to_another_folder_of_the_same_name(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::EDIT_ACCOUNT_IDENTITY, json!({ "path": "", "id": "f00d:01" }));
        answer(host, |_| None);
        host.answer(cmd::CHANGE_ACCOUNT_HOOK, saved());
        host.defer(cmd::ACCOUNT_HOOK_EFFECTS);
    });
    let lib = f.library();
    hooks_act(&mut f, "add", "");
    hooks_act(&mut f, "account", "codex/main");
    hooks_act(&mut f, "event", "Stop");
    hooks_act(&mut f, "command", "done.sh");
    let id = |f: &Fixture<'_>, id: &str| f.host.answer(cmd::EDIT_ACCOUNT_IDENTITY, json!({ "path": "", "id": id }));
    // Gone and back as it was, the form goes on.
    accounts_are(&mut f, |a| a["provider"] != "codex");
    accounts_are(&mut f, |_| true);
    assert!(hooks_state(&mut f).0);
    // On its way to the first folder, a change stays bound to that one.
    hooks_act(&mut f, "save", "");
    accounts_are(&mut f, |a| a["provider"] != "codex");
    id(&f, "f00d:02");
    accounts_are(&mut f, |_| true);
    assert!(f.host.resolve(cmd::ACCOUNT_HOOK_EFFECTS, Ok(json!({ "status": "effects", "effects": { "hooks": [] } }))));
    f.cx.run_until_parked();
    let sent = f.calls(cmd::CHANGE_ACCOUNT_HOOK);
    assert_eq!((sent.len(), &sent[0]["accountId"]), (1, &json!("f00d:01")), "the core refuses it");
    // The same while nothing is on its way.
    hooks_act(&mut f, "add", "");
    hooks_act(&mut f, "command", "new.sh");
    hooks_act(&mut f, "event", "Stop");
    assert!(hooks_state(&mut f).0);
    let on = lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx)).1;
    let (provider, name) = on.split_once('/').unwrap();
    accounts_are(&mut f, |a| a["provider"] != provider || a["name"] != name);
    id(&f, "f00d:03");
    accounts_are(&mut f, |_| true);
    let (can_save, said) = hooks_state(&mut f);
    assert!(!can_save && said == format!("{on} has another folder now, so this cannot be saved there."), "{said}");
    assert_eq!(lib.read_with(f.cx, |v, cx| v.hook_form_text(cx)).unwrap().0, "new.sh");
    // Picked again, it is the account that is meant.
    hooks_act(&mut f, "account", &on);
    assert!(hooks_state(&mut f).0);
    hooks_act(&mut f, "save", "");
    assert_eq!(f.calls(cmd::CHANGE_ACCOUNT_HOOK)[1]["accountId"], "f00d:03");
}

/// A file that cannot be read, or is read in part, says so wherever its
/// hooks are looked for.
#[cfg(debug_assertions)]
#[gpui::test]
fn a_broken_or_cut_file_is_told_everywhere(cx: &mut TestAppContext) {
    const BROKEN: &str = "settings.json does not parse (line 3, column 1). Correct the file itself first.";
    let mut f = open_as(cx, |host| {
        answer(host, |name| match name {
            "work" => Some(json!([file("settings.json", vec![], json!({ "error": BROKEN }))])),
            "home" => Some(json!([file("settings.json", vec![hook("Stop", "one.sh", json!({}))], json!({ "cut": true }))])),
            _ => None,
        });
    });
    roomy(&mut f);
    let lib = f.library();
    assert!(f.cx.debug_bounds("lib-hooks-unlisted").is_some());
    let cut = "settings.json has more hooks than Luna lists. Open the file to see the rest.";
    let fix = to_fix(&mut f);
    assert!(fix.contains(&("claude/work".into(), BROKEN.into())) && fix.contains(&("claude/home".into(), cut.into())), "{fix:?}");
    // The hook's own page, for the copies of that account.
    hooks_act(&mut f, "find", "one.sh");
    assert!(f.cx.debug_bounds("lib-hooks-trouble").is_some());
    // New goes to the first account that can take one.
    hooks_act(&mut f, "add", "");
    let (offered, on) = lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx));
    assert!(offered.contains(&"claude/work".to_owned()) && on == "claude/home", "{offered:?} {on}");
    hooks_act(&mut f, "account", "claude/work");
    assert_eq!(lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx)).1, "claude/home", "its file cannot take one");
    hooks_act(&mut f, "back", "");
    // Check a session, and the account's page.
    lib.update(f.cx, |v, cx| assert!(v.drive_check("claude/work", cx)));
    f.cx.run_until_parked();
    let note = lib.read_with(f.cx, |v, cx| v.checked_hook_note(cx)).unwrap();
    assert!(note.contains("does not parse"), "{note}");
    f.select(&lib, Sel::HooksOf(Target::ThisPc, AccountRef { provider: Provider::Claude, name: "work".into() }));
    assert_eq!(said(&mut f), "Luna cannot tell which hooks claude/work has.");
    assert!(f.cx.debug_bounds("lib-hooks-trouble").is_some());
    // What tells to correct a file opens that file, and says why it did not.
    f.host.fail(crate::cmd::OPEN_TEXT_FILE_EDITOR, Some("no editor"));
    press(&mut f, "lib-hooks-open-0");
    let opened = f.calls(crate::cmd::OPEN_TEXT_FILE_EDITOR);
    let path = std::path::Path::new("C:\\Users\\me\\luna-accounts\\anthropic\\work").join("settings.json");
    assert_eq!(opened, [json!({ "path": path.to_string_lossy() })]);
    lib.update(f.cx, |v, cx| assert!(v.drive_check("claude/work", cx)));
    f.cx.run_until_parked();
    let note = lib.read_with(f.cx, |v, cx| v.checked_hook_note(cx)).unwrap();
    assert!(note.contains("no editor"), "{note}");
    press(&mut f, "lib-check-open-0");
    assert_eq!(f.calls(crate::cmd::OPEN_TEXT_FILE_EDITOR).len(), 2);
}

/// **Edit it in Accounts** leads to the page of that very account, asks before
/// it drops a form, and where the account is gone says so.
#[cfg(debug_assertions)]
#[gpui::test]
fn edit_it_in_accounts_leads_to_that_account(cx: &mut TestAppContext) {
    const BROKEN: &str = "settings.json does not parse (line 3, column 1). Correct the file itself first.";
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "dev-box", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_folder_scope_overview());
    answer(&guest, |_| None);
    roomy(&mut f);
    let lib = f.library();
    hooks_act(&mut f, "add", "");
    let offered = lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx)).0;
    let name = offered.iter().rfind(|n| n.starts_with("claude") && n.ends_with(" in dev-box")).expect("an account there").clone();
    hooks_act(&mut f, "account", &name);
    hooks_act(&mut f, "command", "there.sh");
    answer(&guest, |_| Some(json!([file("settings.json", vec![], json!({ "error": BROKEN }))])));
    guest.reconnect(2);
    let up = json!({ "state": "up", "core": crate::demo::core(), "revision": 2 });
    f.mailbox.local(crate::Host::binding(&*guest).target, crate::event::CORE_STATE, up);
    f.cx.run_until_parked();

    press(&mut f, "lib-hook-form-open-0");
    assert_eq!(f.open().map(|open| open.panel()), Some(Panel::Library), "it asks first");
    press(&mut f, "lib-ask-no");
    assert_eq!(lib.read_with(f.cx, |v, cx| v.hook_form_text(cx)).unwrap().0, "there.sh");
    let account = name.strip_suffix(" in dev-box").unwrap();
    let listed = |name: &str| json!({ "provider": "claude", "name": name, "path": format!("/home/agent/accounts/{name}") });
    guest.answer(cmd::LIST_ACCOUNTS, json!([listed("first"), listed(account.strip_prefix("claude/").unwrap())]));
    press(&mut f, "lib-hook-form-open-0");
    press(&mut f, "lib-ask-yes");
    let panel = |f: &mut Fixture<'_>| match f.open() {
        Some(Open::Accounts(v)) => v,
        _ => panic!("Accounts is up"),
    };
    let there = panel(&mut f);
    let page = there.read_with(f.cx, |v, cx| v.page_named(cx));
    assert_eq!(page, Some(format!("{account} on dev-box")));
    assert!(there.read_with(f.cx, |v, _| v.lates_said().is_empty()));

    let gone = AccountRef { provider: Provider::Claude, name: "gone".into() };
    let target = crate::Host::binding(&*guest).target;
    f.cx.update(|window, cx| crate::panels::open_account(target, &gone, window, cx));
    f.cx.run_until_parked();
    let said = there.read_with(f.cx, |v, _| v.lates_said().join(" "));
    assert!(said.starts_with("claude/gone on dev-box is not here now: ") && said.ends_with("Choose the account to edit."), "{said}");
}

/// With a config.toml that does not parse Codex exits, so the hooks beside it
/// run no more than anything else reaches a session.
#[gpui::test]
fn nothing_reaches_a_session_that_codex_does_not_start(cx: &mut TestAppContext) {
    const BROKEN: &str = "config.toml does not parse (line 3, column 1). Correct the file itself first.";
    let mut f = open_as(cx, |host| {
        answer(host, |name| {
            let broken = json!({ "error": BROKEN, "stopsCli": true });
            let beside = vec![hook("Stop", "beside.sh", json!({})), hook("Stop", "gone.sh", json!({ "missing": "/gone.sh" }))];
            (name == "main").then(|| json!([file("config.toml", vec![], broken), file("hooks.json", beside, json!({}))]))
        });
    });
    let lib = f.library();
    let answers = |f: &mut Fixture<'_>, check: &str| {
        lib.update(f.cx, |v, cx| assert!(v.drive_check(check, cx)));
        lib.read_with(f.cx, |v, cx| v.checked_answers(cx))
    };
    assert!(answers(&mut f, "claude/work").iter().any(|(_, gets, _)| *gets), "Claude Code starts");
    hooks_act(&mut f, "find", "beside.sh");
    assert_eq!(said(&mut f), "Runs nowhere now. On codex/main: Codex does not start with its config.toml.");
    let listed = lib.read_with(f.cx, |v, cx| v.listed(cx));
    for name in ["beside.sh", "gone.sh"] {
        assert!(listed.contains(&(name.into(), "codex/main · Codex does not start".into())), "{listed:?}");
    }
    // Once, for the file.
    let told = format!("{BROKEN} Codex does not start until then.");
    let fix: Vec<_> = to_fix(&mut f).into_iter().filter(|(name, _)| name == "codex/main").collect();
    assert_eq!(fix, [("codex/main".to_owned(), told.clone())]);
    let all = answers(&mut f, "codex/main lead");
    assert!(all.iter().all(|(_, gets, _)| !gets), "{all:?}");
    let why = |name: &str| all.iter().find(|(n, ..)| n == name).map(|(_, _, why)| why.as_str());
    for name in ["beside.sh", "role-lead", "main"] {
        assert_eq!(why(name), Some("Codex does not start with its config.toml"), "{name}");
    }
    let note = lib.read_with(f.cx, |v, cx| v.checked_hook_note(cx));
    assert_eq!(note, Some(format!("No session starts on codex/main. {told}")));
}

/// `hooks` off in config.toml stops those of hooks.json as well.
#[gpui::test]
fn hooks_off_in_the_config_are_off_in_hooks_json_too(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        answer(host, |name| {
            (name == "main").then(|| {
                json!([
                    file("config.toml", vec![hook("Stop", "here.sh", json!({}))], json!({ "off": true })),
                    file("hooks.json", vec![hook("Stop", "beside.sh", json!({}))], json!({})),
                ])
            })
        });
    });
    let lib = f.library();
    for name in ["here.sh", "beside.sh"] {
        hooks_act(&mut f, "find", name);
        assert_eq!(said(&mut f), "Runs nowhere now. On codex/main: all hooks are turned off.", "{name}");
        let listed = lib.read_with(f.cx, |v, cx| v.listed(cx));
        assert!(listed.contains(&(name.into(), "codex/main · hooks turned off".into())), "{listed:?}");
    }
    // Only what is not plainly meant so is to be fixed, once for the file.
    let fix = to_fix(&mut f);
    let hooks: Vec<_> = fix.iter().filter(|(_, text)| text.contains("ooks")).collect();
    let told = "Hooks are turned off in config.toml, and that turns off those in hooks.json too.";
    assert_eq!(hooks, [&("codex/main".to_owned(), told.to_owned())]);
    lib.update(f.cx, |v, cx| assert!(v.drive_check("codex/main", cx)));
    let answers = lib.read_with(f.cx, |v, cx| v.checked_answers(cx));
    let beside = answers.iter().find(|(name, ..)| name == "beside.sh").unwrap();
    assert_eq!((beside.1, beside.2.as_str()), (false, "All hooks of the account are turned off"));
}

/// Accounts' Hooks on an account with none stays with it, and a new hook is
/// for it.
#[gpui::test]
fn an_account_without_hooks_keeps_its_own_page(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        answer(host, |name| settings(vec![hook("Stop", "one.sh", json!({}))]).filter(|_| name == "work"));
    });
    let lib = from_accounts(&mut f, 1);
    let home = AccountRef { provider: Provider::Claude, name: "home".into() };
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::HooksOf(Target::ThisPc, home)));
    assert_eq!(said(&mut f), "claude/home has no hooks yet.");
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_hook("add", "", window, cx)));
    f.cx.run_until_parked();
    assert_eq!(lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx)).1, "claude/home");
    // From one that has some, New is for that one too, until another is picked.
    f.escape();
    f.escape();
    f.cx.run_until_parked();
    let lib = from_accounts(&mut f, 1);
    f.host.respond(cmd::ACCOUNT_HOOKS, |args| {
        let runs = format!("{}.sh", args["name"].as_str().unwrap());
        json!([file("settings.json", vec![hook("Stop", &runs, json!({}))], json!({}))])
    });
    drop(lib);
    f.escape();
    f.cx.run_until_parked();
    let lib = from_accounts(&mut f, 1);
    assert!(matches!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Hook(key)) if key.contains("home.sh")));
    let on = |f: &mut Fixture<'_>| {
        lib.update_in(f.cx, |v, window, cx| assert!(v.drive_hook("add", "", window, cx)));
        f.cx.run_until_parked();
        let on = lib.read_with(f.cx, |v, cx| v.hook_form_accounts(cx)).1;
        lib.update_in(f.cx, |v, window, cx| assert!(v.drive_hook("back", "", window, cx)));
        on
    };
    assert_eq!(on(&mut f), "claude/home");
    f.select(&lib, Sel::Instructions("main".into()));
    assert_eq!(on(&mut f), "claude/work");
}

/// Files change outside Luna: the page reads them again.
#[cfg(debug_assertions)]
#[gpui::test]
fn the_page_reads_the_hooks_again(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        answer(host, |name| settings(vec![hook("Stop", "one.sh", json!({}))]).filter(|_| name == "work"));
    });
    roomy(&mut f);
    hooks_act(&mut f, "find", "one.sh");
    answer(&f.host, |name| settings(vec![hook("Stop", "two.sh", json!({}))]).filter(|_| name == "work"));
    press(&mut f, "lib-hook-reload");
    let listed = f.library().read_with(f.cx, |v, cx| v.listed(cx));
    assert!(listed.iter().any(|(name, _)| name == "two.sh") && !listed.iter().any(|(name, _)| name == "one.sh"), "{listed:?}");
}

/// A skill of the account's own in the way is one thing to fix, not two.
#[gpui::test]
fn what_an_account_has_of_its_own_is_told_once(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let mut o = demo::overview();
        o["places"] = json!([{ "dest": "E:\\Accounts\\work\\skills\\review", "status": "taken", "problem": null, "skill": "review",
            "instructions": null, "target": { "kind": "account", "provider": "claude", "name": "work" } }]);
        for skill in o["skills"].as_array_mut().unwrap().iter_mut().filter(|s| s["name"] == "review") {
            skill["accounts"] = json!(["all"]);
        }
        host.answer(cmd::LIBRARY_OVERVIEW, o);
    });
    let about: Vec<_> = to_fix(&mut f).into_iter().filter(|(name, _)| name == "review").collect();
    assert_eq!(about.len(), 1, "{about:?}");
    assert!(about[0].1.contains("a skill of its own"), "{about:?}");
}
