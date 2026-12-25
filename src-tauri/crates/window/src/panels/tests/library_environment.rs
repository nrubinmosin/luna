#![cfg(debug_assertions)]

use super::{accounts_targets::add, *};
use crate::Host;

/// The library on the page of `review`, in a window with room for all of it.
fn review(f: &mut Fixture<'_>) -> Entity<LibraryPanel> {
    roomy(f);
    let lib = f.library();
    f.select(&lib, Sel::Skill("review".into()));
    lib
}

fn rule(f: &mut Fixture<'_>, env: &str, path: Option<&str>) {
    let lib = f.library();
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_rule(env, path, window, cx)));
    f.cx.run_until_parked();
}

#[gpui::test]
fn library_environment_folder_choices_go_through_their_own_attachment(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    let (_, second) = add(&mut f, "z-lab", 'c', "up");
    let overview = demo::guest_folder_scope_overview();
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, overview.clone());
    guest.answer(cmd::LIBRARY_SET_FOLDER_SKILL, overview.clone());
    let mut second_overview = overview;
    second_overview["accounts"][0]["name"] = json!("lab");
    second.answer(cmd::LIBRARY_FOLDER_OVERVIEW, second_overview.clone());
    second.answer(cmd::LIBRARY_SET_FOLDER_SKILL, second_overview);
    review(&mut f);
    // This PC's two folders, then each environment's.
    rule(&mut f, "work", Some(demo::GUEST_REPO));
    assert!(f.cx.debug_bounds("lib-rule-claude-guest-work").is_some());
    assert!(f.cx.debug_bounds("lib-rule-claude-work").is_none(), "only the accounts where the folder is");
    press(&mut f, "lib-rule-same-3");
    let given_up = [json!({"path": demo::GUEST_REPO, "skill": "review", "accounts": null})];
    assert_eq!(guest.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL), given_up);
    assert!(f.calls(cmd::LIBRARY_SET_FOLDER_SKILL).is_empty());
    assert!(second.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL).is_empty());
    rule(&mut f, "z-lab", Some(demo::GUEST_REPO));
    assert!(f.cx.debug_bounds("lib-rule-claude-lab").is_some());
    press(&mut f, "lib-rule-same-5");
    assert_eq!(second.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL), given_up);
    assert_eq!(guest.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL).len(), 1);
    // The accounts themselves are This PC's to choose.
    press(&mut f, "lib-acc-claude-work");
    assert_eq!(f.calls(cmd::LIBRARY_SET_ACCOUNTS).len(), 1);
    assert!(guest.calls_of(cmd::LIBRARY_SET_ACCOUNTS).is_empty());
    assert!(second.calls_of(cmd::LIBRARY_SET_ACCOUNTS).is_empty());
}

#[gpui::test]
fn library_environment_tells_stopped_connecting_and_older_apart_and_leaves_them_be(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, old) = add(&mut f, "old", 'b', "up");
    old.fail(cmd::LIBRARY_FOLDER_OVERVIEW, Some("the core has no command library_folder_overview"));
    let (_, starting) = add(&mut f, "starting", 'c', "starting");
    let (_, stopped) = add(&mut f, "stopped", 'd', "stopped");
    let lib = review(&mut f);
    assert_eq!(
        lib.read_with(f.cx, |v, cx| v.unread_envs(cx)),
        [("old".to_owned(), "needs an update"), ("starting".into(), "is connecting"), ("stopped".into(), "is stopped")]
    );
    for selector in ["lib-rules-start-old", "lib-rules-start-starting"] {
        assert!(f.cx.debug_bounds(selector).is_none(), "{selector}");
    }
    assert!(f.cx.debug_bounds("lib-rules-start-stopped").is_some(), "the one a click brings back");
    lib.update(f.cx, |v, cx| assert!(v.drive_check("at=old", cx)));
    f.cx.run_until_parked();
    assert!(f.cx.debug_bounds("lib-check-unread").is_some());
    for guest in [&old, &starting, &stopped] {
        assert!(guest.calls_of(cmd::LIBRARY_SET_FOLDER).is_empty());
        assert!(guest.calls_of(crate::cmd::FOLDER_CHILDREN).is_empty());
    }
    assert!(starting.calls_of(cmd::LIBRARY_FOLDER_OVERVIEW).is_empty());
    assert!(stopped.calls_of(cmd::LIBRARY_FOLDER_OVERVIEW).is_empty());
    assert!(f.calls(cmd::ENVIRONMENT_START).is_empty());
}

#[gpui::test]
fn library_environment_picker_and_late_widen_reply_stay_on_their_original_attachment(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    let overview = demo::guest_folder_scope_overview();
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, overview.clone());
    guest.answer(cmd::LIBRARY_SET_FOLDER, overview.clone());
    guest.answer(crate::cmd::FOLDER_CHILDREN, json!({"path":demo::GUEST_REPO,"parent":demo::GUEST_PROJECT,"entries":[],"next":null}));
    guest.defer(cmd::LIBRARY_WIDEN_FOLDER);
    let lib = review(&mut f);
    rule(&mut f, "work", None);
    press(&mut f, "guest-folder-current");
    assert_eq!(guest.calls_of(cmd::LIBRARY_SET_FOLDER), [json!({"path":demo::GUEST_REPO,"listed":true})]);
    assert!(f.calls(cmd::LIBRARY_SET_FOLDER).is_empty());
    assert_eq!(guest.calls_of(crate::cmd::FOLDER_CHILDREN).len(), 1);
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_group("folders", window, cx)));
    f.cx.run_until_parked();
    press(&mut f, "lib-folder-widen-3");
    assert_eq!(guest.calls_of(cmd::LIBRARY_WIDEN_FOLDER), [json!({"path":demo::GUEST_REPO})]);
    guest.disconnect();
    f.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"down","revision":2}));
    f.cx.run_until_parked();
    assert!(guest.resolve(cmd::LIBRARY_WIDEN_FOLDER, Ok(json!({"selectedPath":demo::GUEST_PROJECT,"overview":overview}))));
    f.cx.run_until_parked();
    assert!(f.cx.debug_bounds("lib-folder-remove-3").is_none());
    assert!(f.cx.debug_bounds("lib-folder-remove-1").is_some(), "This PC's stay");
    assert!(f.calls(cmd::LIBRARY_WIDEN_FOLDER).is_empty());
}

#[gpui::test]
fn library_environment_retries_a_folder_read_and_refreshes_before_seeding(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    guest.fail(cmd::LIBRARY_FOLDER_OVERVIEW, Some("library lock timed out"));
    let lib = review(&mut f);
    assert_eq!(lib.read_with(f.cx, |v, cx| v.unread_envs(cx)), [("work".to_owned(), "did not answer")]);
    let mut overview = demo::guest_folder_scope_overview();
    overview["folders"][0]["skills"].as_object_mut().unwrap().remove("review");
    overview["folders"][1]["skills"]["review"] = json!([]);
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, overview.clone());
    guest.fail(cmd::LIBRARY_FOLDER_OVERVIEW, None);
    press(&mut f, "lib-rules-start-work");
    assert_eq!(guest.calls_of(cmd::LIBRARY_FOLDER_OVERVIEW).len(), 2);
    overview["folders"][1]["skills"]["review"] = json!(["claude"]);
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, overview.clone());
    guest.answer(cmd::LIBRARY_SET_FOLDER_SKILL, overview);
    rule(&mut f, "work", Some(demo::GUEST_REPO));
    assert_eq!(guest.calls_of(cmd::LIBRARY_FOLDER_OVERVIEW).len(), 3);
    assert_eq!(
        guest.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL),
        [json!({"path":demo::GUEST_REPO,"skill":"review","accounts":["claude"]})],
        "from what the folder over it has now"
    );
    assert!(f.calls(cmd::LIBRARY_SET_FOLDER_SKILL).is_empty());
}

/// A skill that only a folder of an environment gives is said to be there,
/// and its choice is a click away.
#[gpui::test]
fn library_environment_says_which_folder_gives_a_skill_nobody_else_has(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let mut o = demo::overview();
        o["skills"][0]["accounts"] = json!([]);
        o["folders"] = json!([]);
        host.answer(cmd::LIBRARY_OVERVIEW, o);
    });
    let (_, guest) = add(&mut f, "work", 'b', "up");
    let mut overview = demo::guest_folder_scope_overview();
    overview["skills"][0]["accounts"] = json!([]);
    overview["folders"][0]["skills"] = json!({ "review": ["claude/guest-work"] });
    overview["folders"][1]["skills"] = json!({});
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, overview);
    add(&mut f, "lab", 'c', "stopped");
    let lib = review(&mut f);
    let said = lib.read_with(f.cx, |v, cx| v.sentence(cx));
    assert!(said.contains("claude/guest-work") && said.contains("shop-app") && said.contains("work"), "{said}");
    assert!(f.cx.debug_bounds("lib-rules-start-lab").is_some(), "the other one's folders are not known");
    let listed = lib.read_with(f.cx, |v, cx| v.listed(cx)).into_iter().find(|(name, _)| name == "review").unwrap();
    assert!(listed.1.contains("shop-app"), "{listed:?}");
    press(&mut f, "lib-rule-change-1");
    assert!(f.cx.debug_bounds("lib-rule-claude-guest-work").is_some());
}

#[gpui::test]
fn library_environment_skill_rename_carries_attached_rules_and_says_which_may_be_stale(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    let (_, stopped) = add(&mut f, "stopped", 'c', "stopped");
    guest.answer(cmd::LIBRARY_MOVE_FOLDER_RULES, Value::Null);
    f.host.answer(cmd::LIBRARY_RENAME_SKILL, json!({"outcome":"committed","overview":null}));
    let library = f.library().read_with(f.cx, |v, _| v.library.clone());
    library.update(f.cx, |l, cx| l.rename_skill("review", "audit", cx).detach());
    f.cx.run_until_parked();
    assert_eq!(guest.calls_of(cmd::LIBRARY_MOVE_FOLDER_RULES), [json!({"from":"review","to":"audit","provider":null})]);
    assert!(stopped.calls_of(cmd::LIBRARY_MOVE_FOLDER_RULES).is_empty());
    assert!(f.calls(cmd::LIBRARY_MOVE_FOLDER_RULES).is_empty());
    assert!(library.read_with(f.cx, |l, _| l.error.as_deref().is_some_and(|s| s.contains("stopped") && s.contains("old name"))));
}
