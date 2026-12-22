//! Where an entry runs: chosen in Files and New, and before every other rule
//! in Placement and Session preview.
#![cfg(debug_assertions)]

use super::{accounts_targets::add, *};
use crate::Host;

fn split(cx: &mut TestAppContext) -> Fixture<'_> {
    let f = open_as(cx, |host| {
        host.answer(cmd::LIBRARY_OVERVIEW, demo::runs_on_overview());
        for c in [cmd::LIBRARY_SET_RUNS_ON, cmd::LIBRARY_CHOOSE_INSTRUCTIONS, cmd::LIBRARY_NEW_SKILL, cmd::LIBRARY_SET_ACCOUNTS] {
            host.answer(c, demo::runs_on_overview());
        }
    });
    f.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(900.)));
    f
}

fn shown(f: &mut Fixture<'_>, selector: &'static str) -> bool {
    f.cx.debug_bounds(selector).is_some()
}

#[gpui::test]
fn library_runs_on_is_chosen_in_files_and_keeps_one_place(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let lib = f.library();
    f.select(&lib, Sel::Skill("deploy-check".into()));
    assert!(shown(&mut f, "lib-skill-deploy-check-only") && shown(&mut f, "lib-ins-main-only"));
    assert!(!shown(&mut f, "lib-skill-review-only"), "both places need no words");
    press(&mut f, "lib-runs-on-env");
    assert!(f.calls(cmd::LIBRARY_SET_RUNS_ON).is_empty(), "the last place stays");
    press(&mut f, "lib-runs-on-pc");
    f.select(&lib, Sel::Instructions("terse".into()));
    press(&mut f, "lib-runs-on-env");
    assert_eq!(
        f.calls(cmd::LIBRARY_SET_RUNS_ON),
        [
            json!({ "entry": { "skill": "deploy-check" }, "runsOn": "both" }),
            json!({ "entry": { "instructions": "terse" }, "runsOn": "thisPc" })
        ]
    );
    f.select(&lib, Sel::System("role-lead".into()));
    assert!(shown(&mut f, "lib-sys-environment-only") && !shown(&mut f, "lib-sys-role-lead-only"));
    f.select(&lib, Sel::System("environment".into()));
    assert!(!shown(&mut f, "lib-runs-on"), "a system text has no choice of place");
}

/// Its place is set before its roles and its reach: until then it would run
/// in both.
#[gpui::test]
fn library_runs_on_of_a_new_file_is_set_first(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let lib = f.library();
    press(&mut f, "lib-place-new-skill");
    let field = lib.read_with(f.cx, |v, _| v.new_skill_field());
    field.update_in(f.cx, |s, window, cx| s.set_value("triage", window, cx));
    f.cx.run_until_parked();
    press(&mut f, "lib-create-runs-pc");
    press(&mut f, "lib-create-runs-env"); // The last one: it stays.
    press(&mut f, "lib-create");
    let calls: Vec<_> = f.host.calls().into_iter().filter(|(c, _)| c.starts_with("library_new") || c.starts_with("library_set")).collect();
    assert_eq!(
        calls,
        [
            (cmd::LIBRARY_NEW_SKILL.to_owned(), json!({ "name": "triage" })),
            (cmd::LIBRARY_SET_RUNS_ON.to_owned(), json!({ "entry": { "skill": "triage" }, "runsOn": "environments" })),
            (cmd::LIBRARY_SET_ACCOUNTS.to_owned(), json!({ "skill": "triage", "accounts": ["all"] })),
        ]
    );
}

/// A folder where a skill does not run has none of its reach's controls,
/// only the way to its place, which takes the keyboard there.
#[gpui::test]
fn library_runs_on_replaces_the_reach_at_a_forbidden_folder(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_runs_on_overview());
    let lib = f.library();
    f.select(&lib, Sel::Folder("E:\\Projects\\luna".into()));
    assert!(!shown(&mut f, "lib-place-skill-deploy-check") && !shown(&mut f, "lib-folder-set-skill-deploy-check"));
    assert!(shown(&mut f, "lib-entry-runs-on-skill-deploy-check") && shown(&mut f, "lib-place-skill-release"));
    assert!(shown(&mut f, "lib-preview-place-fixed") && !shown(&mut f, "lib-preview-place"), "the folder fixes the place");

    // An environment is not sent it, and still lists it as left out.
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_guest_place("work", Some(demo::GUEST_REPO), window, cx)));
    f.cx.run_until_parked();
    assert!(!shown(&mut f, "lib-place-skill-release") && !shown(&mut f, "lib-folder-set-skill-release"));
    assert!(shown(&mut f, "lib-folder-set-skill-deploy-check"));
    press(&mut f, "lib-entry-runs-on-skill-release");
    assert_eq!(lib.read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Skill("release".into())));
    // The row has the keyboard: past This PC, the last place, to Environments.
    f.cx.simulate_keystrokes("tab tab");
    press_enter(&mut f);
    assert_eq!(f.calls(cmd::LIBRARY_SET_RUNS_ON), [json!({ "entry": { "skill": "release" }, "runsOn": "both" })]);
    assert!(guest.calls_of(cmd::LIBRARY_SET_RUNS_ON).is_empty(), "This PC keeps the places");
}

#[gpui::test]
fn library_runs_on_lets_a_scope_choose_a_file_for_each_place(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let mut o = demo::runs_on_overview();
        for i in [0, 1] {
            o["instructions"][i]["accounts"] = json!(["all", "claude/home"]);
        }
        host.answer(cmd::LIBRARY_OVERVIEW, o.clone());
        host.answer(cmd::LIBRARY_CHOOSE_INSTRUCTIONS, o);
    });
    f.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(900.)));
    f.library();
    press(&mut f, "lib-instructions-choice-0");
    press(&mut f, "lib-instructions-choice-1");
    assert!(f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS).is_empty(), "both are chosen already, and do not compete");
    assert!(!shown(&mut f, "lib-instructions-left"));
    press(&mut f, "lib-scope-claude/home");
    press(&mut f, "lib-instructions-inherit");
    assert_eq!(
        f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS),
        ["env-rules", "main"].map(|name| json!({ "name": name, "scope": "claude/home", "chosen": false }))
    );
}

#[gpui::test]
fn library_runs_on_preview_follows_the_chosen_place(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_runs_on_overview());
    add(&mut f, "z-lab", 'c', "stopped");
    let lib = f.library();
    assert!(shown(&mut f, "lib-preview-source-instructions-lead-rules"), "left out on This PC, with its file");
    press(&mut f, "lib-preview-role");
    press(&mut f, "lib-preview-role-1");
    press(&mut f, "lib-preview-place");
    press(&mut f, "lib-preview-place-1");
    assert!(shown(&mut f, "lib-preview-source-account-main"), "This PC's account file is left out there");
    assert!(shown(&mut f, "lib-preview-account") && shown(&mut f, "lib-preview-source-environment"));
    assert!(shown(&mut f, "lib-scope-claude/work"), "Where is still Everywhere, on This PC");
    press(&mut f, "lib-preview-place");
    press(&mut f, "lib-preview-place-2");
    assert!(shown(&mut f, "lib-preview-unavailable") && !shown(&mut f, "lib-preview-account"));
    assert!(lib.read_with(f.cx, |v, _| v.previews(crate::library::Role::Lead)), "the role stays");
}

/// `main`, for both places, keeps the one `pc-rules` does not have. Selected
/// again it takes both back; `pc-rules` has all it can.
#[gpui::test]
fn library_runs_on_split_shows_what_is_left_and_gives_it_back(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::LIBRARY_OVERVIEW, demo::split_overview());
        host.answer(cmd::LIBRARY_CHOOSE_INSTRUCTIONS, demo::split_overview());
    });
    f.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(900.)));
    f.library();
    press(&mut f, "lib-instructions-choice-1");
    assert!(f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS).is_empty());
    assert!(!shown(&mut f, "lib-instructions-left"), "each place has its file");
    press(&mut f, "lib-instructions-choice-0");
    assert_eq!(f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS), [json!({ "name": "main", "scope": "all", "chosen": true })]);
    // At a closer scope the core is told of that scope alone.
    press(&mut f, "lib-scope-claude/work");
    press(&mut f, "lib-instructions-choice-0");
    assert_eq!(f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS).last(), Some(&json!({ "name": "main", "scope": "claude/work", "chosen": true })));
}

/// `pc-rules` deleted by hand still has This PC: `main` can be given it back.
#[gpui::test]
fn library_runs_on_gives_back_the_place_of_a_missing_file(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        let mut o = demo::split_overview();
        let files = o["instructions"].as_array_mut().unwrap();
        let at = files.iter().position(|i| i["name"] == "pc-rules").unwrap();
        let gone = files.remove(at);
        o["missingInstructions"] = json!([gone]);
        o["instructionsFor"] = json!({});
        host.answer(cmd::LIBRARY_OVERVIEW, o);
    });
    f.cx.simulate_resize(gpui::size(gpui::px(1280.), gpui::px(900.)));
    f.library();
    press(&mut f, "lib-instructions-choice-0");
    assert_eq!(f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS), [json!({ "name": "main", "scope": "all", "chosen": true })]);
}

/// The settings reach an environment some time after they are saved: it is
/// asked again once they have, also where it was busy just then.
#[gpui::test]
fn library_runs_on_preview_is_read_again_after_a_delivery(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_runs_on_overview());
    add(&mut f, "z-lab", 'c', "up");
    let lib = f.library();
    let reads = || guest.calls_of(cmd::LIBRARY_FOLDER_OVERVIEW).len();
    f.select(&lib, Sel::Skill("deploy-check".into()));
    let before = reads();
    press(&mut f, "lib-runs-on-pc");
    assert_eq!(reads(), before, "it does not have the change yet");
    let deliver = |f: &mut Fixture<'_>, id: char| {
        let id = id.to_string().repeat(32);
        assert!(f.mailbox.event(crate::event::ENVIRONMENT_DELIVERY, json!({ "id": id, "summary": "Settings applied · Library applied" })));
        f.cx.run_until_parked();
    };
    deliver(&mut f, 'b');
    assert_eq!(reads(), before + 1);
    deliver(&mut f, 'c');
    assert_eq!(reads(), before + 1, "another environment's is not its own");
    guest.defer(cmd::LIBRARY_FOLDER_OVERVIEW);
    deliver(&mut f, 'b');
    deliver(&mut f, 'b');
    assert_eq!(reads(), before + 2, "one answer is waited for");
    assert!(guest.resolve(cmd::LIBRARY_FOLDER_OVERVIEW, Ok(demo::guest_runs_on_overview())));
    f.cx.run_until_parked();
    assert_eq!(reads(), before + 3);
}

/// The folder's environment goes: Where is Everywhere again, and the preview
/// still on the environment, saying how it stands.
#[gpui::test]
fn library_runs_on_preview_keeps_an_environment_that_stopped(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_runs_on_overview());
    let lib = f.library();
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_guest_place("work", Some(demo::GUEST_REPO), window, cx)));
    f.cx.run_until_parked();
    assert!(!shown(&mut f, "lib-preview-unavailable"));
    guest.disconnect();
    f.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"stopped","revision":2}));
    f.cx.run_until_parked();
    assert!(!shown(&mut f, "lib-folder-remove") && shown(&mut f, "lib-scope-claude/work"));
    assert!(shown(&mut f, "lib-preview-unavailable") && shown(&mut f, "lib-preview-place"));
}
