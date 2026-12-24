//! A Stop refused as work runs in the environment: the page says why, once,
//! for as long as it holds.

use super::*;
use crate::Host;

const BOX: char = 'b';
const BUSY: &str = "This environment still has work running. Let its sessions, sign-ins, helpers, and removals finish first.";

fn list(status: &str, docker: Option<&str>) -> Value {
    json!({
        "revision":1,"available":docker.is_none(),"canCreate":docker.is_none(),"statusError":docker,
        "environments":[{
            "id":BOX.to_string().repeat(32),"name":"dev-box","status":status,"containerId":"c","volume":"dev-box-luna","fingerprint":"f",
        }],
    })
}

/// What runs in it, as its own core says.
fn sessions(f: &mut Fixture<'_>, guest: &FakeHost, revision: u64, ids: &[&str]) {
    let sessions: Vec<Value> = ids.iter().map(|id| json!({"id":id,"life":{"phase":"ended"}})).collect();
    let state = json!({"revision":revision,"summary":{"sessions":sessions}});
    assert!(f.mailbox.scoped_event(guest.binding(), crate::status::event::POWER_STATE, state, 100, || true));
    f.cx.run_until_parked();
}

fn stop(f: &mut Fixture<'_>) {
    f.cx.update(|window, cx| assert!(super::super::drive("environment", "stop dev-box", window, cx)));
    f.cx.run_until_parked();
    press(f, "environment-confirm");
}

/// The list says `status` of it from now on, and is read again.
fn looks(f: &mut Fixture<'_>, status: &str, docker: Option<&str>) {
    f.host.answer(cmd::ENVIRONMENT_LIST, list(status, docker));
    f.cx.update(|_, cx| {
        let core = crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap().core;
        core.update(cx, |_, cx| cx.emit(crate::environments::EnvironmentGrantsChanged));
    });
    f.cx.run_until_parked();
}

/// What the page says went wrong.
fn whys(f: &mut Fixture<'_>) -> Vec<String> {
    let Some(Open::Environments(panel)) = f.open() else { panic!("the panel is up") };
    panel.read_with(f.cx, |v, cx| v.said("dev-box", cx)).expect("it is listed").1
}

/// `dev-box` with `ids` running in it, on its page, a Stop just refused.
fn refused<'a>(cx: &'a mut TestAppContext, ids: &[&str]) -> (Fixture<'a>, Arc<FakeHost>) {
    let mut f = open_as(cx, |host| {
        host.answer(cmd::ENVIRONMENT_LIST, list("Running", None));
        host.fail(cmd::ENVIRONMENT_STOP, Some(BUSY));
    });
    let (_, guest) = accounts_targets::add(&mut f, "dev-box", BOX, "up");
    sessions(&mut f, &guest, 1, ids);
    f.environments();
    stop(&mut f);
    assert_eq!(f.calls(cmd::ENVIRONMENT_STOP).len(), 1);
    assert_eq!(whys(&mut f), [format!("It was not stopped. {BUSY}")]);
    (f, guest)
}

#[gpui::test]
fn a_refusal_goes_with_the_work_that_was_its_reason(cx: &mut TestAppContext) {
    let (mut f, guest) = refused(cx, &["one", "two"]);
    sessions(&mut f, &guest, 2, &["two"]);
    assert_eq!(whys(&mut f).len(), 1, "one still runs");
    sessions(&mut f, &guest, 3, &[]);
    assert!(whys(&mut f).is_empty());
    sessions(&mut f, &guest, 4, &["later"]);
    assert!(whys(&mut f).is_empty(), "work begun later did not refuse it");
    stop(&mut f);
    assert_eq!(whys(&mut f).len(), 1, "the next refusal is said again");
}

/// A sign-in or a process of its own that held it is on no board.
#[gpui::test]
fn a_refusal_with_no_session_seen_stays(cx: &mut TestAppContext) {
    let (mut f, guest) = refused(cx, &[]);
    sessions(&mut f, &guest, 2, &[]);
    looks(&mut f, "Running", None);
    assert_eq!(whys(&mut f).len(), 1);
}

#[gpui::test]
fn a_refusal_goes_as_the_environment_stops(cx: &mut TestAppContext) {
    let (mut f, _) = refused(cx, &["one"]);
    looks(&mut f, "Stopped", None);
    assert!(whys(&mut f).is_empty());
}

/// Docker gives no answer, as `silent` has it: one message, over the panel.
fn goes_with_docker(cx: &mut TestAppContext, silent: &str) {
    let (mut f, _) = refused(cx, &["one"]);
    looks(&mut f, "Engine unavailable", Some(silent));
    assert!(whys(&mut f).is_empty());
    assert!(f.cx.debug_bounds("environment-docker").is_some());
    looks(&mut f, "Running", None);
    assert!(f.cx.debug_bounds("environment-docker").is_none());
    assert!(whys(&mut f).is_empty(), "nor is it back with Docker");
}

#[gpui::test]
fn a_refusal_goes_as_docker_stops_answering(cx: &mut TestAppContext) {
    goes_with_docker(cx, "Waiting for Docker Desktop…");
}

#[gpui::test]
fn a_refusal_goes_with_docker_down(cx: &mut TestAppContext) {
    goes_with_docker(cx, "Docker Desktop is unavailable. Start it and retry.");
}

#[gpui::test]
fn a_refusal_goes_as_something_else_is_asked_of_it(cx: &mut TestAppContext) {
    let (mut f, _) = refused(cx, &["one"]);
    f.host.fail(cmd::ENVIRONMENT_STOP, None);
    f.host.defer(cmd::ENVIRONMENT_STOP);
    stop(&mut f);
    assert!(whys(&mut f).is_empty());
}
