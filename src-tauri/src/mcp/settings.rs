//! `luna_settings_get`: what Luna is set to on This PC, as rows of a name, a
//! value and who changes it. For the person's chats alone, and only while
//! Settings → Helpers lets them (`Settings::agent_settings`); an environment's
//! copy of the settings is This PC's, so its sessions have no such tool.
//! Every struct of the settings is taken apart in `rows`: a new field in one
//! does not compile until somebody has said whether a chat may read it.

use crate::accounts::AccountInfo;
use crate::power::PowerState;
use crate::provider::Provider;
use crate::settings::{Audiences, CopyOnSelect, LibraryFolder, LibrarySettings, RunPlaces, Settings, SettingsParents};
use luna_window::dto::WaitingTexts;
use serde_json::{json, Map, Value};

mod set;
pub(super) use set::set;

/// Changed by the person alone, in Luna's window.
const WINDOW: &str = "window";
/// By a chat too, at once (`luna_setting_set`).
const NOW: &str = "now";
/// By a chat too, at once where nobody is given more by it, else once the
/// person has said yes.
const ASKS: &str = "now or asks";

const OFF: &str =
    "the user has turned this off: Settings → Helpers → Let chats read and change Luna's settings. Ask them for what you need";

const UNREAD: &str = "settings.json, Luna's settings, cannot be read now. The user sees why in Settings";

/// Whether chats are offered the tool: not where the settings were never read,
/// as nobody knows then what the person chose.
pub(super) fn on() -> bool {
    crate::settings::known().is_ok_and(|s| s.agent_settings)
}

/// The settings as the file has them now, unless the person has turned the
/// tool off. Read anew on each call, so that turning it off holds at once for
/// a chat that was offered it. Why the file does not read is not told: the
/// parser's words can quote it.
fn allowed() -> Result<Settings, String> {
    let settings = crate::settings::get_checked().map_err(|_| UNREAD)?;
    if settings.agent_settings {
        Ok(settings)
    } else {
        Err(OFF.into())
    }
}

struct Row {
    name: String,
    value: Value,
    change: &'static str,
}

/// An item the Library holds: a skill or an instructions file, with the roles
/// it is for.
struct Item {
    skill: bool,
    name: String,
    roles: Value,
}

/// What the rows are made of beside the settings. Only what the names ask for
/// is looked up: a Library that cannot be listed hides no other setting.
struct Around {
    accounts_root: String,
    accounts: Vec<AccountInfo>,
    items: Vec<Item>,
    power: PowerState,
    clis: Vec<(Provider, Value)>,
    /// What could not be looked up, and why, where all rows were asked for.
    missing: Map<String, Value>,
}

impl Around {
    fn empty() -> Around {
        Around {
            accounts_root: String::new(),
            accounts: Vec::new(),
            items: Vec::new(),
            power: crate::power::power_state(),
            clis: Vec::new(),
            missing: Map::new(),
        }
    }

    fn now(names: &[String]) -> Result<Around, String> {
        Around::from(names, crate::accounts::list_accounts, || {
            let list = crate::library::exchange::list().map_err(|e| crate::library::unread_file().unwrap_or(e))?;
            Ok(items_in(&list))
        })
    }

    fn from(
        names: &[String],
        accounts: impl FnOnce() -> Result<Vec<AccountInfo>, String>,
        items: impl FnOnce() -> Result<Vec<Item>, String>,
    ) -> Result<Around, String> {
        let asked = |group: &str| names.is_empty() || names.iter().any(|name| name.starts_with(group));
        let mut around = Around::empty();
        if asked("accountsRoot") {
            around.accounts_root = crate::settings::get_accounts_root()?.path;
        }
        if asked("cli/") {
            around.clis = Provider::ALL.into_iter().map(|p| (p, cli(p))).collect();
        }
        if asked("accounts/") {
            match accounts() {
                Ok(accounts) => around.accounts = accounts,
                Err(e) if names.is_empty() => drop(around.missing.insert("accounts/".into(), e.into())),
                Err(e) => return Err(e),
            }
        }
        if asked("skills/") || asked("instructions/") {
            match items() {
                Ok(items) => around.items = items,
                Err(e) if names.is_empty() => {
                    around.missing.insert("skills/".into(), e.clone().into());
                    around.missing.insert("instructions/".into(), e.into());
                }
                Err(e) => return Err(e),
            }
        }
        Ok(around)
    }
}

/// The skills and instructions among `luna_library_list`'s rows. One that is
/// only proposed so far, with neither a version nor a reason it is left out,
/// is not in the Library yet.
fn items_in(list: &Value) -> Vec<Item> {
    let rows = list["items"].as_array().into_iter().flatten();
    rows.filter(|row| !row["version"].is_null() || !row["excluded"].is_null())
        .filter_map(|row| {
            let skill = match row["kind"].as_str()? {
                "skill" => true,
                "instructions" => false,
                _ => return None,
            };
            Some(Item { skill, name: row["name"].as_str()?.to_owned(), roles: row["roles"].clone() })
        })
        .collect()
}

/// A CLI's version and how its updates stand, less what there is nothing of.
fn cli(provider: Provider) -> Value {
    let status = crate::cli::cli_status(provider);
    let previous = crate::cli::cli_versions(provider).way_back.map(|back| back.version);
    let mut out = Map::new();
    out.insert("version".into(), json!(status.version));
    out.insert("update".into(), json!(status.phase));
    for (key, value) in [("previous", previous), ("latest", status.latest), ("note", status.note), ("error", status.error)] {
        if let Some(value) = value {
            out.insert(key.into(), value.into());
        }
    }
    Value::Object(out)
}

fn rows(settings: Settings, around: Around) -> Vec<Row> {
    let Settings {
        accounts_root: _, // As it is in force, the default too: `Around`.
        keep_awake,
        quiet_window_s,
        power_action,
        agent_blocked_accounts,
        provider_account_health: _, // `luna_account_list` says which are blocked.
        max_helpers: _,             // As they are in force: `helper_settings_of`.
        delegate_auto_compact_tokens: _,
        agent_settings,
        settings_parents,
        settings_sync_on_start,
        codex_trusted_roots,
        trust_codex_hooks,
        copy_on_select,
        waiting_texts,
        library,
    } = &settings;
    let LibrarySettings { source, instructions, no_instructions, skills, folders, audience, runs_on, removed_folder_instructions: _ } =
        library;
    // In force, they are the roles of the Library's items (`Around`).
    let Audiences { instructions: _, skills: _ } = audience;
    let SettingsParents { claude, codex } = settings_parents;
    let WaitingTexts { on: waiting, texts } = waiting_texts;
    let RunPlaces { instructions: instructions_on, skills: skills_on } = runs_on;
    let helpers = crate::agents::spawn::helper_settings_of(&settings);
    let folders: Vec<Value> =
        folders.iter().map(|LibraryFolder { path, skills, slug: _ }| json!({ "path": path, "skills": skills })).collect();
    let row = |change: &'static str| move |name: &str, value: Value| Row { name: name.into(), value, change };
    let (window, now, asks) = (row(WINDOW), row(NOW), row(ASKS));
    let mut rows = vec![
        now("keepAwake", json!(keep_awake)),
        asks("maxHelpers", json!(helpers.max_helpers)),
        now("delegateAutoCompactTokens", json!(helpers.delegate_auto_compact_tokens)),
        now("copyOnSelect", json!(copy_word(*copy_on_select))),
        window("waitingTexts", json!({ "on": waiting, "texts": texts })),
        window("agentSettings", json!(agent_settings)),
        window("accountsRoot", json!(around.accounts_root)),
        window("settingsParents", json!({ "claude": claude, "codex": codex })),
        window("settingsSyncOnStart", json!(settings_sync_on_start)),
        window("codexTrustedRoots", json!(codex_trusted_roots)),
        window("trustCodexHooks", json!(trust_codex_hooks)),
        window("librarySource", json!(source)),
        window("noInstructions", json!(no_instructions)),
        window("folders", json!(folders)),
        window("runsOn", json!({ "instructions": instructions_on, "skills": skills_on })),
        Row {
            name: "power".into(),
            value: json!({
                "holding": around.power.holding,
                "armed": crate::power::armed_as_told(around.power.armed.as_ref()),
                "action": power_action,
                "quietSec": quiet_window_s,
            }),
            change: "luna_power_set",
        },
        window("luna", json!({ "version": env!("CARGO_PKG_VERSION") })),
    ];
    rows.extend(around.clis.into_iter().map(|(p, value)| window(&format!("cli/{}", p.as_str()), value)));
    rows.extend(around.accounts.iter().map(|a| {
        let account = format!("{}/{}", a.provider.as_str(), a.name);
        asks(&format!("accounts/{account}"), json!(!agent_blocked_accounts.contains(&account)))
    }));
    let reach = |of: &std::collections::BTreeMap<String, Vec<String>>, name: &str| json!(of.get(name).cloned().unwrap_or_default());
    for Item { skill, name, roles } in around.items {
        if skill {
            rows.push(asks(&format!("skills/{name}/accounts"), reach(skills, &name)));
            rows.push(asks(&format!("skills/{name}/roles"), roles));
        } else {
            rows.push(window(&format!("instructions/{name}"), json!({ "accounts": reach(instructions, &name), "roles": roles })));
        }
    }
    rows
}

fn copy_word(value: CopyOnSelect) -> &'static str {
    match value {
        CopyOnSelect::Off => "off",
        CopyOnSelect::On => "on",
        CopyOnSelect::Account => "asSet",
    }
}

/// The parts of the list that may be empty, whose prefix is known all the same.
const GROUPS: [&str; 4] = ["accounts/", "cli/", "instructions/", "skills/"];

/// The rows `names` asks for, each a name or a prefix that ends in `/`; with
/// none, all but the skills', which are two a skill, and how many skills there
/// are. A name that finds nothing is an error, not a row less.
fn picked(rows: Vec<Row>, names: &[String]) -> Result<Value, String> {
    let is = |row: &Row, name: &str| row.name == name || name.ends_with('/') && row.name.starts_with(name);
    let shown = |row: Row| json!({ "name": row.name, "value": row.value, "change": row.change });
    if names.is_empty() {
        let (skills, rest): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(|row| is(row, "skills/"));
        return Ok(json!({ "settings": rest.into_iter().map(shown).collect::<Vec<_>>(), "skills": skills.len() / 2 }));
    }
    let unknown: Vec<&str> =
        names.iter().map(String::as_str).filter(|name| !GROUPS.contains(name) && !rows.iter().any(|row| is(row, name))).collect();
    if !unknown.is_empty() {
        let cut = |name: &str| name.chars().take(80).collect::<String>();
        let unknown: Vec<String> = unknown.iter().take(5).map(|name| format!("{:?}", cut(name))).collect();
        return Err(format!("no setting {}; without names you get them all, and skills/ gives the skills'", unknown.join(", ")));
    }
    let rows: Vec<Value> = rows.into_iter().filter(|row| names.iter().any(|name| is(row, name))).map(shown).collect();
    Ok(json!({ "settings": rows }))
}

pub(super) fn get(names: &[String]) -> Result<Value, String> {
    let settings = allowed()?;
    answer(settings, Around::now(names)?, names)
}

fn answer(settings: Settings, mut around: Around, names: &[String]) -> Result<Value, String> {
    let missing = std::mem::take(&mut around.missing);
    let mut answer = picked(rows(settings, around), names)?;
    if missing.contains_key("skills/") {
        answer["skills"] = Value::Null;
    }
    if !missing.is_empty() {
        answer["missing"] = missing.into();
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::super::guide::guide_text_as;
    use super::super::tools::{names_as, tools_for};
    use super::super::{dispatch, Call};
    use super::*;
    use crate::agents;
    use crate::settings::OwnSettings;

    fn around(items: Vec<Item>) -> Around {
        let account = |provider, name: &str| AccountInfo { provider, name: name.into(), path: format!("/accounts/{name}") };
        Around {
            accounts_root: "/accounts".into(),
            accounts: vec![account(Provider::Claude, "work"), account(Provider::Codex, "spare")],
            items,
            power: crate::power::power_state(),
            clis: vec![(Provider::Claude, json!({ "version": "9.9.9", "update": "idle" }))],
            missing: Map::new(),
        }
    }

    fn shown(settings: &str, names: &[&str]) -> Result<Value, String> {
        let item = |skill, name: &str| Item { skill, name: name.into(), roles: json!(["chat", "lead"]) };
        let items = vec![item(true, "review"), item(true, "unused"), item(false, "team.md")];
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        picked(rows(serde_json::from_str(settings).unwrap(), around(items)), &names)
    }

    fn value(answer: &Value, name: &str) -> Value {
        let rows = answer["settings"].as_array().unwrap();
        rows.iter().find(|row| row["name"] == name).unwrap_or_else(|| panic!("no {name}: {answer}"))["value"].clone()
    }

    const SET: &str = r#"{ "keepAwake": false, "maxHelpers": 900, "copyOnSelect": "account",
        "agentBlockedAccounts": ["claude/work"], "codexTrustedRoots": ["/work"],
        "library": { "skills": { "review": ["claude", "!claude/work"], "gone": ["all"] }, "instructions": { "team.md": ["all"] } } }"#;

    #[test]
    fn the_rows_say_what_is_in_force_and_leave_the_skills_to_be_asked_for() {
        let all = shown(SET, &[]).unwrap();
        assert_eq!(value(&all, "keepAwake"), false);
        assert_eq!(value(&all, "maxHelpers"), 64, "held to its range, as a spawn holds it");
        assert_eq!(value(&all, "copyOnSelect"), "asSet");
        assert_eq!(value(&all, "agentSettings"), true, "on where the file names none");
        assert_eq!(value(&all, "codexTrustedRoots"), json!(["/work"]));
        assert_eq!((value(&all, "accounts/claude/work"), value(&all, "accounts/codex/spare")), (json!(false), json!(true)));
        assert_eq!(value(&all, "instructions/team.md"), json!({ "accounts": ["all"], "roles": ["chat", "lead"] }));
        assert_eq!(value(&all, "cli/claude")["version"], "9.9.9");
        assert_eq!(value(&all, "luna")["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(all["skills"], 2);
        assert!(!all.to_string().contains("skills/"), "{all}");
        let rows = all["settings"].as_array().unwrap();
        for row in rows {
            let by = match row["name"].as_str().unwrap() {
                "power" => "luna_power_set",
                "keepAwake" | "delegateAutoCompactTokens" | "copyOnSelect" => NOW,
                "maxHelpers" => ASKS,
                name if name.starts_with("accounts/") => ASKS,
                _ => WINDOW,
            };
            assert_eq!(row["change"], by, "{row}");
        }
    }

    #[test]
    fn names_give_those_rows_alone_and_one_that_finds_nothing_is_an_error() {
        let skills = shown(SET, &["skills/"]).unwrap();
        assert_eq!(skills["settings"].as_array().unwrap().len(), 4, "{skills}");
        assert_eq!(value(&skills, "skills/review/accounts"), json!(["claude", "!claude/work"]));
        assert_eq!(value(&skills, "skills/unused/accounts"), json!([]), "one no account gets");
        assert_eq!(value(&skills, "skills/unused/roles"), json!(["chat", "lead"]));
        assert!(!skills.to_string().contains("gone"), "a skill the Library no longer holds is no row");
        let two = shown(SET, &["maxHelpers", "skills/review/"]).unwrap();
        assert_eq!(two["settings"].as_array().unwrap().len(), 3, "{two}");
        let e = shown(SET, &["maxHelpers", "maxhelpers", "skills/none/", "skill"]).unwrap_err();
        assert!(e.contains(r#""maxhelpers", "skills/none/", "skill""#), "{e}");
        assert!(shown(SET, &[&"x".repeat(9000)]).unwrap_err().len() < 300, "a long name is cut");
        // A group there is nothing of is an empty answer.
        let none = picked(rows(Settings::default(), around(Vec::new())), &["skills/".into()]).unwrap();
        assert_eq!(none, json!({ "settings": [] }));
    }

    /// A Library that cannot be listed costs its own rows alone, and is not
    /// even asked for where none of them is.
    #[test]
    fn what_cannot_be_looked_up_hides_nothing_else() {
        let _own = OwnSettings::new("mcp-missing", Some("{}"));
        let get = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            let around = Around::from(&names, || Err("no accounts".into()), || Err("no library".into()))?;
            answer(Settings::default(), around, &names)
        };
        let all = get(&[]).unwrap();
        assert_eq!(value(&all, "maxHelpers"), Settings::default().max_helpers);
        assert_eq!(all["missing"], json!({ "accounts/": "no accounts", "instructions/": "no library", "skills/": "no library" }));
        assert!(all["skills"].is_null(), "no count is not a count of none: {all}");
        assert_eq!(get(&["maxHelpers"]).unwrap()["settings"].as_array().unwrap().len(), 1);
        assert_eq!(get(&["skills/"]).unwrap_err(), "no library");
        assert_eq!(get(&["accounts/claude/work"]).unwrap_err(), "no accounts");
    }

    /// Nobody knows then whether the person has turned it off.
    #[test]
    fn settings_that_never_read_offer_no_tool() {
        let _own = OwnSettings::new("mcp-unread", Some(OwnSettings::CUT));
        assert!(!on());
        let why = allowed().err().unwrap();
        assert!(why.contains("settings.json") && !why.contains(std::path::MAIN_SEPARATOR) && !why.contains("column"), "{why}");
    }

    /// What is only proposed is no item yet; one left out of the exchange is.
    #[test]
    fn the_items_are_those_the_library_holds() {
        let row = |kind: &str, name: &str, version: Value| json!({ "kind": kind, "name": name, "version": version, "roles": [] });
        let mut excluded = row("skill", "odd", Value::Null);
        excluded["excluded"] = json!("a link");
        let list = json!({ "items": [
            row("skill", "here", json!("v1")), row("skill", "proposed", Value::Null), excluded,
            row("system", "role-lead", json!("v1")), row("instructions", "team.md", json!("v1")),
        ] });
        let names: Vec<(bool, String)> = items_in(&list).into_iter().map(|i| (i.skill, i.name)).collect();
        assert_eq!(names, [(true, "here".into()), (true, "odd".into()), (false, "team.md".into())]);
    }

    /// Off, the tool is in no new list, no topic and no allow list, and a
    /// chat that was offered it before is refused from the next call on. A
    /// file that does not read is no yes either.
    #[test]
    fn the_switch_takes_the_tool_away_from_a_chat_that_has_it() {
        let own = OwnSettings::new("mcp-switch", None);
        let accounts = own.dir.join("accounts");
        std::fs::create_dir_all(accounts.join("anthropic/work")).unwrap();
        let write = |on: bool| own.write(&json!({ "accountsRoot": accounts, "agentSettings": on }).to_string());
        let caller = "settings-switch";
        let token = agents::register(caller, Provider::Claude, "", "", None, true, json!({})).unwrap();
        let _presenting = agents::presenting(caller, &token);
        let call = || {
            let out =
                dispatch::call(caller, &json!({ "name": "luna_settings_get", "arguments": { "names": ["accounts/"] } }), &Call::new());
            (out["isError"] == true, out["content"][0]["text"].as_str().unwrap().to_owned())
        };
        let told = || {
            let index = guide_text_as(None, true).unwrap();
            [tools_for(caller).to_string(), names_as(true).join(" "), index].map(|text| text.contains("luna_settings_get"))
        };
        write(true);
        let (failed, text) = call();
        assert!(!failed && text.contains("accounts/claude/work"), "{text}");
        assert_eq!(told(), [true; 3]);
        write(false);
        let (failed, text) = call();
        assert!(failed && text.contains("the user has turned this off"), "{text}");
        assert_eq!(told(), [false; 3]);
        assert!(guide_text_as(Some("luna_settings_get"), true).is_err());
        write(true);
        assert!(!call().0);
        let changes = json!([{ "name": "accounts/claude/work", "was": true, "value": false }]);
        let out = dispatch::call(caller, &json!({ "name": "luna_setting_set", "arguments": { "changes": changes } }), &Call::new());
        assert!(out["isError"] != true, "{out}");
        assert!(out["content"][0]["text"].as_str().unwrap().contains(r#""value":false"#), "{out}");
        assert_eq!(crate::settings::get_checked().unwrap().agent_blocked_accounts, ["claude/work"]);
        own.write(OwnSettings::CUT);
        let (failed, text) = call();
        assert!(failed && text.contains("cannot be read now"), "{text}");
        agents::forget(caller);
    }
}
