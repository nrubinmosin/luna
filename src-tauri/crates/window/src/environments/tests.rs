//! What the page says of an environment and offers for it, state by state.
use super::state::{Act, Seen, Standing, Tone, delivered, standing};
use super::store::Docker;
use super::{Doing, Environment};
use crate::dto::{CoreState, LinkState};
use crate::panels::cmd;
use serde_json::{Value, json};

struct Case {
    row: Value,
    docker: Docker,
    doing: Option<Doing>,
    failed: Option<(&'static str, Option<&'static str>)>,
    start_failed: Option<&'static str>,
    link: Option<LinkState>,
    accounts: Option<usize>,
}

/// An environment as Docker and the core have it when all is well, with what
/// a test changes in it.
fn row(more: Value) -> Case {
    let mut row = json!({
        "id":"a".repeat(32),"name":"work","containerId":"c","digest":"old","volume":"work-luna","fingerprint":"fp","removable":true,"status":"Running",
    });
    row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    Case { row, docker: Docker::Up, doing: None, failed: None, start_failed: None, link: None, accounts: Some(1) }
}

impl Case {
    fn link(mut self, state: LinkState) -> Case {
        self.link = Some(state);
        self
    }

    fn standing(&self) -> Standing {
        let row: Environment = serde_json::from_value(self.row.clone()).unwrap();
        let link = self.link.map(|state| CoreState { state, core: None, error: None, revision: 1, ..Default::default() });
        standing(&Seen {
            row: &row,
            revision: 1,
            docker: &self.docker,
            doing: self.doing,
            at: None,
            failed: self.failed,
            start_failed: self.start_failed,
            link: link.as_ref(),
            control: None,
            accounts: self.accounts,
            held: false,
        })
    }
}

fn say(s: &Standing) -> String {
    format!("{}work{}", s.say.0, s.say.1)
}

const UNSURE: &str = "Docker guest state could not be verified as stopped. Retry.";
const BLOCKED: &str = "Cleanup blocked by a receipt or resource mismatch";

/// A row whose check could not tell how it is: asked again, and nothing may
/// be done to it.
fn unsure(more: Value) -> Case {
    let mut case = row(more);
    case.row.as_object_mut().unwrap().extend([
        ("status".to_owned(), UNSURE.into()),
        ("statusRetry".to_owned(), true.into()),
        ("removable".to_owned(), false.into()),
    ]);
    case
}

/// A row Luna may only forget.
fn blocked(more: Value) -> Case {
    let mut case = row(more);
    case.row.as_object_mut().unwrap().extend([
        ("status".to_owned(), BLOCKED.into()),
        ("removable".to_owned(), false.into()),
        ("forgetResources".to_owned(), json!(["volume work-luna"])),
    ]);
    case
}

/// An update that broke off as another container had the name it needed.
fn name_taken() -> Case {
    blocked(json!({"provisioning":"missingReceipt","recovery":{"nonce":"n","candidateDigest":"new"}}))
}

/// What a button of the page asks the core for.
fn asks(act: Act) -> &'static str {
    act.command().unwrap_or(act.key())
}

/// Each state's sentence, what its one main button asks the core for, what
/// stands beside it and what is under More.
#[test]
fn each_state_has_its_sentence_and_what_can_be_done() {
    use Act::{FinishUpdate, Forget, Remove, Stop, Terminal, Update};
    let offer = json!({"offeredDigest":"new"});
    let stopped = |more: Value| {
        let mut case = row(more).link(LinkState::Stopped);
        case.row["status"] = "Stopped".into();
        case
    };
    // Nothing is known of it yet, so nothing may be done to it.
    let unknown = |status: &str| row(json!({"status":status,"removable":false,"statusRetry":true}));
    let half = |state: &str| row(json!({"status":"Needs recovery","provisioning":state}));
    let recovery = json!({"status":"Needs recovery","removable":false,"recovery":{"nonce":"n","candidateDigest":"new"}});
    let older = json!({"status":"Older environment layout","provisioning":"legacyLayout","recreate":true});
    let older_sentence = "work was made by an older version of Luna, and this one cannot use it.";
    let foreign = "What Docker has for work is not what Luna made.";
    let runs: &[Act] = &[Terminal, Stop];
    let updates: &[Act] = &[Update, Terminal, Stop];
    type Row<'a> = (Case, &'a str, Option<&'static str>, &'a [Act], &'a [Act]);
    let cases: Vec<Row<'_>> = vec![
        (row(json!({})).link(LinkState::Up), "work is running.", None, runs, &[Remove]),
        (
            Case { accounts: Some(0), ..row(json!({})).link(LinkState::Up) },
            "work is running. Add an account to start a chat in it.",
            Some("add-account"),
            runs,
            &[Remove],
        ),
        (
            row(offer.clone()).link(LinkState::Up),
            "work is running, and an update for it is ready.",
            Some(cmd::ENVIRONMENT_UPDATE),
            runs,
            &[Remove],
        ),
        (row(json!({})).link(LinkState::Starting), "Luna is connecting to work…", None, runs, &[Remove]),
        (
            row(json!({})).link(LinkState::Down),
            "work runs, but Luna has no contact with it.",
            Some(cmd::ENVIRONMENT_ATTACH),
            runs,
            &[Remove],
        ),
        (
            row(offer.clone()).link(LinkState::Down),
            "work runs, but Luna has no contact with it.",
            Some(cmd::ENVIRONMENT_ATTACH),
            updates,
            &[Remove],
        ),
        (
            row(offer.clone()).link(LinkState::Mismatch),
            "work runs another version of Luna, so this window cannot use it.",
            Some(cmd::ENVIRONMENT_UPDATE),
            runs,
            &[Remove],
        ),
        (
            row(json!({})).link(LinkState::Mismatch),
            "work runs another version of Luna, so this window cannot use it.",
            Some(cmd::ENVIRONMENT_LIST),
            runs,
            &[Remove],
        ),
        (stopped(json!({})), "work is stopped. Nothing in it runs.", Some(cmd::ENVIRONMENT_START), &[], &[Remove]),
        (stopped(offer), "work is stopped. Nothing in it runs.", Some(cmd::ENVIRONMENT_START), &[Update], &[Remove]),
        (Case { start_failed: Some("No."), ..stopped(json!({})) }, "work did not start.", Some(cmd::ENVIRONMENT_START), &[], &[Remove]),
        (unknown("Checking"), "Luna is looking how work is…", None, &[], &[]),
        (unknown("Guest starting"), "work is starting…", None, &[], &[]),
        (unknown("Waiting for Docker Desktop"), "Docker does not say yet how work is.", None, &[], &[]),
        (unknown("Engine unavailable"), "work cannot be used now: Docker Desktop does not answer.", None, &[], &[]),
        (
            row(json!({"status":"Engine unavailable","removable":false,"forgetResources":["volume work-luna"]})),
            "work cannot be used now: Docker Desktop does not answer.",
            None,
            &[],
            &[Forget],
        ),
        (unknown("Restarting"), "work starts and stops again and again.", Some(cmd::ENVIRONMENT_LIST), &[], &[]),
        (
            row(json!({"status":"Different Docker engine","removable":false,"forgetResources":["volume work-luna"]})),
            "work is in another Docker engine.",
            Some(cmd::ENVIRONMENT_FORGET),
            &[],
            &[],
        ),
        (
            row(json!({"status":"Needs recovery","removing":true})),
            "work was not removed completely.",
            Some(cmd::ENVIRONMENT_REMOVE),
            &[],
            &[],
        ),
        (unsure(json!({"removing":true})), "work was not removed completely.", Some(cmd::ENVIRONMENT_LIST), &[], &[]),
        (blocked(json!({"removing":true})), "work was not removed completely.", Some(cmd::ENVIRONMENT_FORGET), &[], &[]),
        (row(recovery.clone()), "An update of work broke off halfway.", Some(cmd::ENVIRONMENT_RECOVER), &[], &[]),
        (unsure(recovery.clone()), "An update of work broke off halfway.", Some(cmd::ENVIRONMENT_LIST), &[FinishUpdate], &[]),
        (blocked(recovery), "An update of work broke off halfway.", Some(cmd::ENVIRONMENT_FORGET), &[FinishUpdate], &[]),
        (name_taken(), "An update of work broke off halfway.", Some(cmd::ENVIRONMENT_RECOVER), &[], &[Forget]),
        (blocked(json!({})), foreign, Some(cmd::ENVIRONMENT_FORGET), &[], &[]),
        (blocked(json!({"provisioning":"retryCreation"})), foreign, Some(cmd::ENVIRONMENT_FORGET), &[], &[]),
        (row(json!({"status":"Needs recovery"})), "Part of work is missing in Docker.", Some(cmd::ENVIRONMENT_REMOVE), &[], &[]),
        (row(older.clone()), older_sentence, Some(cmd::ENVIRONMENT_REMOVE), &[], &[]),
        (row(json!({"provisioning":"legacyLayout","recreate":true})), older_sentence, Some(cmd::ENVIRONMENT_REMOVE), &[Stop], &[]),
        (unsure(older), older_sentence, Some(cmd::ENVIRONMENT_LIST), &[], &[]),
        (half("retryCreation"), "work is only half made.", Some(cmd::ENVIRONMENT_CREATE), &[], &[Remove]),
        (unsure(json!({"provisioning":"retryCreation"})), "work is only half made.", Some(cmd::ENVIRONMENT_CREATE), &[], &[]),
        (half("unknownRecovery"), "work is only half made, and Luna cannot tell why.", Some(cmd::ENVIRONMENT_REMOVE), &[], &[]),
        (half("imageUnavailable"), "The image work was to be made from can no longer be used.", Some(cmd::ENVIRONMENT_REMOVE), &[], &[]),
        (half("nameConflict"), "Another container in Docker has the name of work.", Some(cmd::ENVIRONMENT_REMOVE), &[], &[]),
        (half("missingReceipt"), "Luna has no record that work in Docker is its own.", Some(cmd::ENVIRONMENT_REMOVE), &[], &[]),
        (half("wrongVolume"), "The Docker volume of work is not set up as Luna makes it.", Some(cmd::ENVIRONMENT_REMOVE), &[], &[]),
        (half("replacedVolume"), "The Docker volume of work was replaced by another.", Some(cmd::ENVIRONMENT_REMOVE), &[], &[]),
        (unsure(json!({})), "Luna could not check how work is in Docker.", Some(cmd::ENVIRONMENT_LIST), &[], &[]),
    ];
    for (case, sentence, main, beside, more) in cases {
        let s = case.standing();
        // Luna opens a terminal on Windows x64 alone.
        let here = |act: &&Act| **act != Terminal || cfg!(all(windows, target_arch = "x86_64"));
        let beside: Vec<_> = beside.iter().filter(here).copied().collect();
        assert_eq!((say(&s).as_str(), s.main.map(asks)), (sentence, main), "{}", case.row);
        assert_eq!((s.beside.as_slice(), s.more.as_slice()), (beside.as_slice(), more), "{}", case.row);
        assert!(!s.word.is_empty(), "{}", case.row);
        let env: Environment = serde_json::from_value(case.row.clone()).unwrap();
        for act in s.main.iter().chain(&s.beside).chain(&s.more) {
            // What a button asks for, the row must let it ask for.
            let command = asks(*act);
            let may = match act {
                Update | FinishUpdate => env.intent(1).is_some_and(|(offered, _)| offered == command),
                Act::Start | Stop | Remove | Forget => env.lifecycle(1, command).is_some(),
                Act::Connect | Terminal => env.can_attach(),
                Act::Make | Act::Drop | Act::AddAccount | Act::Look => true,
            };
            assert!(may, "{act:?}: {}", case.row);
        }
        // With only a look to offer, the help sends nobody to another button.
        let elsewhere = ["Forget takes", "remove it, and"].iter().any(|to| s.hint.contains(to));
        assert!(s.main != Some(Act::Look) || !elsewhere, "{}: {}", case.row, s.hint);
    }
}

/// The way that keeps everything is named first, and nothing sends the person
/// to Forget.
#[test]
fn a_taken_name_is_freed_before_the_update_is_finished() {
    let s = name_taken().standing();
    assert!(s.hint.contains("in Docker Desktop first, then finish the update") && !s.hint.contains("Forget"), "{}", s.hint);
}

/// The link says what is in the way at a mismatch; the control line's trouble
/// is of the same cause and names another.
#[test]
fn a_mismatch_is_not_put_on_docker() {
    let case = row(json!({"offeredDigest":"new"}));
    let row: Environment = serde_json::from_value(case.row).unwrap();
    for (state, said) in [(LinkState::Mismatch, false), (LinkState::Down, true)] {
        let link = CoreState { state, core: None, error: None, revision: 1, ..Default::default() };
        let s = standing(&Seen {
            row: &row,
            revision: 1,
            docker: &Docker::Up,
            doing: None,
            at: None,
            failed: None,
            start_failed: None,
            link: Some(&link),
            control: Some("Check Docker Desktop."),
            accounts: Some(1),
            held: false,
        });
        assert_eq!(s.why.iter().any(|why| why.contains("Check Docker Desktop")), said, "{state:?}");
    }
}

/// A core of this build that refused the window is no other version of Luna,
/// and nothing promises to try again by itself.
#[test]
fn a_core_of_this_build_that_refused_is_not_called_another_version() {
    let row: Environment = serde_json::from_value(row(json!({})).row).unwrap();
    let why = "Luna in the environment refused this window: no.";
    let said = |state, core: Option<crate::dto::Core>, error: Option<&str>| {
        let link = CoreState { state, core, error: error.map(String::from), revision: 1, ..Default::default() };
        standing(&Seen {
            row: &row,
            revision: 1,
            docker: &Docker::Up,
            doing: None,
            at: None,
            failed: None,
            start_failed: None,
            link: Some(&link),
            control: None,
            accounts: Some(1),
            held: false,
        })
    };
    let refused = said(LinkState::Down, Some(crate::demo::core()), Some(why));
    assert_eq!(say(&refused), "work runs, but Luna has no contact with it.");
    assert_eq!((refused.why.as_slice(), refused.hint), ([why.to_owned()].as_slice(), "What runs in it goes on."));
    assert_eq!(refused.main, Some(Act::Connect));
    assert!(said(LinkState::Down, None, None).hint.starts_with("Luna keeps trying by itself."));
    assert!(say(&said(LinkState::Mismatch, Some(crate::demo::core()), None)).contains("another version of Luna"));
}

/// The buttons whose words are not the act's own.
#[test]
fn what_is_done_again_is_called_so() {
    let mut again = row(json!({"status":"Stopped"})).link(LinkState::Stopped);
    assert_eq!(again.standing().main_label(), Some("Start"));
    again.start_failed = Some("No.");
    assert_eq!(again.standing().main_label(), Some("Try again"));
    assert_eq!(row(json!({"status":"Needs recovery"})).standing().main_label(), Some("Remove…"));
    assert_eq!(row(json!({"status":"Needs recovery","removing":true})).standing().main_label(), Some("Finish removing…"));
}

/// What the check found is said wherever the sentence does not say it.
#[test]
fn the_check_says_why_whatever_broke_off() {
    let recovery = json!({"recovery":{"nonce":"n","candidateDigest":"new"}});
    let runs = "Luna could not make sure that it is stopped. Something in it may still run.";
    let foreign = "What Docker has for it is not what Luna made.";
    for more in [json!({}), json!({"removing":true}), recovery.clone(), json!({"provisioning":"unknownRecovery"})] {
        assert_eq!(unsure(more.clone()).standing().why, [runs], "{more}");
    }
    for more in [json!({"removing":true}), recovery] {
        assert_eq!(blocked(more.clone()).standing().why, [foreign], "{more}");
    }
    for case in [blocked(json!({})), row(json!({"status":"Needs recovery","removing":true})), row(json!({"status":"Restarting"}))] {
        assert!(case.standing().why.is_empty(), "the sentence says it: {}", case.row);
    }
}

/// Nothing Luna cannot remove or forget is offered so: there is still a way
/// to look again.
#[test]
fn what_luna_may_not_touch_is_only_looked_at_again() {
    for more in [
        json!({"status":"Needs recovery","removable":false}),
        json!({"status":"Different Docker engine"}),
        json!({"status":"Needs recovery","provisioning":"wrongVolume","removable":false}),
    ] {
        let s = row(more).standing();
        assert_eq!((s.main, s.more.len()), (Some(Act::Look), 0), "{}", say(&s));
    }
}

/// Work under way takes the page over, whatever the last check said.
#[test]
fn work_under_way_has_no_button_to_press() {
    for doing in
        [Doing::Starting, Doing::Stopping, Doing::Removing, Doing::Updating, Doing::Finishing, Doing::Forgetting, Doing::Connecting]
    {
        let s = Case { doing: Some(doing), ..row(json!({})).link(LinkState::Up) }.standing();
        assert!(s.tone == Tone::Busy && s.main.is_none() && s.beside.is_empty() && s.more.is_empty(), "{doing:?}");
    }
    // Its folders and networks change while it runs on.
    let s = Case { doing: Some(Doing::Folders), ..row(json!({})).link(LinkState::Up) }.standing();
    assert_eq!((say(&s).as_str(), s.ready), ("work is running.", false));
}

/// A running one stays in use while Docker is looked at, still starts or is
/// silent.
#[test]
fn an_environment_in_contact_stays_usable_while_docker_is_silent() {
    for status in ["Checking", "Inspection in progress", "Engine unavailable", "Waiting for Docker Desktop", "Guest starting"] {
        for docker in [Docker::Unknown, Docker::Waiting, Docker::Down("No pipe.".into())] {
            let case = Case { docker, ..row(json!({"status":status})).link(LinkState::Up) };
            let s = case.standing();
            assert!(s.on && s.grants && say(&s) == "work is running.", "{status}: {}", say(&s));
        }
    }
}

/// The line over the panel is the one message about a silent Docker: no page
/// repeats it, or shows what failed because of it.
#[test]
fn a_silent_docker_is_not_said_of_each_environment() {
    let told = json!({
        "statusDetail":"Docker Desktop is unavailable. Start it and retry.","statusRetry":true,
        "lifecycleFailure":"No answer.","statusReadError":"No answer.",
    });
    for (docker, statuses, sentence) in [
        (Docker::Down(String::new()), &["Engine unavailable", "Running", "Stopped"][..], "work cannot be used now."),
        (Docker::Waiting, &["Engine unavailable", "Waiting for Docker Desktop"][..], "Luna does not know yet how work is."),
    ] {
        for status in statuses {
            let mut case = Case { docker: docker.clone(), failed: Some(("No answer.", Some(cmd::ENVIRONMENT_STOP))), ..row(told.clone()) };
            case.row["status"] = (*status).into();
            let s = case.link(LinkState::Down).standing();
            assert_eq!((say(&s).as_str(), s.why.len()), (sentence, 0), "{status}");
            assert!(!s.word.contains("Docker") && !s.hint.contains("Docker"), "{status}");
        }
    }
}

#[test]
fn a_failure_says_what_did_not_happen_once() {
    let why = |command, status: &str| {
        let case = Case { failed: Some(("It is busy.", command)), ..row(json!({"status":status,"lifecycleFailure":"It is busy."})) };
        case.link(LinkState::Up).standing().why
    };
    assert_eq!(why(Some(cmd::ENVIRONMENT_STOP), "Running"), ["It was not stopped. It is busy."]);
    assert_eq!(why(Some(cmd::ENVIRONMENT_REMOVE), "Running"), ["It was not removed. It is busy."]);
    assert_eq!(why(Some(cmd::ENVIRONMENT_UPDATE), "Running"), ["The update did not work. It is busy."]);
    assert_eq!(why(None, "Running"), ["The update did not work. It is busy."]);
    assert!(why(Some(cmd::ENVIRONMENT_START), "Running").is_empty(), "it started after all");
}

/// Update shows in the list too, beside whatever else is said there.
#[test]
fn an_update_shows_in_the_list() {
    let s = row(json!({"offeredDigest":"new"})).link(LinkState::Up).standing();
    assert_eq!((s.line().as_str(), s.marked()), ("running, update ready", true));
    let s = row(json!({"offeredDigest":"new","status":"Stopped"})).link(LinkState::Stopped).standing();
    assert_eq!((s.line().as_str(), s.beside.contains(&Act::Update)), ("stopped, update ready", true));
}

#[test]
fn the_delivery_is_said_in_words() {
    assert_eq!(delivered(None), ("Not known yet.".into(), false));
    assert_eq!(delivered(Some("Settings applied · Library applied")), ("Up to date.".into(), false));
    assert_eq!(delivered(Some("Settings pending · Library applied")), ("On their way. Settings pending · Library applied.".into(), true));
    assert!(delivered(Some("Settings failed. No room. · Library applied")).0.starts_with("Not all arrived."));
}
