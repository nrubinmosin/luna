#![cfg(debug_assertions)]

use super::{accounts_targets::add, *};
use crate::Host;

fn roomy(f: &mut Fixture<'_>) {
    f.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(900.)));
}

#[gpui::test]
fn library_environment_where_groups_paths_and_routes_folder_settings(cx: &mut TestAppContext) {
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
    roomy(&mut f);
    f.library();
    press(&mut f, "lib-where");
    assert!(f.cx.debug_bounds("lib-where-group-1").is_some(), "This PC");
    assert!(f.cx.debug_bounds("lib-where-group-4").is_some(), "work");
    press(&mut f, "lib-where-5");
    assert!(f.cx.debug_bounds("lib-scope-claude/guest-work").is_some());
    assert!(f.cx.debug_bounds("lib-scope-claude/work").is_none());
    assert!(f.cx.debug_bounds("lib-place-new-skill").is_none());
    assert!(f.cx.debug_bounds("lib-entry-skill-review").is_none());
    press(&mut f, "lib-folder-set-skill-review");
    assert_eq!(guest.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL), [json!({"path": demo::GUEST_REPO, "skill":"review", "accounts":null})]);
    assert!(f.calls(cmd::LIBRARY_SET_FOLDER_SKILL).is_empty());
    assert!(second.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL).is_empty());
    press(&mut f, "lib-where");
    press(&mut f, "lib-where-8");
    assert!(f.cx.debug_bounds("lib-scope-claude/lab").is_some());
    press(&mut f, "lib-folder-set-skill-review");
    assert_eq!(second.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL), [json!({"path": demo::GUEST_REPO, "skill":"review", "accounts":null})]);
    assert_eq!(guest.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL).len(), 1);
    press(&mut f, "lib-where");
    press(&mut f, "lib-where-0");
    assert!(f.cx.debug_bounds("lib-scope-claude/work").is_some());
    press(&mut f, "lib-place-skill-review");
    assert_eq!(f.calls(cmd::LIBRARY_SET_ACCOUNTS).len(), 1);
    assert!(guest.calls_of(cmd::LIBRARY_SET_ACCOUNTS).is_empty());
    assert!(second.calls_of(cmd::LIBRARY_SET_ACCOUNTS).is_empty());
}

#[gpui::test]
fn library_environment_where_keeps_stopped_connecting_and_older_groups_inert(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, old) = add(&mut f, "old", 'b', "up");
    old.fail(cmd::LIBRARY_FOLDER_OVERVIEW, Some("the core has no command library_folder_overview"));
    let (_, starting) = add(&mut f, "starting", 'c', "starting");
    let (_, stopped) = add(&mut f, "stopped", 'd', "stopped");
    roomy(&mut f);
    f.library();
    press(&mut f, "lib-where");
    for selector in ["lib-where-group-4", "lib-where-group-5", "lib-where-group-6"] {
        assert!(f.cx.debug_bounds(selector).is_some(), "{selector}");
    }
    assert!(f.cx.debug_bounds("lib-where-7").is_none(), "each unavailable group has one status row");
    press(&mut f, "lib-where-4");
    assert_eq!(old.calls_of(cmd::LIBRARY_FOLDER_OVERVIEW).len(), 1);
    for guest in [old, starting.clone(), stopped.clone()] {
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
    roomy(&mut f);
    f.library();
    press(&mut f, "lib-where");
    press(&mut f, "lib-where-6");
    press(&mut f, "guest-folder-current");
    assert_eq!(guest.calls_of(cmd::LIBRARY_SET_FOLDER), [json!({"path":demo::GUEST_REPO,"listed":true})]);
    assert!(f.calls(cmd::LIBRARY_SET_FOLDER).is_empty());
    assert_eq!(guest.calls_of(crate::cmd::FOLDER_CHILDREN).len(), 1);
    press(&mut f, "lib-folder-widen");
    assert_eq!(guest.calls_of(cmd::LIBRARY_WIDEN_FOLDER), [json!({"path":demo::GUEST_REPO})]);
    guest.disconnect();
    f.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"down","revision":2}));
    f.cx.run_until_parked();
    assert!(guest.resolve(cmd::LIBRARY_WIDEN_FOLDER, Ok(json!({"selectedPath":demo::GUEST_PROJECT,"overview":overview}))));
    f.cx.run_until_parked();
    assert!(f.cx.debug_bounds("lib-folder-remove").is_none());
    assert!(f.cx.debug_bounds("lib-scope-claude/work").is_some());
    assert!(f.calls(cmd::LIBRARY_WIDEN_FOLDER).is_empty());
}

#[gpui::test]
fn library_environment_retries_a_folder_read_and_refreshes_before_seeding(cx: &mut TestAppContext) {
    let mut f = open(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    guest.fail(cmd::LIBRARY_FOLDER_OVERVIEW, Some("library lock timed out"));
    roomy(&mut f);
    f.library();
    press(&mut f, "lib-where");
    let mut overview = demo::guest_folder_scope_overview();
    overview["folders"][0]["skills"].as_object_mut().unwrap().remove("review");
    overview["folders"][1]["skills"]["review"] = json!([]);
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, overview.clone());
    guest.fail(cmd::LIBRARY_FOLDER_OVERVIEW, None);
    press(&mut f, "lib-where-4");
    assert_eq!(guest.calls_of(cmd::LIBRARY_FOLDER_OVERVIEW).len(), 2);
    press(&mut f, "lib-where-5");
    overview["folders"][1]["skills"]["review"] = json!(["all"]);
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, overview.clone());
    guest.answer(cmd::LIBRARY_SET_FOLDER_SKILL, overview);
    press(&mut f, "lib-folder-set-skill-review");
    assert_eq!(guest.calls_of(cmd::LIBRARY_FOLDER_OVERVIEW).len(), 3);
    assert_eq!(
        guest.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL),
        [json!({"path":demo::GUEST_REPO,"skill":"review","accounts":["claude/guest-work"]})]
    );
    assert!(f.calls(cmd::LIBRARY_SET_FOLDER_SKILL).is_empty());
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
