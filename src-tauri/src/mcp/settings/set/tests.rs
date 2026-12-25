use super::*;
use crate::agents::operator::{answered, asks_for_test, open_for_test, operator_says, OPERATOR_WAIT, WAIT_FOR_TEST};
use crate::agents::{forget, presenting, register};
use crate::settings::OwnSettings;
use std::time::Duration;

/// A Luna of its own: accounts work and home of Claude Code, work of Codex,
/// and the skills review and release.
fn own(name: &str, settings: Value) -> OwnSettings {
    let own = OwnSettings::new(name, None);
    let accounts = own.dir.join("accounts");
    for account in ["anthropic/work", "anthropic/home", "openai/work"] {
        std::fs::create_dir_all(accounts.join(account)).unwrap();
    }
    for skill in ["review", "release"] {
        let dir = own.dir.join("library/skills").join(skill);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), format!("---\nname: {skill}\ndescription: Does it.\n---\nText.\n")).unwrap();
    }
    let mut all = json!({ "accountsRoot": accounts });
    all.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    own.write(&all.to_string());
    own
}

fn set(caller: &str, changes: &Value) -> Result<Value, String> {
    super::set(caller, changes, &|| false)
}

/// A person's chat that calls, as the hub has it. It runs unrestricted, which
/// spares it no question.
struct Chat {
    id: &'static str,
    _presenting: Box<dyn std::any::Any>,
}

impl Drop for Chat {
    fn drop(&mut self) {
        forget(self.id);
    }
}

fn starts(id: &str) -> String {
    register(id, Provider::Claude, "", "", None, true, json!({ "permissionMode": "bypassPermissions" })).unwrap()
}

fn chat(id: &'static str) -> Chat {
    let token = starts(id);
    Chat { id, _presenting: Box::new(presenting(id, &token)) }
}

/// Does `then` in a thread of its own, once `id`'s question is up.
fn once_asked(id: &'static str, then: impl FnOnce(&str) + Send + 'static) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for _ in 0..1000 {
            if let Some((question, _)) = open_for_test(id).pop() {
                return then(&question);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{id} never asked");
    })
}

fn change(name: &str, was: Value, value: Value) -> Value {
    json!({ "name": name, "was": was, "value": value })
}

/// How often the person was told that what they allowed was not made.
fn not_made() -> usize {
    crate::emit::sent_for_test("settings://not-made").len()
}

fn text(own: &OwnSettings) -> String {
    std::fs::read_to_string(own.path()).unwrap()
}

/// Refused, with nothing saved: the words it is refused with.
fn refused(own: &OwnSettings, changes: Value) -> String {
    refused_to("chat", own, changes)
}

fn refused_to(caller: &str, own: &OwnSettings, changes: Value) -> String {
    let before = text(own);
    let why = set(caller, &changes).expect_err(&changes.to_string());
    assert_eq!(text(own), before, "{changes}");
    why
}

const SKILLS: &str = r#"{ "skills": { "review": ["claude", "codex/work", "!claude/home"], "release": ["all"] },
    "audience": { "skills": {} } }"#;

fn library() -> Value {
    json!({ "library": serde_json::from_str::<Value>(SKILLS).unwrap(), "agentBlockedAccounts": ["codex/work"], "maxHelpers": 12 })
}

#[test]
fn what_gives_nobody_more_is_set_at_once_and_all_of_it() {
    let own = own("set-now", library());
    let sent = || crate::emit::sent_for_test("settings://changed").len();
    let before = sent();
    let changes = json!([
        change("keepAwake", json!(true), json!(false)),
        change("copyOnSelect", json!("off"), json!("asSet")),
        change("delegateAutoCompactTokens", json!(0), json!(400_000)),
        change("maxHelpers", json!(12), json!(4)),
        change("accounts/claude/home", json!(true), json!(false)),
        // As read, in another order.
        change("skills/review/accounts", json!(["!claude/home", "codex/work", "claude"]), json!(["claude/work"])),
        change("skills/release/roles", json!(["chat", "lead", "helper"]), json!(["chat"])),
    ]);
    let answer = set("chat", &changes).unwrap();
    assert!(sent() > before, "the open pages read again");
    assert_eq!((answer["changes"].as_array().unwrap().len(), &answer["asked"]), (7, &json!(false)), "{answer}");
    assert_eq!(answer["changes"][3], json!({ "name": "maxHelpers", "was": 12, "value": 4 }));
    let s = crate::settings::get_checked().unwrap();
    assert!(!s.keep_awake && s.copy_on_select == CopyOnSelect::Account);
    assert_eq!((s.delegate_auto_compact_tokens, s.max_helpers), (400_000, 4));
    assert_eq!(s.agent_blocked_accounts, ["codex/work", "claude/home"]);
    assert_eq!(s.library.skills["review"], ["claude/work"]);
    assert_eq!(s.library.audience.skills["release"].roles(), [Role::Chat]);
    drop(own);
}

/// In whatever words, and beside whatever harmless change: a no is a no to all
/// of it, and so is a yes.
#[test]
fn what_gives_more_waits_for_a_click_on_the_whole_list() {
    let own = own("set-gives", library());
    let chat = chat("set-gives");
    let accounts = json!(["claude", "codex/work", "!claude/home"]);
    let harmless = change("keepAwake", json!(true), json!(false));
    let others = json!({ "words": "any other Codex account, there now or added later" });
    for (gives, adds) in [
        (change("maxHelpers", json!(12), json!(13)), json!([])),
        (change("accounts/codex/work", json!(false), json!(true)), json!([])),
        // Looks like taking an entry away.
        (change("skills/review/accounts", accounts.clone(), json!(["claude", "codex/work"])), json!([{ "name": "claude/home" }])),
        (
            change("skills/review/accounts", accounts.clone(), json!(["all", "!claude/home"])),
            json!([others, { "words": "accounts of a CLI Luna learns later" }]),
        ),
        // Gives one and takes another.
        (change("skills/review/accounts", accounts.clone(), json!(["claude/home"])), json!([{ "name": "claude/home" }])),
        (change("skills/review/accounts", accounts.clone(), json!(["codex", "!claude/home"])), json!([others])),
    ] {
        let said = operator_says(chat.id, false);
        let why = refused_to(chat.id, &own, json!([harmless, gives]));
        assert!(why.contains("the operator denied it") && why.contains("they can do it themselves in"), "{why}");
        let shown = said.join().unwrap();
        assert_eq!((&shown["kind"], &shown["reach"]), (&json!("settings"), &json!("settings")));
        let list = shown["changes"].as_array().unwrap();
        assert_eq!((list.len(), &list[0]["gives"], &list[1]["gives"]), (2, &json!(true), &json!(false)), "{shown}");
        assert_eq!(list[0]["adds"], adds, "{shown}");
        assert!(list[0]["lets"].is_string() && list[1]["lets"].is_null(), "{shown}");
        assert_eq!(list[1]["setting"], "Stay awake while sessions work");
    }
    let said = operator_says(chat.id, true);
    let raise = change("maxHelpers", json!(12), json!(20));
    let roles = change("skills/release/roles", json!(["chat", "lead", "helper"]), json!(["chat"]));
    let answer = set(chat.id, &json!([harmless, raise, roles])).unwrap();
    assert_eq!((&answer["asked"], answer["changes"].as_array().unwrap().len()), (&json!(true), 3));
    let shown = said.join().unwrap();
    assert_eq!((&shown["changes"][0]["was"], &shown["changes"][0]["value"]), (&json!("12"), &json!("20")));
    assert_eq!(
        (&shown["changes"][2]["item"], &shown["changes"][2]["drops"]),
        (&json!("release"), &json!([{ "words": "leads" }, { "words": "helpers" }]))
    );
    let s = crate::settings::get_checked().unwrap();
    assert_eq!((s.max_helpers, s.keep_awake), (20, false));
    assert_eq!(s.library.audience.skills["release"].roles(), [Role::Chat]);
}

/// Lowered at once, the old number is a gift again; a role as well.
#[test]
fn nothing_taken_away_at_once_comes_back_without_a_click() {
    let own = own("set-back", library());
    let chat = chat("set-back");
    let roles = |was: Value, value: Value| change("skills/release/roles", was, value);
    let all = json!(["chat", "lead", "helper"]);
    let lower = json!([change("maxHelpers", json!(12), json!(4)), roles(all.clone(), json!(["chat"]))]);
    assert_eq!(set(chat.id, &lower).unwrap()["asked"], false);
    for back in [change("maxHelpers", json!(4), json!(12)), roles(json!(["chat"]), all), roles(json!(["chat"]), json!(["helper"]))] {
        let said = operator_says(chat.id, false);
        refused_to(chat.id, &own, json!([back]));
        said.join().unwrap();
    }
}

#[test]
fn no_answer_is_a_no() {
    let own = own("set-silent", library());
    let chat = chat("set-silent");
    WAIT_FOR_TEST.set(Duration::from_millis(30));
    let why = refused_to(chat.id, &own, json!([change("maxHelpers", json!(12), json!(20))]));
    WAIT_FOR_TEST.set(OPERATOR_WAIT);
    assert!(why.contains("did not answer") && why.contains("Settings → Helpers"), "{why}");
}

/// What the question is about goes from under it: it is taken back, and a yes
/// that comes first is good for nothing.
#[test]
fn a_question_is_over_once_what_it_shows_is() {
    let own = own("set-moves", library());
    let chat = chat("set-moves");
    let raise = json!([change("maxHelpers", json!(12), json!(20))]);
    let (path, before) = (own.path(), text(&own));
    let moved = [r#""maxHelpers":12"#, r#""agentBlockedAccounts":["#];
    for (from, to) in [(moved[0], r#""maxHelpers":11"#), (moved[1], r#""agentSettings":false,"agentBlockedAccounts":["#)] {
        assert!(before.contains(from), "{before}");
        for yes in [false, true] {
            let (path, now) = (path.clone(), before.replace(from, to));
            let there = now.clone();
            let changed = once_asked(chat.id, move |question| {
                std::fs::write(path, now).unwrap();
                if yes {
                    let _ = answered(question, true);
                }
            });
            set(chat.id, &raise).expect_err(to);
            changed.join().unwrap();
            assert_eq!(text(&own), there, "{to}, yes: {yes}");
            own.write(&before);
        }
    }
    // Started again, as a handover does: the token of the call is no longer
    // the chat's.
    let handed = once_asked(chat.id, move |question| {
        starts("set-moves");
        let _ = answered(question, true);
    });
    refused_to(chat.id, &own, raise.clone());
    handed.join().unwrap();
    // And the call given up on.
    let chat = self::chat("set-canceled");
    let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel = {
        let gone = gone.clone();
        once_asked(chat.id, move |question| {
            gone.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = answered(question, true);
        })
    };
    super::set(chat.id, &raise, &|| gone.load(std::sync::atomic::Ordering::SeqCst)).unwrap_err();
    cancel.join().unwrap();
    assert_eq!(text(&own), before);
}

/// What happens once the yes is in, as the change is weighed and waits for the
/// locks, counts as well.
#[test]
fn a_yes_is_good_for_nothing_once_its_call_or_its_chat_is_gone() {
    let own = own("set-after", library());
    let before = text(&own);
    let raise = change("maxHelpers", json!(12), json!(20));
    let open = change("skills/review/accounts", json!(["claude", "codex/work", "!claude/home"]), json!(["claude", "codex/work"]));
    for changes in [json!([raise]), json!([raise, open])] {
        for handed_over in [false, true] {
            let chat = chat("set-after");
            let was_up = std::cell::Cell::new(false);
            let canceled = || {
                if asks_for_test("set-after") {
                    was_up.set(true);
                } else if was_up.get() && handed_over {
                    starts("set-after");
                } else if was_up.get() {
                    return true;
                }
                false
            };
            let said = operator_says(chat.id, true);
            let told = not_made();
            let why = super::set(chat.id, &changes, &canceled).unwrap_err();
            said.join().unwrap();
            assert!(not_made() > told, "the person hears that their yes changed nothing");
            assert!(why.contains("the call was given up on"), "{why}");
            assert_eq!(text(&own), before, "handed over: {handed_over}");
        }
    }
}

/// An account or a skill that comes or goes while the question is up.
#[test]
fn a_yes_does_not_reach_an_account_or_a_skill_that_came_or_went_meanwhile() {
    let own = own("set-around", library());
    let chat = chat("set-around");
    let new = own.dir.join("accounts/openai/new");
    let skill = own.dir.join("library/skills/review");
    let gone = own.dir.join("accounts/openai/work");
    let widen = change("skills/review/accounts", json!(["claude", "codex/work", "!claude/home"]), json!(["all"]));
    let open = change("accounts/codex/work", json!(false), json!(true));
    let cases: [(Value, Box<dyn FnOnce() + Send>, &str); 3] = [
        (widen.clone(), Box::new(move || std::fs::create_dir(new).unwrap()), "no longer what the user was asked about"),
        (widen, Box::new(move || std::fs::remove_dir_all(skill).unwrap()), "not a skill's accounts or roles"),
        (open, Box::new(move || std::fs::remove_dir_all(gone).unwrap()), "Luna has no account"),
    ];
    for (change, meanwhile, says) in cases {
        let moved = once_asked(chat.id, move |question| {
            meanwhile();
            answered(question, true).unwrap();
        });
        let why = refused_to(chat.id, &own, json!([change]));
        moved.join().unwrap();
        assert!(why.contains(says), "{why}");
    }
}

/// What was weighed is what is saved: a change of the Library's settings in
/// between, by the person or another chat, takes the yes with it.
#[test]
fn a_library_changed_between_the_look_and_the_save_refuses_the_list() {
    let own = own("set-between", library());
    let chat = chat("set-between");
    let gives = change("skills/review/accounts", json!(["claude", "codex/work", "!claude/home"]), json!(["claude", "codex/work"]));
    let takes = change("skills/review/accounts", json!(["claude", "codex/work", "!claude/home"]), json!(["codex/work"]));
    let before = text(&own);
    for (one, asks) in [(gives, true), (takes, false)] {
        let (path, now) = (own.path(), before.replace(r#""release":["all"]"#, r#""release":["claude"]"#));
        assert_ne!(now, before);
        let there = now.clone();
        MEANWHILE.set(Some(Box::new(move || std::fs::write(path, now).unwrap())));
        let said = asks.then(|| operator_says(chat.id, true));
        let why = set(chat.id, &json!([one])).unwrap_err();
        assert!(why.contains("the Library's settings changed meanwhile"), "{why}");
        assert_eq!(text(&own), there);
        if let Some(said) = said {
            said.join().unwrap();
        }
        own.write(&before);
    }
}

/// An account is a folder somebody named: it stays an entry of its own.
#[test]
fn an_accounts_name_is_shown_apart_from_the_words_beside_it() {
    let own = own("set-posing", library());
    let chat = chat("set-posing");
    let posing = "claude/x, not codex, no account";
    std::fs::create_dir(own.dir.join("accounts/anthropic/x, not codex, no account")).unwrap();
    let said = operator_says(chat.id, false);
    let was = json!(["claude", "codex/work", "!claude/home"]);
    refused_to(chat.id, &own, json!([change("skills/review/accounts", was, json!([posing, "codex", "!codex/work"]))]));
    let shown = said.join().unwrap();
    assert_eq!(
        shown["changes"][0]["was"],
        json!([{ "words": "every Claude Code account" }, { "name": "codex/work" }, { "words": "not", "name": "claude/home" }])
    );
    assert_eq!(
        shown["changes"][0]["value"],
        json!([{ "name": posing }, { "words": "every Codex account" }, { "words": "not", "name": "codex/work" }])
    );
}

/// The yes is to the list as it was shown, whatever `make` is given later.
#[test]
fn a_yes_to_one_list_is_none_to_another() {
    let own = own("set-other", library());
    let asked: Vec<Asked> = serde_json::from_value(json!([change("maxHelpers", json!(12), json!(20))])).unwrap();
    let (changes, around) = read(&asked).unwrap();
    let mut s = crate::settings::get_checked().unwrap();
    let mut wanted = checked(&s, &asked, &changes, &around).unwrap();
    assert!(make(&mut s, &asked, &changes, &around, None).err().unwrap().contains("no longer what the user was asked"));
    wanted[0].value = Said::Words("13".into());
    assert!(make(&mut s, &asked, &changes, &around, Some(&wanted)).is_err());
    assert_eq!(s.max_helpers, 12);
    drop(own);
}

/// Two lists of one chat are not up beside each other.
#[test]
fn a_chat_has_one_question_about_settings_at_a_time() {
    let own = own("set-two", library());
    let chat = chat("set-two");
    let second = once_asked(chat.id, |question| {
        let wanted = open_for_test("set-two").remove(0).1;
        assert_eq!(wanted["changes"].as_array().unwrap().len(), 1);
        let why = ask_for_settings("set-two", Vec::new(), &|| true).unwrap_err();
        assert!(why.contains("another change of yours waits"), "{why}");
        answered(question, false).unwrap();
    });
    refused_to(chat.id, &own, json!([change("maxHelpers", json!(12), json!(20))]));
    second.join().unwrap();
}

#[test]
fn a_value_that_moved_changes_nothing_and_the_error_has_it_as_it_is() {
    let own = own("set-stale", library());
    let why = refused(
        &own,
        json!([
            change("keepAwake", json!(true), json!(false)),
            change("maxHelpers", json!(32), json!(4)),
            change("skills/review/accounts", json!(["claude"]), json!([])),
        ]),
    );
    assert!(why.contains("maxHelpers is 12 now, not 32") && why.contains(r#"["claude","codex/work","!claude/home"] now"#), "{why}");
    // One the file has out of range is read, and compared, as it is in force.
    own.write(r#"{"maxHelpers": 900}"#);
    assert!(refused(&own, json!([change("maxHelpers", json!(900), json!(4))])).contains("is 64 now"));
}

#[test]
fn what_is_no_change_a_chat_may_ask_for_is_refused() {
    let own = own("set-names", library());
    let review = json!(["claude", "codex/work", "!claude/home"]);
    for (name, was, value, says) in [
        ("agentSettings", json!(true), json!(true), "only by the user, in Settings → Helpers"),
        ("codexTrustedRoots", json!([]), json!(["/"]), "only by the user, in Settings → Trusted folders"),
        ("trustCodexHooks", json!(true), json!(false), "only by the user"),
        ("waitingTexts", json!({}), json!({}), "only by the user"),
        ("runsOn", json!({}), json!({}), "only by the user, in Library"),
        ("instructions/main", json!({}), json!([]), "only by the user, in Library"),
        ("accountsRoot", json!("/a"), json!("/b"), "only by the user, in Accounts"),
        ("power", json!({}), json!({}), "luna_power_set"),
        ("maxhelpers", json!(12), json!(4), "no setting"),
        ("maxHelpers", json!(12), json!(0), "takes 1 to 64"),
        ("maxHelpers", json!(12), json!("4"), "takes 1 to 64"),
        ("delegateAutoCompactTokens", json!(0), json!(123), "0 for off, or"),
        ("copyOnSelect", json!("off"), json!("account"), "off, on or asSet"),
        ("keepAwake", json!(true), Value::Null, "true or false"),
        ("accounts/claude/none", json!(true), json!(false), "Luna has no account"),
        ("skills/none/accounts", json!([]), json!([]), "not a skill's accounts or roles"),
        ("skills/review/", json!([]), json!([]), "not a skill's accounts or roles"),
        ("skills/review/roles", json!(["chat", "lead", "helper"]), json!([]), "one at least"),
        ("skills/review/roles", json!(["chat", "lead", "helper"]), json!(["chats"]), "one at least"),
        ("skills/review/accounts", review.clone(), json!(["work"]), "is not all"),
        ("skills/review/accounts", review.clone(), json!(["claude", "!claude/home", "!claude/none"]), "no account !claude/none"),
    ] {
        let harmless = change("accounts/claude/home", json!(true), json!(false));
        let why = refused(&own, json!([harmless, change(name, was, value)]));
        assert!(why.contains(says), "{name}: {why}");
    }
    let keep = change("keepAwake", json!(true), json!(false));
    assert!(refused(&own, json!([keep, keep])).contains("in the list twice"));
    assert!(refused(&own, json!([])).contains("1 to 20"));
    assert!(refused(&own, Value::Array(vec![keep; 21])).contains("1 to 20"));
    assert!(refused(&own, json!([{ "name": "keepAwake", "value": false }])).contains("name, was and value"));
    assert!(refused(&own, json!([{ "name": "keepAwake", "was": true, "value": false, "why": "x" }])).contains("no more"));
}

/// Edited into the file by hand: an account with no name is none there is, and
/// must not pass for those the new list takes in.
#[test]
fn a_list_that_needs_repair_is_not_a_chats_to_change() {
    let own = own("set-repair", json!({ "library": { "skills": { "review": ["claude/"] } } }));
    for value in [json!(["claude"]), json!([])] {
        let why = refused(&own, json!([change("skills/review/accounts", json!(["claude/"]), value)]));
        assert!(why.contains("needs repair by the user, in Library"), "{why}");
    }
}

/// An account that went stays in a list until somebody takes it out.
#[test]
fn an_account_that_went_may_stay_in_a_list() {
    let own = own("set-gone", json!({ "library": { "skills": { "review": ["claude/gone", "claude/work"] } } }));
    let was = json!(["claude/gone", "claude/work"]);
    set("chat", &json!([change("skills/review/accounts", was, json!(["claude/gone"]))])).unwrap();
    assert_eq!(crate::settings::get_checked().unwrap().library.skills["review"], ["claude/gone"]);
    drop(own);
}

/// Also where the person turns it off between the first look and the save.
#[test]
fn the_switch_off_refuses_every_change() {
    let own = own("set-off", json!({ "agentSettings": false }));
    let changes = json!([change("keepAwake", json!(true), json!(false))]);
    assert!(refused(&own, changes).contains("the user has turned this off"));
    let mut s = Settings { agent_settings: false, ..Settings::default() };
    assert_eq!(make(&mut s, &[], &[], &Around::empty(), None).err().unwrap(), OFF);
    own.write(OwnSettings::CUT);
    assert!(set("chat", &json!([change("keepAwake", json!(true), json!(false))])).unwrap_err().contains("cannot be read now"));
}

#[test]
fn the_log_has_who_what_and_the_value_before() {
    let made = |name: &str, was: Value, value: Value| Made { name: name.into(), was, value };
    let all = [made("maxHelpers", json!(12), json!(4)), made("keepAwake", json!(true), json!(true)), made("a", json!([]), json!(["b"]))];
    assert_eq!(
        log_lines("chat-1", &all, "at once"),
        ["chat-1 set maxHelpers: 12 → 4 (1 of 3, at once)", "chat-1 set a: [] → [\"b\"] (3 of 3, at once)"],
        "one line a change, none for a value that was so already"
    );
}

/// What a session of the role that starts, or goes on, on the account has
/// hidden from it, in any folder.
fn hidden(own: &OwnSettings, provider: Provider, role: Role) -> String {
    let account = own.dir.join("accounts").join(provider.accounts_dir()).join("work");
    let session = library::session_args(provider, &account.to_string_lossy(), &own.dir.to_string_lossy(), role);
    match provider {
        Provider::Claude => session.hidden.join(" "),
        Provider::Codex => session.args.join(" "),
    }
}

/// The last copies stay until the user confirms: nobody gets one meanwhile
/// that had it hidden before.
#[test]
fn skills_for_no_account_wait_for_the_user_and_show_to_nobody() {
    let own = own("set-left", json!({ "library": { "skills": { "review": ["all"], "release": ["all"] } } }));
    let roles = json!(["chat", "lead", "helper"]);
    let answer = set("chat", &json!([change("skills/review/roles", roles, json!(["helper"]))])).unwrap();
    assert!(answer.get("left").is_none(), "{answer}");
    for provider in Provider::ALL {
        let chat = hidden(&own, provider, Role::Chat);
        assert!(chat.contains("review") && !chat.contains("release"), "{chat}");
        assert_eq!(hidden(&own, provider, Role::Helper), "");
    }
    let empty = |name: &str| change(&format!("skills/{name}/accounts"), json!(["all"]), json!([]));
    let answer = set("chat", &json!([empty("review"), empty("release")])).unwrap();
    assert!(answer["left"].as_str().unwrap().starts_with("It waits for the user, in Library: "), "{answer}");
    assert!(own.dir.join("accounts/anthropic/work/skills/review/SKILL.md").is_file());
    for provider in Provider::ALL {
        for role in Role::ALL {
            let all = hidden(&own, provider, role);
            assert!(all.contains("review") && all.contains("release"), "{provider:?} {role:?}: {all}");
        }
    }
}

/// Its name, and none of the parser's words: before a change, in the rows, and
/// where it broke once the settings were saved.
#[test]
fn a_file_the_library_cannot_read_is_named() {
    let own = own("set-ledger", library());
    std::fs::write(own.dir.join("library-state.json"), r#"{"format": "their words"#).unwrap();
    let why = refused(&own, json!([change("skills/release/accounts", json!(["all"]), json!(["claude"]))]));
    let rows = get(&[]).unwrap();
    let narrowed = |s: &mut Settings| {
        library::set_skill_reach(&mut s.library, "release", vec!["claude".into()]);
        Ok(())
    };
    let ((), left) = library::change_reaches(&["release"], narrowed, |()| {}).unwrap();
    assert_eq!(crate::settings::get_checked().unwrap().library.skills["release"], ["claude"]);
    for said in [why, rows["missing"]["skills/"].to_string(), left.unwrap()] {
        assert!(said.contains("library-state.json cannot be read"), "{said}");
        assert!(!said.contains("their words") && !said.contains("column"), "{said}");
    }
}

/// Codex's list of hidden skills is short: a change is not to show one by
/// hiding others.
#[test]
fn roles_that_would_overfill_codexs_hide_list_are_the_users_to_set() {
    let many: Vec<String> = (0..60).map(|i| format!("a-skill-with-a-longish-name-{i:02}")).collect();
    let reaches: Map<String, Value> = many.iter().map(String::as_str).chain(["zeta"]).map(|name| (name.into(), json!(["all"]))).collect();
    let own = own("set-room", json!({ "library": { "skills": reaches, "audience": { "skills": { "zeta": ["helper"] } } } }));
    for skill in many.iter().map(String::as_str).chain(["zeta"]) {
        let dir = own.dir.join("library/skills").join(skill);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), format!("---\nname: {skill}\ndescription: Does it.\n---\nText.\n")).unwrap();
    }
    let ask = |names: &[String]| {
        let one = |name: &String| change(&format!("skills/{name}/roles"), json!(["chat", "lead", "helper"]), json!(["helper"]));
        Value::Array(names.iter().map(one).collect())
    };
    set("chat", &ask(&many[..3])).unwrap();
    let why = many[3..].chunks(19).find_map(|names| {
        let before = text(&own);
        let why = set("chat", &ask(names)).err()?;
        assert_eq!(text(&own), before);
        // Refused as well where the list would ask, and before it does.
        let mut with_a_gift = ask(names);
        with_a_gift.as_array_mut().unwrap().push(change("maxHelpers", json!(32), json!(40)));
        assert_eq!(refused(&own, with_a_gift), why);
        Some(why)
    });
    let why = why.expect("sixty do not fit");
    assert!(why.contains("from a Codex session on codex/work, and ") && why.contains(" fit") && why.contains("in Library"), "{why}");
    assert!(hidden(&own, Provider::Codex, Role::Chat).contains("zeta"), "still hidden");
}
