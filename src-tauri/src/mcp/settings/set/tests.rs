use super::*;
use crate::settings::OwnSettings;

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

fn change(name: &str, was: Value, value: Value) -> Value {
    json!({ "name": name, "was": was, "value": value })
}

fn text(own: &OwnSettings) -> String {
    std::fs::read_to_string(own.path()).unwrap()
}

/// Refused, with nothing saved: the words it is refused with.
fn refused(own: &OwnSettings, changes: Value) -> String {
    let before = text(own);
    let why = set("chat", &changes).expect_err(&changes.to_string());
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
    assert_eq!(answer["changes"].as_array().unwrap().len(), 7, "{answer}");
    assert_eq!(answer["changes"][3], json!({ "name": "maxHelpers", "was": 12, "value": 4 }));
    let s = crate::settings::get_checked().unwrap();
    assert!(!s.keep_awake && s.copy_on_select == CopyOnSelect::Account);
    assert_eq!((s.delegate_auto_compact_tokens, s.max_helpers), (400_000, 4));
    assert_eq!(s.agent_blocked_accounts, ["codex/work", "claude/home"]);
    assert_eq!(s.library.skills["review"], ["claude/work"]);
    assert_eq!(s.library.audience.skills["release"].roles(), [Role::Chat]);
    drop(own);
}

/// In whatever words, and beside whatever harmless change.
#[test]
fn what_gives_more_is_refused_and_nothing_beside_it_is_set() {
    let own = own("set-gives", library());
    let accounts = json!(["claude", "codex/work", "!claude/home"]);
    let harmless = change("keepAwake", json!(true), json!(false));
    for gives in [
        change("maxHelpers", json!(12), json!(13)),
        change("accounts/codex/work", json!(false), json!(true)),
        // Looks like taking an entry away.
        change("skills/review/accounts", accounts.clone(), json!(["claude", "codex/work"])),
        change("skills/review/accounts", accounts.clone(), json!(["all", "!claude/home"])),
        // Gives one and takes another.
        change("skills/review/accounts", accounts.clone(), json!(["claude/home"])),
        change("skills/review/accounts", accounts.clone(), json!(["codex", "!claude/home"])),
    ] {
        let why = refused(&own, json!([harmless, gives]));
        assert!(why.contains("would give more than now") && why.contains("only the user does that, in"), "{why}");
        assert!(!why.contains("keepAwake"), "{why}");
    }
    // Lowered, the old number is a gift again.
    set("chat", &json!([change("maxHelpers", json!(12), json!(4))])).unwrap();
    assert!(refused(&own, json!([change("maxHelpers", json!(4), json!(12))])).contains("Settings → Helpers"));
    set("chat", &json!([change("skills/release/roles", json!(["chat", "lead", "helper"]), json!(["chat"]))])).unwrap();
    let back = change("skills/release/roles", json!(["chat"]), json!(["helper"]));
    assert!(refused(&own, json!([back])).contains("in Library"));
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
    assert_eq!(make(&mut s, &[], &[], &Around::empty()).err().unwrap(), OFF);
    own.write(OwnSettings::CUT);
    assert!(set("chat", &json!([change("keepAwake", json!(true), json!(false))])).unwrap_err().contains("cannot be read now"));
}

#[test]
fn the_log_has_who_what_and_the_value_before() {
    let made = |name: &str, was: Value, value: Value| Made { name: name.into(), was, value };
    let all = [made("maxHelpers", json!(12), json!(4)), made("keepAwake", json!(true), json!(true)), made("a", json!([]), json!(["b"]))];
    assert_eq!(
        log_lines("chat-1", &all),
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
        Some(why)
    });
    let why = why.expect("sixty do not fit");
    assert!(why.contains("from a Codex session on codex/work, and ") && why.contains(" fit") && why.contains("in Library"), "{why}");
    assert!(hidden(&own, Provider::Codex, Role::Chat).contains("zeta"), "still hidden");
}
