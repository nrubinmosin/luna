//! What Library says where Luna's settings do not read, what its questions
//! say, and where the keyboard is once one is answered no. By clicks, which need
//! the selectors of a debug build.

use super::*;

const UNREAD: &str = "Luna's settings cannot be read, so nothing in the library can be changed or laid out. \
                      E:\\Luna\\settings.json: EOF while parsing a value at line 1 column 28";

/// Settings never read are no choice of nobody: the problem is all there is,
/// at once, and nothing is offered but to look again.
#[gpui::test]
fn settings_that_do_not_read_are_said_at_once(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.fail(cmd::LIBRARY_OVERVIEW, Some(UNREAD)));
    let lib = f.library();
    assert!(shown(f.cx, "lib-unreadable"));
    for offer in ["lib-new", "lib-problems", "lib-source-menu", "lib-confirm-layout", "lib-list"] {
        assert!(!shown(f.cx, offer), "{offer}");
    }
    assert!(lib.read_with(f.cx, |v, cx| v.listed(cx).is_empty() && v.sentence(cx).is_empty()));
    assert!(f.calls(cmd::LIBRARY_SYNC).is_empty());
    f.host.fail(cmd::LIBRARY_OVERVIEW, None);
    press(&mut f, "lib-read-again");
    assert!(!shown(f.cx, "lib-unreadable") && !lib.read_with(f.cx, |v, cx| v.listed(cx).is_empty()));
}

/// Settings broken while Luna runs: what was read last is shown, with the
/// problem, and nothing that would write them.
#[gpui::test]
fn the_choices_read_last_cannot_be_changed_while_the_settings_do_not_read(cx: &mut TestAppContext) {
    let mut o = demo::overview();
    o["sourceProblem"] = json!(UNREAD);
    o["settingsUnread"] = json!(true);
    let mut f = open_as(cx, move |host| host.answer(cmd::LIBRARY_OVERVIEW, o));
    roomy(&mut f);
    let lib = f.library();
    assert!(shown(f.cx, "lib-source-problem") && shown(f.cx, "lib-try-again"));
    assert!(!shown(f.cx, "lib-source-change") && !shown(f.cx, "lib-source-default"), "another folder is a setting too");
    f.select(&lib, Sel::Skill("review".into()));
    assert!(!lib.read_with(f.cx, |v, cx| v.sentence(cx)).starts_with("Nobody"));
    press(&mut f, "lib-acc-claude-work");
    press(&mut f, "lib-more");
    press(&mut f, "lib-delete");
    assert!(!lib.read_with(f.cx, |v, _| v.asking()));
    assert!(f.calls(cmd::LIBRARY_SET_ACCOUNTS).is_empty());
    // The way out answers the same: said once, not twice.
    f.host.fail(cmd::LIBRARY_SYNC, Some("E:\\Luna\\settings.json: EOF while parsing"));
    press(&mut f, "lib-more");
    press(&mut f, "lib-try-again");
    assert_eq!(f.calls(cmd::LIBRARY_SYNC).len(), 1);
    assert!(shown(f.cx, "lib-source-problem") && !shown(f.cx, "lib-error"));
}

/// This PC's folders are kept in the same settings: what changes them is as
/// it is only while those read.
#[gpui::test]
fn the_folders_cannot_be_changed_while_the_settings_do_not_read(cx: &mut TestAppContext) {
    for unread in [false, true] {
        let mut o = demo::folder_scope_overview();
        if unread {
            o["sourceProblem"] = json!(UNREAD);
            o["settingsUnread"] = json!(true);
        }
        let mut f = open_as(cx, move |host| {
            for command in [cmd::LIBRARY_OVERVIEW, cmd::LIBRARY_SET_FOLDER, cmd::LIBRARY_SET_FOLDER_SKILL] {
                host.answer(command, o.clone());
            }
            host.answer(cmd::LIBRARY_WIDEN_FOLDER, json!({ "overview": o, "selectedPath": demo::PROJECT_GROUP }));
        });
        roomy(&mut f);
        let lib = f.library();
        f.select(&lib, Sel::Skill("review".into()));
        let wrote = |f: &mut Fixture<'_>, at: &'static str, command: &str, times: usize| {
            press(f, at);
            assert_eq!(f.calls(command).len(), if unread { 0 } else { times }, "{at}, unread: {unread}");
        };
        press(&mut f, "lib-rule-change-1");
        assert_eq!(shown(f.cx, "lib-rule-done"), !unread);
        // One that was open as the settings broke.
        lib.update_in(f.cx, |v, window, cx| assert!(v.drive_rule("pc", Some(demo::PROJECT_REPO), window, cx)));
        f.cx.run_until_parked();
        wrote(&mut f, "lib-rule-claude-work", cmd::LIBRARY_SET_FOLDER_SKILL, 1);
        wrote(&mut f, "lib-rule-same-1", cmd::LIBRARY_SET_FOLDER_SKILL, 2);
        press(&mut f, "lib-add-folder");
        press(&mut f, "lib-rule-new-0");
        if shown(f.cx, "lib-rule-new-0") {
            press(&mut f, "lib-add-folder");
        }
        lib.update_in(f.cx, |v, window, cx| assert!(v.drive_group("folders", window, cx)));
        f.cx.run_until_parked();
        press(&mut f, "lib-folder-add-pc");
        assert_eq!(f.host.desktop.picks.lock().unwrap().len(), if unread { 0 } else { 2 });
        wrote(&mut f, "lib-folder-widen-1", cmd::LIBRARY_WIDEN_FOLDER, 1);
        press(&mut f, "lib-folder-remove-0");
        assert_eq!(shown(f.cx, "lib-ask-yes"), !unread, "it asks, where it can do it");
        if !unread {
            press(&mut f, "lib-ask-yes");
        }
        assert_eq!(f.calls(cmd::LIBRARY_SET_FOLDER).len(), usize::from(!unread));
    }
}

/// Remove takes a folder's choices with it, so it asks where there are any,
/// and says of how many skills; a folder with none goes at once.
#[gpui::test]
fn removing_a_folder_asks_when_it_has_choices(cx: &mut TestAppContext) {
    let mut o = demo::folder_scope_overview();
    o["folders"].as_array_mut().unwrap().push(json!({ "path": "E:\\Projects\\Plain", "found": true, "skills": {} }));
    let mut f = open_as(cx, move |host| {
        host.answer(cmd::LIBRARY_OVERVIEW, o.clone());
        host.answer(cmd::LIBRARY_SET_FOLDER, o);
    });
    roomy(&mut f);
    let lib = f.library();
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_group("folders", window, cx)));
    f.cx.run_until_parked();
    let asked = |f: &mut Fixture<'_>| lib.read_with(f.cx, |v, _| v.asked_of_folder());
    let removed = |f: &Fixture<'_>| f.calls(cmd::LIBRARY_SET_FOLDER);
    let mut said = Vec::new();
    for at in ["lib-folder-remove-0", "lib-folder-remove-1", "lib-folder-remove-2"] {
        press(&mut f, at);
        let Some(lines) = asked(&mut f) else { continue };
        said.push((lines[0].clone(), lines[1].clone()));
        press(&mut f, "lib-ask-no");
        assert!(asked(&mut f).is_none());
    }
    said.sort();
    assert_eq!(
        said,
        [
            (demo::PROJECT_GROUP.to_owned(), "1 skill loses the choice you made for it here: review.".to_owned()),
            (demo::PROJECT_REPO.to_owned(), "2 skills lose the choices you made for them here: release and review.".to_owned()),
        ]
    );
    assert_eq!(removed(&f), [json!({ "path": "E:\\Projects\\Plain", "listed": false })], "Cancel keeps the others");
}

/// Whatever tells the person to correct Luna's settings file opens it, and
/// says so where it does not open.
#[gpui::test]
fn the_settings_file_that_does_not_read_opens_from_the_library(cx: &mut TestAppContext) {
    // Read once before it broke, and never read.
    for before in [true, false] {
        let mut o = demo::overview();
        o["sourceProblem"] = json!(UNREAD);
        o["settingsUnread"] = json!(true);
        let mut f = open_as(cx, move |host| match before {
            true => host.answer(cmd::LIBRARY_OVERVIEW, o),
            false => host.fail(cmd::LIBRARY_OVERVIEW, Some(UNREAD)),
        });
        roomy(&mut f);
        assert!(f.mailbox.event(crate::event::SETTINGS_UNREAD, crate::demo::settings_unread()));
        f.cx.run_until_parked();
        let lib = f.library();
        assert_eq!(shown(f.cx, "lib-unreadable"), !before);
        f.host.fail(crate::cmd::OPEN_TEXT_FILE_EDITOR, Some("no editor"));
        press(&mut f, "lib-settings-open");
        assert_eq!(f.calls(crate::cmd::OPEN_TEXT_FILE_EDITOR), [json!({ "path": crate::demo::settings_unread()["path"] })]);
        assert_eq!(lib.read_with(f.cx, |v, cx| v.not_opened(cx)), " The file did not open: no editor");
    }
}

/// Unsaved text kept by Cancel or Esc is typed on, and saved, with no click.
#[gpui::test]
fn the_editor_has_the_keyboard_after_its_question_is_canceled(cx: &mut TestAppContext) {
    let mut f = open(cx);
    roomy(&mut f);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    f.type_in_editor(&lib, "One ");
    let text = |f: &mut Fixture<'_>| lib.read_with(f.cx, |v, cx| v.editor.clone().unwrap().read(cx).text(cx));
    for (typed, cancel) in [("two ", true), ("three ", false)] {
        // The row takes the keyboard as it is clicked.
        press(&mut f, "lib-skill-draft");
        assert!(lib.read_with(f.cx, |v, _| v.asking_discard()));
        if cancel {
            press(&mut f, "lib-ask-no");
        } else {
            f.escape();
        }
        assert!(!lib.read_with(f.cx, |v, _| v.asking()));
        f.cx.simulate_input(typed);
        f.cx.run_until_parked();
        assert!(text(&mut f).contains(typed), "{typed}: {}", text(&mut f));
    }
    assert!(text(&mut f).contains("One two three "));
    f.cx.simulate_keystrokes(&crate::keys::primary_chord("s"));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_WRITE_CHECKED).len(), 1);
}

/// The hook form after its question likewise.
#[gpui::test]
fn the_hook_form_has_the_keyboard_after_its_question_is_canceled(cx: &mut TestAppContext) {
    let mut f = hooks_of(cx, "codex", "main");
    let effect = json!({ "event": "Stop", "runs": "b.sh", "own": false, "fate": "off" });
    f.host.answer(cmd::ACCOUNT_HOOK_EFFECTS, json!({ "status": "effects", "effects": { "hooks": [effect] } }));
    let lib = f.library();
    hooks_act(&mut f, "find", "check_secrets.py");
    hooks_act(&mut f, "edit", "0");
    hooks_act(&mut f, "command", "other.sh");
    hooks_act(&mut f, "save", "");
    assert!(hooks_question(&mut f).is_some());
    press(&mut f, "lib-hook-no");
    assert!(hooks_question(&mut f).is_none());
    f.cx.simulate_input("x");
    f.cx.run_until_parked();
    let text = lib.read_with(f.cx, |v, cx| v.hook_form_text(cx)).unwrap().0;
    assert!(text.contains('x'), "{text}");
}

/// The question before a file goes from added to main names no account as
/// getting it that keeps a main file of its own.
#[gpui::test]
fn the_question_on_who_gets_a_file_knows_the_accounts_own_files(cx: &mut TestAppContext) {
    let mut o = demo::overview();
    let who = ["claude/work", "claude/home", "codex/main"];
    let file = o["instructions"].as_array_mut().unwrap().iter_mut().find(|i| i["name"] == "terse").unwrap();
    file["accounts"] = json!(who);
    file["perSession"] = json!(true);
    file["audience"] = json!(["lead", "helper"]);
    o["audienceChanges"] = json!({ "terse": { "before": who, "after": who, "competing": {}, "refusal": null } });
    o["foundInstructions"] = json!([{ "dest": "E:\\a\\AGENTS.md", "target": { "kind": "account", "provider": "codex", "name": "main" } }]);
    let mut f = open_as(cx, move |host| host.answer(cmd::LIBRARY_OVERVIEW, o));
    roomy(&mut f);
    let lib = f.library();
    f.select(&lib, Sel::Instructions("terse".into()));
    press(&mut f, "lib-audience-chat");
    let text = lib.read_with(f.cx, |v, _| v.audience_question()).expect("the question is up");
    assert_eq!(
        text,
        "Now: Added for leads and helpers on claude/work, claude/home and codex/main.\n\
         After: The main file (CLAUDE.md or AGENTS.md) of claude/work and claude/home.\n\
         codex/main keeps reading its own AGENTS.md instead."
    );
}
