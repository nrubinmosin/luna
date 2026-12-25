//! A helper's permission that no session above it may allow, put to the
//! operator (docs/adr/0046-authority-is-one-bit.md).
//!
//! Each permission a helper's CLI holds is watched from the moment it is held
//! (`watch`), so that it never waits on a session that cannot settle it. With
//! no live session above it that runs unrestricted and has heard of the ask,
//! the operator is asked at once, and their time starts then. One that has
//! (`told`: a notice that went in, or a `wait` that came back with it) has it
//! to itself for a while, a shorter one if it is in no turn, and is then taken
//! not to answer (`Times`). So has, briefly, one that is about to hear of it.
//!
//! A session above that cannot allow may still say so (`answer_asking`): its
//! `allow` waits on the same request, and its `allow: false` settles the ask,
//! which takes the request back.

use crate::agents::ask::{state_of, Ask};
use crate::agents::authority;
use crate::agents::operator::{self, Named, Question, Verdict};
use crate::agents::registry::{is_dev, parent_of, reg, Registry};
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

/// How long things may take before the operator is asked, or a helper told no.
#[derive(Clone, Copy)]
struct Times {
    /// A session that was told, and is in no turn.
    idle: Duration,
    /// One that was told, whatever it does.
    work: Duration,
    /// One the ask is on its way to: a `wait` it has out, or a notice due as it
    /// is in no turn.
    hear: Duration,
    /// An ask that finds the operator's requests full.
    room: Duration,
}

const TIMES: Times =
    Times { idle: Duration::from_secs(30), work: operator::OPERATOR_WAIT, hear: Duration::from_secs(12), room: operator::OPERATOR_WAIT };

/// How often a held ask is looked at.
const LOOK: Duration = Duration::from_millis(500);

/// Session `key.0` has been told that helper `key.1` asks for the permission
/// `ask_id`. The first telling counts: the time it has runs from there.
pub(super) fn told(r: &mut Registry, key: (String, String), ask_id: String) {
    if r.asks_told.get(&key).is_none_or(|(told, _)| *told != ask_id) {
        r.asks_told.insert(key, (ask_id, Instant::now()));
    }
}

/// `told`, for a `wait` that hands `ask` to its caller.
pub(super) fn told_of(caller: &str, id: &str, ask: Option<&Ask>) {
    let Some(ask_id) = ask.filter(|a| a.kind == "permission").and_then(|a| a.id.clone()) else { return };
    told(&mut reg().lock().unwrap_or_else(|e| e.into_inner()), (caller.to_string(), id.to_string()), ask_id);
}

/// Whether a session above a helper can settle its permission now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Above {
    /// One that may allow has the ask, or is about to.
    Has,
    /// One that may has it, but is in no turn.
    Idle,
    Nobody,
}

/// Who above helper `id` has its permission `ask_id`, held for `held` now.
fn above(id: &str, ask_id: &str, held: Duration, times: &Times) -> Above {
    let mut found = Above::Nobody;
    let mut cur = id.to_string();
    for _ in 0..16 {
        let Some(parent) = parent_of(&cur) else { break };
        if is_dev(&parent) {
            return Above::Has;
        }
        let key = (parent, id.to_string());
        let (told, awaits, owed) = {
            let r = reg().lock().unwrap_or_else(|e| e.into_inner());
            if r.standing.get(&key.0).is_some_and(|s| s.load(SeqCst)) {
                let told = r.asks_told.get(&key).filter(|(told, _)| told == ask_id).map(|(_, at)| at.elapsed());
                (told, r.waits.contains_key(&key) || r.reserved.contains_key(&key), r.owed.get(&key).is_some_and(|o| o.active()))
            } else {
                (None, false, false)
            }
        };
        if told.is_some() || awaits || owed {
            let state = state_of(&key.0).0;
            match told {
                _ if state == "exited" => {}
                Some(ago) if ago >= times.work => {}
                Some(_) if state == "working" => return Above::Has,
                Some(_) => found = Above::Idle,
                // A notice waits for its turn to end, a `wait` does not.
                None if held < times.hear && (awaits || state != "working") => return Above::Has,
                None => {}
            }
        }
        cur = key.0;
    }
    found
}

/// Whether helper `id` still holds the permission `ask_id`.
fn open(id: &str, ask_id: &str) -> bool {
    crate::background::holds_ask(id, ask_id)
}

/// Watches the permission `ask_id` helper `id` has begun to hold, on a thread
/// of its own, until it is settled. The tests that want it say so.
pub(crate) fn watch(id: &str, ask_id: String) {
    #[cfg(test)]
    let Some((wait, times)) = WATCH_FOR_TEST.get() else {
        return;
    };
    #[cfg(not(test))]
    let times = TIMES;
    let of = crate::agents::label(id);
    let id = id.to_string();
    let spawned = std::thread::Builder::new().name(format!("luna-ask-{id}")).spawn(move || {
        #[cfg(test)]
        operator::WAIT_FOR_TEST.set(wait);
        watching(&id, &ask_id, &times);
    });
    if let Err(e) = spawned {
        crate::log::warn("agents", &format!("cannot watch {of}'s ask: {e}"));
    }
}

#[cfg(test)]
thread_local! {
    /// How long the operator has, and the rest of the times, for the asks a
    /// test's thread sees held; None: they are not watched.
    static WATCH_FOR_TEST: std::cell::Cell<Option<(Duration, Times)>> = const { std::cell::Cell::new(None) };
}

fn watching(id: &str, ask_id: &str, times: &Times) {
    let since = Instant::now();
    let mut idle_since: Option<Instant> = None;
    let mut full_since: Option<Instant> = None;
    while open(id, ask_id) {
        let due = match above(id, ask_id, since.elapsed(), times) {
            Above::Nobody => true,
            Above::Has => {
                idle_since = None;
                false
            }
            Above::Idle => idle_since.get_or_insert_with(Instant::now).elapsed() >= times.idle,
        };
        if due {
            // Its own parent is who the request names: whose word was not enough.
            let by = parent_of(id).unwrap_or_else(|| id.to_string());
            match put_up(&by, id, ask_id, &|| open(id, ask_id)).0 {
                Verdict::Full => {
                    if full_since.is_none() {
                        crate::log::warn("agents", &format!("{}: its ask waits, too many requests are up", crate::agents::label(id)));
                    }
                    if full_since.get_or_insert_with(Instant::now).elapsed() >= times.room {
                        crate::log::warn("agents", &format!("{}: its ask is denied, no request came free", crate::agents::label(id)));
                        let _ = tell(id, ask_id, Verdict::Full);
                        return;
                    }
                }
                // A session's own request for the same, which went with its
                // call: asked anew.
                Verdict::Withdrawn => {}
                _ => return,
            }
        }
        std::thread::sleep(LOOK);
    }
}

/// Gives helper `id` what came of its permission `ask_id`: allowed, or not and
/// why.
fn tell(id: &str, ask_id: &str, verdict: Verdict) -> Result<(), String> {
    let allow = verdict == Verdict::Allowed;
    let note = (!allow).then(|| format!("Not allowed: {}.", verdict.why()));
    crate::background::answer(id, Some(ask_id), &[], Some(allow), note.as_deref(), |ask| match ask.kind {
        "permission" => Ok(()),
        _ => Err("not a permission".into()),
    })
}

/// Puts the permission `ask_id` of helper `id` to the operator in `by`'s
/// stead, and gives the helper their answer: a yes to that ask alone, or a no
/// with why. One withdrawn, or one of too many, leaves the ask as it is.
pub(super) fn put_up(by: &str, id: &str, ask_id: &str, still: &dyn Fn() -> bool) -> operator::Outcome {
    let act = |verdict: Verdict| match verdict {
        Verdict::Withdrawn | Verdict::Full => Ok(()),
        _ => tell(id, ask_id, verdict),
    };
    let (ask, covers) = match crate::background::open_ask(id, Some(ask_id)) {
        Ok(open) => open,
        Err(why) => return (Verdict::Withdrawn, Err(why)),
    };
    let covers = match covers {
        Ok(covers) => covers,
        Err(why) => {
            crate::log::warn("agents", &format!("{}: its ask is denied unseen: {why}", crate::agents::label(id)));
            return (Verdict::Unshown(why), act(Verdict::Unshown(why)));
        }
    };
    let parent = authority::mode_of_session(by);
    let provider = reg().lock().unwrap_or_else(|e| e.into_inner()).known.get(id).map_or("", |k| k.provider.as_str());
    let question = Question {
        kind: "answer",
        session: Named::of(by),
        session_mode: format!("{} ({})", parent.words, parent.from),
        helper: Some(Named::of(id)),
        provider,
        asks: ask.tool.clone().unwrap_or_else(|| "a tool it does not name".into()),
        details: covers.details,
        reach: covers.reach,
        from: ask.asker(),
        account: None,
        folder: crate::background::working_dir(id),
        changes: Vec::new(),
    };
    operator::settle(question, Some((id.to_string(), ask_id.to_string())), still, &act)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::operator::{open_for_test, operator_says};
    use crate::agents::registry::{register, turn_starts};
    use crate::agents::teardown::forget;
    use crate::background::{ask, gone_for_test, held_answer_for_test, hold_permission_for_test, in_turn_for_test, let_for_test};
    use crate::provider::Provider;
    use serde_json::json;

    const LONG: Duration = Duration::from_secs(60);
    const PATIENT: Times = Times { idle: LONG, work: LONG, hear: LONG, room: LONG };
    const SOON: Duration = Duration::from_millis(50);

    fn session(id: &str, parent: Option<&str>, mode: &str) {
        let settings = json!({ "permissionMode": mode, "background": parent.is_some() });
        register(id, Provider::Claude, "C:/p", "C:/acc", parent, true, settings);
    }

    fn helper(id: &str, parent: &str) {
        session(id, Some(parent), "default");
        let_for_test(id, Provider::Claude, Some(false), None, Some(false));
        in_turn_for_test(id);
    }

    /// Holds a permission, watched, and gives its id.
    fn holds(id: &str, wait: Duration, times: Times) -> String {
        let ask_id = hold_permission_for_test(id, json!({ "command": "rm -rf build", "timeout": 5 }));
        WATCH_FOR_TEST.set(Some((wait, times)));
        watch(id, ask_id.clone());
        WATCH_FOR_TEST.set(None);
        ask_id
    }

    fn told_answer(id: &str, ask_id: &str) -> serde_json::Value {
        for _ in 0..1000 {
            if let Some(answer) = held_answer_for_test(id, ask_id) {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{ask_id} was never answered");
    }

    /// With every session above held, the ask reaches the operator with no
    /// word from any of them, and their answer the helper.
    #[test]
    fn a_held_helpers_permission_reaches_the_operator_by_itself() {
        session("es-top", None, "auto");
        helper("es-lead", "es-top");
        helper("es-kid", "es-lead");
        for allow in [true, false] {
            let said = operator_says("es-lead", allow);
            let ask_id = holds("es-kid", LONG, PATIENT);
            let shown = said.join().unwrap();
            assert_eq!((&shown["helper"]["id"], &shown["asks"]), (&json!("es-kid"), &json!("Bash")));
            assert_eq!(shown["details"][0], json!({ "name": "command", "value": "rm -rf build" }));
            assert_eq!(shown["details"][1], json!({ "name": "timeout", "value": "5" }));
            assert_eq!(told_answer("es-kid", &ask_id)["behavior"], if allow { "allow" } else { "deny" });
        }
        // Nobody answers: the helper hears so then, not at its CLI's limit.
        let ask_id = holds("es-kid", SOON, PATIENT);
        assert!(told_answer("es-kid", &ask_id)["message"].as_str().unwrap().contains("did not answer within"));
        for id in ["es-kid", "es-lead", "es-top"] {
            gone_for_test(id);
            forget(id);
        }
    }

    /// A held session's allow waits on the request that is up, and its no
    /// takes that back.
    #[test]
    fn a_held_sessions_word_and_the_request_are_one() {
        use crate::agents::{answer_asking, Given};
        session("ej-top", None, "auto");
        helper("ej-kid", "ej-top");
        let up = || {
            for _ in 0..1000 {
                if let [(id, _)] = &open_for_test("ej-top")[..] {
                    return id.clone();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no request, or several: {}", open_for_test("ej-top").len());
        };
        let say = |ask_id: String, allow: bool| {
            let given = Given { ask_id: Some(&ask_id), allow: Some(allow), ..Default::default() };
            answer_asking("ej-top", "ej-kid", given, &|| false).map(|_| ())
        };
        let first = holds("ej-kid", LONG, PATIENT);
        let request = up();
        let asked = std::thread::spawn({
            let first = first.clone();
            move || say(first, true)
        });
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(up(), request, "still the one");
        operator::answered(&request, true).unwrap();
        asked.join().unwrap().unwrap();
        assert_eq!(told_answer("ej-kid", &first)["behavior"], "allow");

        let second = holds("ej-kid", LONG, PATIENT);
        up();
        say(second.clone(), false).unwrap();
        assert_eq!(told_answer("ej-kid", &second)["behavior"], "deny");
        for _ in 0..1000 {
            if open_for_test("ej-top").is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(open_for_test("ej-top").is_empty(), "taken back");
        for id in ["ej-kid", "ej-top"] {
            gone_for_test(id);
            forget(id);
        }
    }

    /// Has `who` hear of the permission, as a notice or a `wait` would.
    fn hears(who: &str, id: &str, ask_id: &str) {
        told(&mut reg().lock().unwrap(), (who.into(), id.into()), ask_id.into());
    }

    fn raise(id: &str) -> crate::agents::Standing {
        let (_, standing) = turn_starts(id).unwrap();
        standing.store(true, SeqCst);
        standing
    }

    /// One that may allow has an ask it was told of to itself while it is at
    /// work, for a while when idle, and not at all once its process has gone.
    #[test]
    fn a_session_that_could_allow_holds_the_operator_off_only_while_it_is_there() {
        session("ei-top", None, "auto");
        helper("ei-lead", "ei-top");
        helper("ei-kid", "ei-lead");
        let look = |ask_id: &str| above("ei-kid", ask_id, Duration::ZERO, &PATIENT);
        let standing = raise("ei-lead");
        let ask_id = hold_permission_for_test("ei-kid", json!({ "command": "ls" }));
        hears("ei-lead", "ei-kid", &ask_id);
        assert_eq!(look(&ask_id), Above::Has);
        assert_eq!(look("another"), Above::Nobody, "told of the one before");
        WATCH_FOR_TEST.set(Some((LONG, PATIENT)));
        watch("ei-kid", ask_id.clone());
        WATCH_FOR_TEST.set(None);
        std::thread::sleep(Duration::from_millis(100));
        assert!(open_for_test("ei-lead").is_empty(), "it is the lead's to answer");

        // Gone without a word: the operator's at once.
        let said = operator_says("ei-lead", true);
        crate::agents::turn_exited("ei-lead", &standing);
        assert_eq!(look(&ask_id), Above::Nobody);
        said.join().unwrap();
        assert_eq!(told_answer("ei-kid", &ask_id)["behavior"], "allow");
        assert!(ask("ei-kid").is_none());

        // There, and in no turn; then at work, and not answering.
        for (idle, work) in [(SOON, LONG), (LONG, SOON)] {
            raise("ei-lead");
            if work == LONG {
                crate::background::idle_for_test("ei-lead", Provider::Claude, 1, false);
            } else {
                in_turn_for_test("ei-lead");
            }
            let said = operator_says("ei-lead", false);
            let ask_id = hold_permission_for_test("ei-kid", json!({ "command": "ls" }));
            hears("ei-lead", "ei-kid", &ask_id);
            assert_eq!(look(&ask_id), if work == LONG { Above::Idle } else { Above::Has });
            WATCH_FOR_TEST.set(Some((LONG, Times { idle, work, ..PATIENT })));
            watch("ei-kid", ask_id.clone());
            WATCH_FOR_TEST.set(None);
            said.join().unwrap();
            assert_eq!(told_answer("ei-kid", &ask_id)["behavior"], "deny");
        }
        for id in ["ei-kid", "ei-lead", "ei-top"] {
            gone_for_test(id);
            forget(id);
        }
    }

    /// An unrestricted session whose held lead's helper asks hears nothing of it
    /// while the lead does: being there holds nobody off.
    #[test]
    fn one_that_was_never_told_does_not_hold_the_operator_off() {
        session("en-top", None, "auto");
        helper("en-boss", "en-top");
        helper("en-lead", "en-boss");
        helper("en-kid", "en-lead");
        raise("en-boss");
        let ask_id = hold_permission_for_test("en-kid", json!({ "command": "ls" }));
        hears("en-lead", "en-kid", &ask_id);
        let look = |held| above("en-kid", &ask_id, held, &TIMES);
        assert_eq!(look(Duration::ZERO), Above::Nobody);
        // A `wait` of its own brings it: for as long as that takes, and no more.
        let key = ("en-boss".to_string(), "en-kid".to_string());
        reg().lock().unwrap().waits.insert(key.clone(), 1);
        assert_eq!((look(Duration::ZERO), look(TIMES.hear)), (Above::Has, Above::Nobody));
        reg().lock().unwrap().waits.remove(&key);
        for id in ["en-kid", "en-lead", "en-boss", "en-top"] {
            gone_for_test(id);
            forget(id);
        }
    }

    /// With no room for its request an ask waits, says so once, and is a no in
    /// the end.
    #[test]
    fn an_ask_that_finds_no_room_is_denied_in_the_end() {
        session("ef-top", None, "auto");
        helper("ef-kid", "ef-top");
        let ids: Vec<_> = (0..4).map(|_| holds("ef-kid", LONG, PATIENT)).collect();
        while open_for_test("ef-top").len() < 4 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let last = holds("ef-kid", LONG, Times { room: SOON, ..PATIENT });
        let answer = told_answer("ef-kid", &last);
        assert_eq!(answer["behavior"], "deny");
        assert!(answer["message"].as_str().unwrap().contains("too many requests"), "{answer}");
        assert_eq!(open_for_test("ef-top").len(), 4, "the others are still up");
        gone_for_test("ef-kid");
        assert!(ids.iter().all(|id| *id != last));
        for id in ["ef-kid", "ef-top"] {
            forget(id);
        }
    }

    /// What Codex would take a yes for is not known: denied, and nobody asked.
    #[test]
    fn a_request_of_unknown_reach_is_denied_unseen() {
        session("eu-top", None, "auto");
        helper("eu-kid", "eu-top");
        let ask_id = crate::background::hold_patch_for_test("eu-kid", json!({ "grantRoot": "C:/all", "changes": [] }));
        let (verdict, told) = put_up("eu-top", "eu-kid", &ask_id, &|| panic!("it waits for nothing"));
        assert!(matches!(verdict, Verdict::Unshown(why) if why.contains("how long")) && told.is_ok(), "{verdict:?}");
        assert_eq!(told_answer("eu-kid", &ask_id)["behavior"], "deny");
        for id in ["eu-kid", "eu-top"] {
            gone_for_test(id);
            forget(id);
        }
    }
}
