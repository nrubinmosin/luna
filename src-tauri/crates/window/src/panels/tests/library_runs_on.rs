//! Where an entry runs: chosen on its page and in New, and what follows from
//! it for its folders and for a session.
#![cfg(debug_assertions)]

use super::{accounts_targets::add, *};
use crate::Host;

fn split(cx: &mut TestAppContext) -> Fixture<'_> {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::LIBRARY_OVERVIEW, demo::runs_on_overview());
        for c in [cmd::LIBRARY_SET_RUNS_ON, cmd::LIBRARY_CHOOSE_INSTRUCTIONS, cmd::LIBRARY_NEW_SKILL, cmd::LIBRARY_SET_ACCOUNTS] {
            host.answer(c, demo::runs_on_overview());
        }
    });
    roomy(&mut f);
    f
}

fn shown(f: &mut Fixture<'_>, selector: &'static str) -> bool {
    f.cx.debug_bounds(selector).is_some()
}

/// What a session that `check` names gets, without what it does not.
fn gets(f: &mut Fixture<'_>, check: &str) -> Vec<String> {
    let lib = f.library();
    lib.update(f.cx, |v, cx| assert!(v.drive_check(check, cx)));
    f.cx.run_until_parked();
    lib.read_with(f.cx, |v, cx| v.checked_answers(cx)).into_iter().filter(|(_, gets, _)| *gets).map(|(name, ..)| name).collect()
}

#[gpui::test]
fn library_runs_on_is_chosen_on_the_page_and_keeps_one_place(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let lib = f.library();
    f.select(&lib, Sel::Skill("deploy-check".into()));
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
    f.select(&lib, Sel::System("environment".into()));
    assert!(!shown(&mut f, "lib-runs-on"), "a system text has no choice of place");
}

/// Its place is set before its roles and its reach: until then it would run
/// in both.
#[gpui::test]
fn library_runs_on_of_a_new_file_is_set_first(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let mut o = demo::runs_on_overview();
    o["skills"].as_array_mut().unwrap().push(json!({ "name": "triage", "description": "", "accounts": [], "audience": "every" }));
    for c in [cmd::LIBRARY_NEW_SKILL, cmd::LIBRARY_SET_RUNS_ON, cmd::LIBRARY_SET_AUDIENCE] {
        f.host.answer(c, o.clone());
    }
    let lib = f.library();
    press(&mut f, "lib-new");
    press(&mut f, "lib-new-skill");
    let field = lib.read_with(f.cx, |v, _| v.new_skill_field());
    field.update_in(f.cx, |s, window, cx| s.set_value("triage", window, cx));
    f.cx.run_until_parked();
    press(&mut f, "lib-create-runs-pc");
    press(&mut f, "lib-create-runs-env"); // The last one: it stays.
    press(&mut f, "lib-create-role-helper");
    press(&mut f, "lib-create");
    let calls: Vec<_> = f.host.calls().into_iter().filter(|(c, _)| c.starts_with("library_new") || c.starts_with("library_set")).collect();
    assert_eq!(
        calls,
        [
            (cmd::LIBRARY_NEW_SKILL.to_owned(), json!({ "name": "triage" })),
            (cmd::LIBRARY_SET_RUNS_ON.to_owned(), json!({ "entry": { "skill": "triage" }, "runsOn": "environments" })),
            (cmd::LIBRARY_SET_AUDIENCE.to_owned(), json!({ "entry": { "skill": "triage" }, "audience": ["chat", "lead"] })),
            (cmd::LIBRARY_SET_ACCOUNTS.to_owned(), json!({ "skill": "triage", "accounts": ["all"] })),
        ]
    );
}

/// A folder where a skill does not run says why its choice is not used, and
/// can only give it up.
#[gpui::test]
fn library_runs_on_replaces_the_choice_of_a_folder_it_does_not_reach(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_runs_on_overview());
    guest.answer(cmd::LIBRARY_SET_FOLDER_SKILL, demo::guest_runs_on_overview());
    let lib = f.library();
    f.select(&lib, Sel::Skill("release".into()));
    assert!(shown(&mut f, "lib-rule-change-1") && !shown(&mut f, "lib-rule-remove-1"), "This PC's folder");
    assert!(shown(&mut f, "lib-rule-remove-3") && !shown(&mut f, "lib-rule-change-3"), "the environment's");
    press(&mut f, "lib-rule-remove-3");
    assert_eq!(guest.calls_of(cmd::LIBRARY_SET_FOLDER_SKILL), [json!({ "path": demo::GUEST_REPO, "skill": "release", "accounts": null })]);
    press(&mut f, "lib-runs-on-env");
    assert_eq!(f.calls(cmd::LIBRARY_SET_RUNS_ON), [json!({ "entry": { "skill": "release" }, "runsOn": "both" })]);
    assert!(guest.calls_of(cmd::LIBRARY_SET_RUNS_ON).is_empty(), "This PC keeps the places");
}

#[gpui::test]
fn library_runs_on_lets_an_account_have_a_file_for_each_place(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    let mut o = demo::guest_runs_on_overview();
    o["accounts"].as_array_mut().unwrap().push(json!({ "provider": "claude", "name": "home" }));
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, o);
    let here = gets(&mut f, "chat claude/home at=pc");
    assert!(here.contains(&"main".to_owned()) && !here.contains(&"env-rules".to_owned()), "{here:?}");
    let there = gets(&mut f, "chat claude/home at=work");
    assert!(there.contains(&"env-rules".to_owned()) && !there.contains(&"main".to_owned()), "{there:?}");
    // The one given up is given up alone.
    let lib = f.library();
    f.select(&lib, Sel::Instructions("main".into()));
    press(&mut f, "lib-acc-claude-home");
    assert_eq!(
        f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS),
        [
            json!({ "name": null, "scope": "claude/home", "chosen": true }),
            json!({ "name": "env-rules", "scope": "claude/home", "chosen": true })
        ]
    );
}

#[gpui::test]
fn library_runs_on_check_follows_the_chosen_place(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_runs_on_overview());
    add(&mut f, "z-lab", 'c', "stopped");
    let pc = gets(&mut f, "lead claude/home at=pc");
    assert!(!pc.contains(&"lead-rules".to_owned()) && !pc.contains(&"environment".to_owned()), "{pc:?}");
    press(&mut f, "lib-check-place");
    press(&mut f, "lib-check-place-1");
    let there = f.library().read_with(f.cx, |v, cx| v.checked_answers(cx));
    let of = |name: &str| there.iter().find(|(n, ..)| n == name).map(|(_, gets, _)| *gets);
    assert_eq!((of("lead-rules"), of("env-rules"), of("main"), of("environment")), (Some(true), Some(true), Some(false), Some(true)));
    assert!(!shown(&mut f, "lib-check-unread"));
    press(&mut f, "lib-check-place");
    press(&mut f, "lib-check-place-2");
    assert!(shown(&mut f, "lib-check-unread"));
    assert!(shown(&mut f, "lib-check-start"), "a stopped one can be started from here");
}

/// `main`, for both places, keeps the one `pc-rules` does not have. All of it
/// takes both back.
#[gpui::test]
fn library_runs_on_split_shows_what_is_left_and_gives_it_back(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::LIBRARY_OVERVIEW, demo::split_overview());
        host.answer(cmd::LIBRARY_CHOOSE_INSTRUCTIONS, demo::split_overview());
    });
    roomy(&mut f);
    let lib = f.library();
    f.select(&lib, Sel::Instructions("main".into()));
    let said = lib.read_with(f.cx, |v, cx| v.sentence(cx));
    assert!(said.contains("environments") && said.contains("pc-rules"), "{said}");
    press(&mut f, "lib-acc-all");
    assert_eq!(f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS), [json!({ "name": "main", "scope": "all", "chosen": true })]);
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
    roomy(&mut f);
    let lib = f.library();
    f.select(&lib, Sel::Instructions("main".into()));
    press(&mut f, "lib-acc-all");
    assert_eq!(f.calls(cmd::LIBRARY_CHOOSE_INSTRUCTIONS), [json!({ "name": "main", "scope": "all", "chosen": true })]);
}

/// The settings reach an environment some time after they are saved: it is
/// asked again once they have, also where it was busy just then.
#[gpui::test]
fn library_runs_on_is_read_again_after_a_delivery(cx: &mut TestAppContext) {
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

/// An account made in an environment has no copies until the pass there. The
/// open page says they are on their way, and has them as that pass ends.
#[gpui::test]
fn library_runs_on_follows_the_copies_of_a_new_account(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    let (_, other) = add(&mut f, "z-lab", 'c', "up");
    let laid = demo::guest_runs_on_overview();
    let mut new = laid.clone();
    for place in new["places"].as_array_mut().unwrap() {
        (place["status"], place["due"]) = (json!("missing"), json!(true));
    }
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, new.clone());
    let lib = f.library();
    f.select(&lib, Sel::Skill("deploy-check".into()));
    let said = |f: &mut Fixture<'_>| lib.read_with(f.cx, |v, cx| v.sentence(cx));
    let coming = "claude/guest-work does not have it yet: its copy is being laid out.";
    assert!(said(&mut f).contains(coming), "{}", said(&mut f));
    let ended = |f: &mut Fixture<'_>, host: &Arc<FakeHost>| {
        assert!(f.mailbox.scoped_event(host.binding(), crate::event::LIBRARY_LAID_OUT, Value::Null, 64, || true));
        f.cx.run_until_parked();
    };
    // One that could not be written says why, and is no longer on its way.
    for place in new["places"].as_array_mut().unwrap() {
        (place["status"], place["due"], place["problem"]) = (json!("failed"), json!(false), json!("disk full"));
    }
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, new);
    ended(&mut f, &other);
    assert!(said(&mut f).contains(coming), "another environment's pass is not its own");
    ended(&mut f, &guest);
    assert!(said(&mut f).contains("claude/guest-work does not have it: disk full."), "{}", said(&mut f));
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, laid);
    ended(&mut f, &guest);
    assert!(!said(&mut f).contains("not have it"), "{}", said(&mut f));
}

/// The environment asked about goes: the question stays on it and says how
/// it stands, and its folders leave the page.
#[gpui::test]
fn library_runs_on_check_keeps_an_environment_that_stopped(cx: &mut TestAppContext) {
    let mut f = split(cx);
    let (_, guest) = add(&mut f, "work", 'b', "up");
    guest.answer(cmd::LIBRARY_FOLDER_OVERVIEW, demo::guest_runs_on_overview());
    let lib = f.library();
    f.select(&lib, Sel::Skill("deploy-check".into()));
    lib.update_in(f.cx, |v, window, cx| assert!(v.drive_rule("work", Some(demo::GUEST_REPO), window, cx)));
    gets(&mut f, "at=work");
    assert!(!shown(&mut f, "lib-check-unread"));
    guest.disconnect();
    f.mailbox.local(guest.binding().target, crate::event::CORE_STATE, json!({"state":"stopped","revision":2}));
    f.cx.run_until_parked();
    assert!(shown(&mut f, "lib-check-unread") && shown(&mut f, "lib-check-place"));
    f.select(&lib, Sel::Skill("deploy-check".into()));
    assert!(!shown(&mut f, "lib-rule-done") && shown(&mut f, "lib-rules-start-work"));
}
