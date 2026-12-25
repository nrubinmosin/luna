//! The Library's own hooks: a yes is asked for all that runs and only once it
//! could be read, a click changes what was clicked, and an answer of another
//! time or core changes nothing.

use super::*;
use crate::dialogs::keys::Stop;
use crate::library::AccountRef;
use crate::library::demo::answer;
use gpui::{Bounds, Pixels, px};

fn shared<'a>(cx: &'a mut TestAppContext, scene: &'static str) -> Fixture<'a> {
    let mut f = open_as(cx, |host| answer(host, &FakeHost::new(), scene));
    f.library();
    f
}

fn act(f: &mut Fixture<'_>, action: &str, text: &str) {
    let panel = f.library();
    assert!(panel.update_in(f.cx, |v, window, cx| v.drive_shared(action, text, window, cx)), "{action} {text}");
    f.cx.run_until_parked();
}

fn up(f: &mut Fixture<'_>) -> (Option<&'static str>, String) {
    let (up, error) = f.library().read_with(f.cx, |v, cx| v.shared_up(cx));
    (up, error.unwrap_or_default())
}

fn can_allow(f: &mut Fixture<'_>) -> bool {
    f.library().read_with(f.cx, |v, cx| v.shared_can_allow(cx))
}

fn says(f: &mut Fixture<'_>) -> (Option<String>, Option<String>) {
    f.library().read_with(f.cx, |v, cx| v.shared_says(cx))
}

/// `is` holds of where the two are drawn. Only a debug build knows.
fn drawn(f: &mut Fixture<'_>, (a, b): (&'static str, &'static str), is: fn(Bounds<Pixels>, Bounds<Pixels>) -> bool) {
    if cfg!(debug_assertions) {
        let [a, b] = [a, b].map(|name| f.cx.debug_bounds(name).unwrap_or_else(|| panic!("no {name} drawn")));
        assert!(is(a, b), "{a:?} {b:?}");
    }
}

fn just_over(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.bottom() <= b.top() && b.top() - a.bottom() < px(40.)
}

/// The time the dialog is up before it takes a yes.
fn arm(f: &mut Fixture<'_>) {
    f.cx.executor().advance_clock(Duration::from_secs(1));
    f.cx.run_until_parked();
}

fn fill(f: &mut Fixture<'_>, text: &str) {
    for (action, text) in
        [("add", ""), ("name", "no-push"), ("event", "PreToolUse"), ("runs", "bash"), ("file", "no-push.sh"), ("text", text)]
    {
        act(f, action, text);
    }
}

#[gpui::test]
fn a_yes_waits_for_the_scripts_end_and_names_what_was_shown(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    fill(&mut f, &"echo a line of it\\n".repeat(200));
    act(&mut f, "for", "claude/lab");
    act(&mut f, "look", "");
    assert_eq!(up(&mut f).0, Some("approval"));
    arm(&mut f);
    assert!(!can_allow(&mut f), "its end was not in view");
    act(&mut f, "allow", "");
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_APPROVE), Vec::<Value>::new());
    // The button itself opens, not only what a click on it would do.
    act(&mut f, "end", "");
    assert!(can_allow(&mut f), "its end is in view");
    act(&mut f, "allow", "");
    let sent = f.calls(cmd::LIBRARY_HOOK_APPROVE);
    assert_eq!(sent.len(), 1);
    let form = &f.calls(cmd::LIBRARY_HOOK_VIEW)[0]["form"];
    let expected = json!({ "name": "no-push", "form": form, "digest": "9c1b77e2a05d4f13", "program": "C:/Program Files/Git/bin/bash.exe",
        "accounts": ["claude/lab"], "replaces": null, "new": true, "covers": [{ "account": "claude/lab", "running": false,
            "standing": { "state": "waits", "now": "nothing", "out": null }, "replaces": false, "beside": [] }] });
    assert_eq!(sent[0], expected);
    assert_eq!(up(&mut f), (None, String::new()));
}

/// A click's refusal is where the click was: on the window, whatever was
/// scrolled.
#[gpui::test]
fn a_refusal_is_said_beside_what_was_clicked(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    fill(&mut f, &"echo a line of it\\n".repeat(300));
    act(&mut f, "look", "");
    arm(&mut f);
    act(&mut f, "end", "");
    f.host.fail(cmd::LIBRARY_HOOK_APPROVE, Some("no longer what you were shown"));
    act(&mut f, "allow", "");
    assert_eq!(up(&mut f), (Some("approval"), "no longer what you were shown".into()));
    assert_eq!(says(&mut f).0.as_deref(), Some("Over"));
    drawn(&mut f, ("lib-shared-approve-error", "lib-shared-allow"), just_over);
    act(&mut f, "back", "");
    f.host.fail(cmd::LIBRARY_HOOK_VIEW, Some("the same, script and all"));
    act(&mut f, "look", "");
    assert_eq!(says(&mut f).0.as_deref(), Some("Over"));
    drawn(&mut f, ("lib-shared-form-error", "lib-shared-go"), just_over);
    act(&mut f, "back", "");
    act(&mut f, "yes", "");

    act(&mut f, "find", "guard-main");
    f.host.fail(cmd::LIBRARY_HOOK_ACCOUNTS, Some("being changed by another program"));
    act(&mut f, "untick", "codex/main");
    assert_eq!(says(&mut f).0.as_deref(), Some("Row(\"codex/main\")"));
    drawn(&mut f, ("lib-shared-row-error", "lib-shared-on-codex-main"), |said, row| {
        said.top() == row.top() && row.contains(&said.center())
    });
    assert!(f.cx.debug_bounds("lib-shared-error").is_none(), "said once");
    // Of a hook on another page nothing is said there.
    hooks_act(&mut f, "find", "check_command.py");
    assert_eq!(up(&mut f).1, "");
    f.host.fail(cmd::LIBRARY_HOOK_SHARE, Some("more than one interpreter"));
    act(&mut f, "share", "");
    assert_eq!(says(&mut f).0.as_deref(), Some("Share"));
    drawn(&mut f, ("lib-share-error", "lib-hook-share"), just_over);
}

/// An account's own page says of a hook what the hook's page says.
#[gpui::test]
fn an_accounts_page_does_not_say_runs_of_a_hook_that_cannot(cx: &mut TestAppContext) {
    let work = AccountRef { provider: Provider::Claude, name: "work".into() };
    let mut said = |scene| {
        let mut f = shared(cx, scene);
        let lines = f.library().read_with(f.cx, |v, cx| v.shared_lines(&work, cx));
        assert!(!lines.is_empty(), "{scene}");
        lines[0].clone()
    };
    assert_eq!(said("library-shared"), "From the Library · Runs");
    for scene in ["library-shared-broken", "library-shared-program"] {
        assert_ne!(said(scene), "From the Library · Runs", "{scene}");
    }
}

/// No mouse: the approval has the keyboard as it comes up, is read to its end
/// with it and let run.
#[gpui::test]
fn a_script_is_read_to_its_end_and_let_run_by_the_keyboard(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    fill(&mut f, &"echo a line of it\\n".repeat(300));
    act(&mut f, "look", "");
    arm(&mut f);
    assert!(!can_allow(&mut f));
    f.cx.simulate_keystrokes("pagedown down pagedown");
    assert!(!can_allow(&mut f), "not its end yet");
    f.cx.simulate_keystrokes("end");
    f.cx.run_until_parked();
    assert!(can_allow(&mut f));
    // Back, then Let it run.
    f.cx.simulate_keystrokes("tab tab");
    press_enter(&mut f);
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_APPROVE).len(), 0, "straight after Tab");
    wait(&mut f, 500);
    press_enter(&mut f);
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_APPROVE).len(), 1);
    assert_eq!(up(&mut f).0, None);
}

fn wait(f: &mut Fixture<'_>, ms: u64) {
    f.cx.executor().advance_clock(Duration::from_millis(ms));
    f.cx.run_until_parked();
}

/// The approval's keyboard, and the button it is on.
fn on_button(f: &mut Fixture<'_>) -> Option<Stop> {
    let keys = f.library().read_with(f.cx, |v, cx| v.shared_approval_keys(cx));
    f.cx.update(|window, cx| keys.read(cx).on(window))
}

/// Keys typed on after the click that asked for it are not the approval's: they
/// let nothing run and read no script.
#[gpui::test]
fn keys_typed_on_let_no_hook_run_and_read_no_script(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    fill(&mut f, "exit 2");
    act(&mut f, "look", "");
    for (after, key) in
        [(300, "shift-tab"), (250, "shift-tab"), (150, "shift-tab"), (80, "enter"), (80, "tab"), (450, "tab"), (80, "enter")]
    {
        wait(&mut f, after);
        match key {
            "enter" => press_enter(&mut f),
            key => f.cx.simulate_keystrokes(key),
        }
        assert_eq!((up(&mut f).0, f.calls(cmd::LIBRARY_HOOK_APPROVE).len()), (Some("approval"), 0), "{key}");
        assert_eq!(on_button(&mut f), None, "asleep all along: {key}");
    }
    // The rule of every request: awake, the no first, and Tab stays in it.
    wait(&mut f, 500);
    for stop in [Stop::Deny, Stop::Allow, Stop::Close, Stop::Deny] {
        f.cx.simulate_keystrokes("tab");
        assert_eq!(on_button(&mut f), Some(stop));
    }
    press_enter(&mut f);
    assert_eq!(up(&mut f).0, Some("form"), "Back needs no wait");

    act(&mut f, "text", &"echo a line of it\n".repeat(300));
    act(&mut f, "look", "");
    for (after, key) in [(100, "end"), (100, "home"), (450, "end"), (450, "home")] {
        wait(&mut f, after);
        f.cx.simulate_keystrokes(key);
    }
    for key in ["down", "pagedown"] {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        for _ in 0..80 {
            f.cx.simulate_event(gpui::KeyDownEvent { keystroke: keystroke.clone(), is_held: true, prefer_character_input: false });
            wait(&mut f, 30);
        }
    }
    wait(&mut f, 500);
    assert!(!can_allow(&mut f), "its end was not read");
    for stop in [Stop::Deny, Stop::Close] {
        f.cx.simulate_keystrokes("tab");
        assert_eq!(on_button(&mut f), Some(stop), "Tab passes the closed yes");
    }
}

/// The core can answer "Look at it" only once a helper's request is up: the
/// approval drawn under that one takes no key and no focus, and has both when
/// the request is answered.
#[gpui::test]
fn an_approval_drawn_under_a_request_takes_no_keys(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    f.host.answer(crate::dialogs::cmd::HELPER_APPROVAL_ANSWER, Value::Null);
    fill(&mut f, "exit 2");
    f.host.defer(cmd::LIBRARY_HOOK_VIEW);
    act(&mut f, "look", "");
    f.cx.update(|window, cx| assert!(crate::dialogs::drive("dialog", "helper-approval", window, cx)));
    f.cx.run_until_parked();
    let view = crate::library::demo::shared::view("library-shared", &f.calls(cmd::LIBRARY_HOOK_VIEW)[0]);
    assert!(f.host.resolve(cmd::LIBRARY_HOOK_VIEW, Ok(view)));
    f.cx.run_until_parked();
    assert_eq!(up(&mut f).0, Some("approval"));
    // The way to the request's yes, each key after a rest.
    for key in ["tab", "tab"] {
        wait(&mut f, 500);
        f.cx.simulate_keystrokes(key);
        assert_eq!(on_button(&mut f), None);
    }
    wait(&mut f, 500);
    press_enter(&mut f);
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_APPROVE).len(), 0);
    assert_eq!(f.calls(crate::dialogs::cmd::HELPER_APPROVAL_ANSWER).len(), 1);
    // It is up from now: no second click of the first, and then its keyboard.
    assert!(!can_allow(&mut f));
    act(&mut f, "allow", "");
    wait(&mut f, 500);
    assert!(can_allow(&mut f));
    for stop in [Stop::Deny, Stop::Allow] {
        f.cx.simulate_keystrokes("tab");
        assert_eq!(on_button(&mut f), Some(stop));
    }
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_APPROVE).len(), 0);
    wait(&mut f, 500);
    press_enter(&mut f);
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_APPROVE).len(), 1);
}

/// A click beside the panel leaves the approval its keyboard.
#[gpui::test]
fn a_click_beside_the_panel_keeps_the_approvals_keyboard(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    fill(&mut f, "exit 2");
    act(&mut f, "look", "");
    f.cx.simulate_click(gpui::point(px(4.), px(300.)), gpui::Modifiers::none());
    f.cx.run_until_parked();
    assert_eq!(up(&mut f).0, Some("approval"));
    wait(&mut f, 500);
    f.cx.simulate_keystrokes("tab");
    assert_eq!(on_button(&mut f), Some(Stop::Deny));
}

/// A helper's request that comes up over it has the keys to itself, and the
/// approval takes none of them for its own.
#[gpui::test]
fn a_request_over_the_approval_has_the_keys_alone(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    f.host.answer(crate::dialogs::cmd::HELPER_APPROVAL_ANSWER, Value::Null);
    fill(&mut f, "exit 2");
    act(&mut f, "look", "");
    wait(&mut f, 500);
    f.cx.simulate_keystrokes("tab tab");
    assert_eq!(on_button(&mut f), Some(Stop::Allow));
    f.cx.update(|window, cx| assert!(crate::dialogs::drive("dialog", "helper-approval", window, cx)));
    f.cx.run_until_parked();
    // One that is none of either's, then the person's way through the request.
    f.cx.simulate_keystrokes("x");
    wait(&mut f, 500);
    f.cx.simulate_keystrokes("tab tab");
    wait(&mut f, 500);
    press_enter(&mut f);
    assert_eq!(f.calls(crate::dialogs::cmd::HELPER_APPROVAL_ANSWER).len(), 1);
    assert_eq!((up(&mut f).0, f.calls(cmd::LIBRARY_HOOK_APPROVE).len()), (Some("approval"), 0));
    // Back in the approval, on no button: its keyboard starts anew.
    let keys = f.library().read_with(f.cx, |v, cx| v.shared_approval_keys(cx));
    let ringed = f.cx.update(|window, cx| keys.read(cx).ringed(window));
    assert!(!ringed);
    wait(&mut f, 500);
    f.cx.simulate_keystrokes("tab");
    assert_eq!(on_button(&mut f), Some(Stop::Deny));
}

/// The timer of an approval that is gone arms no other one.
#[gpui::test]
fn each_approval_waits_its_own_moment(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    fill(&mut f, "exit 2");
    act(&mut f, "look", "");
    f.cx.executor().advance_clock(Duration::from_millis(400));
    act(&mut f, "back", "");
    act(&mut f, "look", "");
    f.cx.executor().advance_clock(Duration::from_millis(200));
    f.cx.run_until_parked();
    assert!(!can_allow(&mut f), "up for 200 ms");
    arm(&mut f);
    assert!(can_allow(&mut f));
}

/// The accounts of a deletion are what the core says when it is asked, and are
/// sent back with the yes.
#[gpui::test]
fn a_deletion_names_and_sends_the_accounts_the_core_just_gave(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    act(&mut f, "find", "guard-main");
    let covers = json!([{ "account": "claude/laptop", "running": false, "standing": { "state": "away", "there": true },
        "replaces": false, "beside": [] }]);
    f.host.answer(cmd::LIBRARY_HOOK_REACH, covers.clone());
    act(&mut f, "delete", "");
    assert_eq!(up(&mut f).0, Some("question"));
    act(&mut f, "yes", "");
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_DELETE), [json!({ "name": "guard-main", "covers": covers })]);
    f.host.fail(cmd::LIBRARY_HOOK_REACH, Some("the index cannot be read"));
    act(&mut f, "delete", "");
    assert_eq!(up(&mut f), (None, "the index cannot be read".into()), "nothing is asked of what is not known");
}

/// Letting go of an account that is away is asked, with what it means there.
#[gpui::test]
fn an_account_that_is_away_is_forgotten_only_after_a_yes(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared-away");
    act(&mut f, "find", "guard-main");
    act(&mut f, "row", "codex/spare");
    assert_eq!((up(&mut f).0, f.calls(cmd::LIBRARY_HOOK_SETTLE).len()), (Some("question"), 0));
    act(&mut f, "yes", "");
    let sent = json!({ "name": "guard-main", "account": "codex/spare", "choice": { "action": "keep" } });
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_SETTLE), [sent]);
}

/// A box in an environment names it, and what it told last is read again when
/// it says something new.
#[gpui::test]
fn a_box_in_an_environment_is_sent_with_its_id(cx: &mut TestAppContext) {
    const LAB: &str = "1ab1ab1ab1ab1ab1ab1ab1ab1ab1ab1a";
    let mut f = shared(cx, "library-shared-env-refused");
    act(&mut f, "find", "guard-main");
    act(&mut f, "tick-in", &format!("{LAB} claude/spare"));
    let sent = json!({ "name": "guard-main", "tick": ["claude/spare"], "untick": [], "environment": LAB });
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_ACCOUNTS), [sent]);
    assert!(says(&mut f).0.is_some_and(|at| at.contains(LAB) && at.contains("claude/spare")), "said beside that box");
    let before = f.calls(cmd::LIBRARY_HOOKS).len();
    assert!(f.mailbox.event(crate::event::LIBRARY_HOOKS_TOLD, json!({ "id": LAB })));
    f.cx.run_until_parked();
    assert_eq!(f.calls(cmd::LIBRARY_HOOKS).len(), before + 1);
}

/// A box cleared for Codex leaves no row, and what goes on is said instead.
#[gpui::test]
fn a_box_cleared_for_codex_says_when_it_stops(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    let mut after = f.host.answers_of(cmd::LIBRARY_HOOKS);
    after["hooks"][0]["accounts"].as_array_mut().unwrap().pop();
    f.host.answer(cmd::LIBRARY_HOOK_ACCOUNTS, after);
    act(&mut f, "find", "guard-main");
    act(&mut f, "untick", "codex/main");
    assert!(says(&mut f).1.is_some_and(|text| text.contains("codex/main") && text.contains("until they end")));
    act(&mut f, "reload", "");
    act(&mut f, "find", "guard-main");
    act(&mut f, "tick", "claude/lab");
    assert_eq!(says(&mut f).1, None, "until the next click");
}

/// The second click of a double click on **Look at it…** approves nothing.
#[gpui::test]
fn a_yes_waits_for_the_dialog_to_be_up_a_moment(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    fill(&mut f, "exit 2");
    act(&mut f, "look", "");
    act(&mut f, "end", "");
    act(&mut f, "allow", "");
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_APPROVE), Vec::<Value>::new());
    arm(&mut f);
    act(&mut f, "allow", "");
    assert_eq!(f.calls(cmd::LIBRARY_HOOK_APPROVE).len(), 1);
}

#[gpui::test]
fn an_edit_ticks_nothing_and_makes_no_second_hook(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    act(&mut f, "find", "guard-main");
    act(&mut f, "edit", "");
    act(&mut f, "text", "exit 2");
    act(&mut f, "look", "");
    arm(&mut f);
    act(&mut f, "end", "");
    act(&mut f, "allow", "");
    let sent = &f.calls(cmd::LIBRARY_HOOK_APPROVE)[0];
    assert_eq!((&sent["name"], &sent["accounts"], &sent["new"]), (&json!("guard-main"), &json!([]), &json!(false)));
}

#[gpui::test]
fn a_hook_shared_starts_with_the_accounts_that_have_it_and_takes_their_place(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared-share");
    hooks_act(&mut f, "find", "check_command.py");
    act(&mut f, "share", "");
    let asked = &f.calls(cmd::LIBRARY_HOOK_SHARE)[0];
    assert_eq!((&asked["provider"], &asked["name"], &asked["accountId"]), (&json!("claude"), &json!("work"), &json!("f00d:01")));
    let (ticked, _) = f.library().read_with(f.cx, |v, cx| v.shared_form_state(cx)).unwrap();
    assert_eq!(ticked, ["claude/home", "claude/lab", "claude/work"], "not the one whose hook has more to it");
    // Under a name that is taken it would be that hook's next version.
    act(&mut f, "look", "");
    assert_eq!(up(&mut f), (Some("form"), "There is already a hook called guard-main.".into()));
    act(&mut f, "name", "guard-pushes");
    // Whatever is changed in the form, what gives way is the hook as it was.
    act(&mut f, "matcher", "Bash");
    act(&mut f, "timeout", "60");
    act(&mut f, "look", "");
    arm(&mut f);
    act(&mut f, "end", "");
    act(&mut f, "allow", "");
    let was = json!({ "event": "PreToolUse", "matcher": "Bash|PowerShell", "timeout": 10, "interpreter": "bash",
        "source": "E:\\Hooks\\guard_main.sh" });
    let (shown, sent) = (&f.calls(cmd::LIBRARY_HOOK_VIEW)[0], &f.calls(cmd::LIBRARY_HOOK_APPROVE)[0]);
    assert_eq!((&shown["form"]["matcher"], &shown["accounts"].as_array().unwrap().len()), (&json!("Bash"), &3));
    assert_eq!((&shown["replaces"], &sent["replaces"]), (&was, &was));
    assert!(sent["covers"].as_array().unwrap().iter().all(|c| c["replaces"] == true), "{sent}");
}

/// An event that only one CLI has takes the other's accounts off the form.
#[gpui::test]
fn a_form_goes_only_to_the_clis_that_have_its_event(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    fill(&mut f, "exit 0");
    act(&mut f, "for", "claude/work");
    act(&mut f, "for", "codex/main");
    act(&mut f, "event", "Notification");
    let (ticked, _) = f.library().read_with(f.cx, |v, cx| v.shared_form_state(cx)).unwrap();
    assert_eq!(ticked, ["claude/work"]);
}

#[gpui::test]
fn a_box_sends_its_own_click_and_a_row_what_was_shown_of_it(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared-states");
    act(&mut f, "find", "guard-main");
    act(&mut f, "untick", "claude/work");
    act(&mut f, "tick", "codex/spare");
    assert_eq!(
        f.calls(cmd::LIBRARY_HOOK_ACCOUNTS),
        [
            json!({ "name": "guard-main", "tick": [], "untick": ["claude/work"] }),
            json!({ "name": "guard-main", "tick": ["codex/spare"], "untick": [] }),
        ]
    );
    act(&mut f, "row", "claude/home");
    assert_eq!(up(&mut f).0, Some("question"));
    act(&mut f, "remove", "0");
    act(&mut f, "yes", "");
    act(&mut f, "row", "codex/lab");
    act(&mut f, "yes", "");
    let effects = json!({ "hooks": [
        { "event": "PreToolUse", "runs": "python3 E:\\Hooks\\check_secrets.py", "own": false, "fate": "needsReview" },
        { "event": "PreToolUse", "runs": "python3 E:\\Hooks\\write_log.py", "own": false, "fate": "onNeedsReview" },
    ] });
    assert_eq!(
        f.calls(cmd::LIBRARY_HOOK_SETTLE),
        [
            json!({ "name": "guard-main", "account": "claude/home",
                "choice": { "action": "putBack", "remove": [], "revision": "opened", "effects": null } }),
            json!({ "name": "guard-main", "account": "codex/lab", "choice": { "action": "update", "effects": effects } }),
        ]
    );
    // Nothing to answer on an account that runs it.
    act(&mut f, "row", "codex/main");
    assert_eq!(up(&mut f).0, None);
}

/// Where putting it back moves other hooks the core does nothing yet: the
/// same is asked again with that said.
#[gpui::test]
fn putting_back_what_moves_other_hooks_asks_again(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared-states");
    let mut moves = f.host.answers_of(cmd::LIBRARY_HOOKS);
    let effects = moves["hooks"][0]["accounts"][4]["standing"]["effects"].clone();
    moves["hooks"][0]["accounts"][1]["standing"] = json!({ "state": "moves", "effects": effects, "update": true, "now": "nothing" });
    f.host.answer(cmd::LIBRARY_HOOK_SETTLE, moves);
    act(&mut f, "find", "guard-main");
    act(&mut f, "row", "claude/home");
    act(&mut f, "yes", "");
    assert_eq!(up(&mut f).0, Some("question"));
    act(&mut f, "yes", "");
    let sent = f.calls(cmd::LIBRARY_HOOK_SETTLE);
    let place = json!([{ "event": "PreToolUse", "group": 1, "handler": 0 }]);
    assert_eq!((&sent[0]["choice"]["remove"], &sent[0]["choice"]["effects"]), (&place, &Value::Null));
    assert_eq!((&sent[1]["choice"]["remove"], &sent[1]["choice"]["effects"]), (&place, &effects));
}

#[gpui::test]
fn a_renamed_hook_is_followed_and_a_refusal_is_said(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    act(&mut f, "find", "guard-main");
    f.host.fail(cmd::LIBRARY_HOOK_RENAME, Some("There is already a hook called other."));
    act(&mut f, "rename", "other");
    act(&mut f, "yes", "");
    assert_eq!(up(&mut f), (Some("name"), "There is already a hook called other.".into()), "with what was typed");
    act(&mut f, "back", "");
    assert_eq!(up(&mut f), (None, String::new()));
    f.host.fail(cmd::LIBRARY_HOOK_RENAME, None);
    let mut renamed = f.host.answers_of(cmd::LIBRARY_HOOKS);
    renamed["hooks"][0]["name"] = json!("guard-branches");
    f.host.answer(cmd::LIBRARY_HOOK_RENAME, renamed);
    act(&mut f, "rename", "guard-branches");
    act(&mut f, "yes", "");
    assert_eq!(f.library().read_with(f.cx, |v, _| v.selected.clone()), Some(Sel::Shared("guard-branches".into())));
}

#[gpui::test]
fn what_was_typed_goes_only_after_a_question_and_outlives_the_core(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    fill(&mut f, "exit 2");
    act(&mut f, "look", "");
    act(&mut f, "back", "");
    assert_eq!(up(&mut f).0, Some("form"), "from the approval back to the form");
    act(&mut f, "look", "");
    f.connect(2);
    f.cx.run_until_parked();
    assert_eq!(up(&mut f).0, Some("form"), "what another core showed is not approved on this one");
    assert_eq!(f.library().read_with(f.cx, |v, cx| v.shared_form_state(cx)).unwrap().1, "exit 2");
    act(&mut f, "back", "");
    assert_eq!(up(&mut f).0, Some("question"));
    act(&mut f, "back", "");
    assert_eq!(up(&mut f).0, Some("form"));
    act(&mut f, "back", "");
    act(&mut f, "yes", "");
    assert_eq!(up(&mut f).0, None);
}

#[gpui::test]
fn a_look_asked_before_a_change_does_not_undo_what_it_answered(cx: &mut TestAppContext) {
    let mut f = shared(cx, "library-shared");
    let mut after = f.host.answers_of(cmd::LIBRARY_HOOKS);
    let before = after.clone();
    after["hooks"][0]["accounts"] = json!([]);
    f.host.answer(cmd::LIBRARY_HOOK_ACCOUNTS, after);
    act(&mut f, "find", "guard-main");
    f.host.defer(cmd::LIBRARY_HOOKS);
    act(&mut f, "reload", "");
    act(&mut f, "untick", "claude/work");
    assert!(f.host.resolve(cmd::LIBRARY_HOOKS, Ok(before)));
    f.cx.run_until_parked();
    let said = f.library().read_with(f.cx, |v, cx| v.sentence(cx));
    assert!(said.starts_with("Runs nowhere"), "{said}");
}

/// The Library's entry is on its hook's page alone; an environment's word for
/// one of its hooks is none.
#[gpui::test]
fn an_accounts_own_list_leaves_out_the_librarys_entries(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| {
        answer(host, &FakeHost::new(), "library-shared");
        host.respond(cmd::ACCOUNT_HOOKS, |args| {
            let mut files = crate::library::demo::hooks(false, args);
            for hook in files[0]["hooks"].as_array_mut().into_iter().flatten().filter(|h| h["runs"].to_string().contains("check_command")) {
                hook["library"] = json!("guard-main");
            }
            files
        });
    });
    let listed = f.library().read_with(f.cx, |v, cx| v.listed(cx));
    let names: Vec<_> = listed.iter().map(|(name, _)| name.as_str()).collect();
    assert!(names.contains(&"guard-main") && names.contains(&"notify.ps1") && !names.contains(&"check_command.py"), "{names:?}");
    let shorts: Vec<_> = listed.iter().filter(|(name, _)| name == "guard-main").map(|(_, short)| short.as_str()).collect();
    assert_eq!(shorts, ["Shared · claude/work and codex/main"]);
}

#[gpui::test]
fn an_environments_window_asks_for_no_shared_hook(cx: &mut TestAppContext) {
    let mut f = open_as(cx, |host| host.session_paths_as(crate::SessionPaths::GuestLinux(1)));
    f.library();
    act(&mut f, "add", "");
    assert_eq!(up(&mut f).0, None);
    assert_eq!(f.calls(cmd::LIBRARY_HOOKS), Vec::<Value>::new());
}

/// The driver reads what the page says: the hook's sentence and each account.
#[gpui::test]
fn the_driver_reads_what_a_hooks_page_says(cx: &mut TestAppContext) {
    let told = |f: &mut Fixture<'_>| f.library().read_with(f.cx, |v, cx| v.hook_told(cx));
    let mut f = shared(cx, "library-shared");
    assert!(told(&mut f).is_empty(), "no hook's page is up");
    act(&mut f, "find", "guard-main");
    let runs = told(&mut f);
    assert!(runs[0].starts_with("Runs on ") && runs.contains(&"claude/work: Runs".into()), "{runs:?}");
    let mut f = shared(cx, "library-shared-broken");
    act(&mut f, "find", "guard-main");
    let stopped = told(&mut f);
    assert!(
        stopped[0].starts_with("Runs nowhere: ") && stopped.iter().any(|line| line.starts_with("codex/main: Does not run")),
        "{stopped:?}"
    );
}
