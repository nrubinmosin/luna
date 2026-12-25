//! `luna_settings_get`: what Luna is set to on This PC, as rows of a name, a
//! value and who changes it. For the person's chats alone, and only while
//! Settings → Helpers lets them (`Settings::agent_settings`); an environment's
//! copy of the settings is This PC's, so its sessions have no such tool.
//! Every struct of the settings is taken apart in `rows`: a new field in one
//! does not compile until somebody has said whether a chat may read it.

use crate::accounts::AccountInfo;
use crate::boundary::AccountPath;
use crate::library::exchange::legible;
use crate::power::PowerState;
use crate::provider::Provider;
use crate::settings::{Audiences, CopyOnSelect, LibraryFolder, LibrarySettings, RunPlaces, Settings, SettingsParents};
use luna_window::dto::WaitingTexts;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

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

/// The folders a Claude Code account's config marks as trusted: this and the
/// account's name.
const CLAUDE_FOLDERS: &str = "claudeTrustedFolders/";

/// The most folders one answer names, and the most characters of one: a CLI's
/// config is a file any program of the person's writes.
const FOLDERS: usize = 200;
const FOLDER_CHARS: usize = 1000;

/// The most bytes of one answer, what does not fit told as a count. Codex
/// keeps 10,000 tokens of a tool's result, at four bytes each, and cuts the
/// rest out of its middle; Claude Code takes 25,000 (docs/cli-compatibility.md).
/// Below the smaller, as Codex counts the quotes of the text escaped.
const ANSWER: usize = 30_000;

struct Row {
    name: String,
    value: Value,
    change: &'static str,
    folders: Option<Folders>,
}

/// A list of folders of the person's projects. Its row is given only to a chat
/// that asks for it by its whole name.
struct Folders {
    /// What they are, for that chat.
    lists: &'static str,
    /// What an answer may show of them, and how many there are.
    shown: Vec<Value>,
    all: usize,
}

impl Row {
    fn folders<T>(name: String, lists: &'static str, all: &[T], path: impl Fn(&T) -> &str, shown: impl Fn(&T) -> Value) -> Row {
        let fit = all.iter().filter(|folder| path(folder).chars().count() <= FOLDER_CHARS).take(FOLDERS);
        let folders = Folders { lists, shown: fit.map(shown).collect(), all: all.len() };
        Row { name, value: Value::Null, change: WINDOW, folders: Some(folders) }
    }

    /// The row as it is answered, its folders held to `room` bytes.
    fn told(self, room: usize) -> Value {
        let mut told = json!({ "name": self.name, "value": self.value, "change": self.change });
        if let Some(Folders { lists, shown, all }) = self.folders {
            told["lists"] = lists.into();
            told["value"] = json!({ "folders": [], "more": all });
            let mut room = room.saturating_sub(size(&told));
            let shown = fitting(shown, &mut room);
            let more = all - shown.len();
            told["value"] = if more == 0 { json!(shown) } else { json!({ "folders": shown, "more": more }) };
        }
        told
    }
}

/// The bytes a value takes in an answer, with what stands between two.
fn size(value: &Value) -> usize {
    value.to_string().len() + 1
}

/// Those of `values` there is room for. One too long is passed over, never cut.
fn fitting(values: impl IntoIterator<Item = Value>, room: &mut usize) -> Vec<Value> {
    let fits = |value: &Value| {
        let left = room.checked_sub(size(value));
        *room = left.unwrap_or(*room);
        left.is_some()
    };
    values.into_iter().filter(fits).collect()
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
    /// The one account whose trusted folders were asked for, with their names
    /// and whether Claude Code may go by something else than those marks.
    trusted: Option<(String, Vec<String>, bool)>,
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
            trusted: None,
            missing: Map::new(),
        }
    }

    /// `closed`: the accounts the person closed to agents.
    fn now(names: &[String], closed: &[String]) -> Result<Around, String> {
        let trusted = one_claude_account(names)?;
        let mut around = Around::from(names, crate::accounts::list_accounts, || {
            let list = crate::library::exchange::list().map_err(|e| crate::library::unread_file().unwrap_or(e))?;
            Ok(items_in(&list))
        })?;
        if let Some(name) = trusted {
            // The name finds one of Luna's accounts; nothing is opened by it.
            // A closed one is refused as `luna_account_get` refuses it, in the
            // words for one there is not, before anything of it is read.
            let account = around.accounts.iter().find(|a| a.provider == Provider::Claude && a.name == name && !is_closed(a, closed));
            let account = account.ok_or_else(|| {
                let name = name.chars().take(80).collect::<String>();
                format!("no Claude Code account {name:?} agents may use; luna_account_list lists them")
            })?;
            let read = AccountPath::try_from(account.path.clone()).and_then(crate::claude::trust::trusted_names);
            // Not why: the error names the file and can quote the person's disk.
            let (folders, beyond) = read
                .map_err(|_| format!("the .claude.json of claude/{} cannot be read now, so what it trusts is not known", account.name))?;
            around.trusted = Some((account.name.clone(), folders, beyond));
        }
        Ok(around)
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
        if asked("accounts/") || asked(CLAUDE_FOLDERS) {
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

fn is_closed(account: &AccountInfo, closed: &[String]) -> bool {
    closed.contains(&format!("{}/{}", account.provider.as_str(), account.name))
}

/// The Claude Code account whose trusted folders `names` asks for. One in a
/// request: a chat that needs one project's account does not get the folders
/// of them all with it.
fn one_claude_account(names: &[String]) -> Result<Option<&str>, String> {
    let group = CLAUDE_FOLDERS.trim_end_matches('/');
    let mut asked = names.iter().filter_map(|name| name.strip_prefix(group)).filter(|rest| rest.is_empty() || rest.starts_with('/'));
    let Some(first) = asked.next() else { return Ok(None) };
    match first.strip_prefix('/') {
        Some(account) if !account.is_empty() && !account.ends_with('/') && asked.all(|other| other == first) => Ok(Some(account)),
        _ => Err(format!("{group} is given for one account in a request, by its whole name: {CLAUDE_FOLDERS}<account>")),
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
    let row = |change: &'static str| move |name: &str, value: Value| Row { name: name.into(), value, change, folders: None };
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
        Row::folders(
            "codexTrustedRoots".into(),
            "folders of the user's projects set as trusted for Codex in Luna, with all in them, for every account",
            codex_trusted_roots,
            |folder| folder,
            |folder| json!(legible(folder)),
        ),
        window("trustCodexHooks", json!(trust_codex_hooks)),
        window("librarySource", json!(source)),
        window("noInstructions", json!(no_instructions)),
        Row::folders(
            "folders".into(),
            "folders of the user's projects with rules of their own for the Library's skills",
            folders,
            |folder| &folder.path,
            |LibraryFolder { path, skills, slug: _ }| {
                let skills: BTreeMap<String, &Vec<String>> = skills.iter().map(|(name, reach)| (legible(name), reach)).collect();
                json!({ "path": legible(path), "skills": skills })
            },
        ),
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
            folders: None,
        },
        window("luna", json!({ "version": env!("CARGO_PKG_VERSION") })),
    ];
    rows.extend(around.clis.into_iter().map(|(p, value)| window(&format!("cli/{}", p.as_str()), value)));
    rows.extend(around.accounts.iter().map(|a| {
        let account = format!("{}/{}", a.provider.as_str(), a.name);
        asks(&format!("accounts/{account}"), json!(!is_closed(a, agent_blocked_accounts)))
    }));
    let claude = around.accounts.iter().filter(|a| a.provider == Provider::Claude && !is_closed(a, agent_blocked_accounts));
    rows.extend(claude.map(|a| {
        let (folders, beyond) = match &around.trusted {
            Some((name, folders, beyond)) if *name == a.name => (folders.as_slice(), *beyond),
            _ => Default::default(),
        };
        let lists = if beyond {
            "folders of the user's projects marked as trusted in this account's .claude.json, by which Claude Code may not go here"
        } else {
            "folders of the user's projects marked as trusted in this account's .claude.json. Claude Code still asks in some"
        };
        Row::folders(format!("{CLAUDE_FOLDERS}{}", a.name), lists, folders, |folder| folder, |folder| json!(legible(folder)))
    }));
    let reach = |of: &BTreeMap<String, Vec<String>>, name: &str| json!(of.get(name).cloned().unwrap_or_default());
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
/// are, and those that list the person's folders, whose names it says. A name
/// that finds nothing is an error, not a row less. Held to `room` bytes, with
/// how many rows that leaves out.
fn picked(rows: Vec<Row>, names: &[String], room: usize) -> Result<Value, String> {
    let is = |row: &Row, name: &str| row.name == name || row.folders.is_none() && name.ends_with('/') && row.name.starts_with(name);
    let answered = |mut answer: Value, left: usize| {
        if left > 0 {
            answer["more"] = left.into();
        }
        answer
    };
    // For what stands around the rows.
    let mut room = room.saturating_sub(100);
    if names.is_empty() {
        let (skills, rest): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(|row| is(row, "skills/"));
        let (folders, rest): (Vec<Row>, Vec<Row>) = rest.into_iter().partition(|row| row.folders.is_some());
        let all = rest.len() + folders.len();
        let rows = fitting(rest.into_iter().map(|row| row.told(0)), &mut room);
        let by_name = fitting(folders.into_iter().map(|row| row.name.into()), &mut room);
        let left = all - rows.len() - by_name.len();
        return Ok(answered(json!({ "settings": rows, "skills": skills.len() / 2, "askByName": by_name }), left));
    }
    let unknown: Vec<&str> =
        names.iter().map(String::as_str).filter(|name| !GROUPS.contains(name) && !rows.iter().any(|row| is(row, name))).collect();
    if !unknown.is_empty() {
        let cut = |name: &str| name.chars().take(80).collect::<String>();
        let unknown: Vec<String> = unknown.iter().take(5).map(|name| format!("{:?}", cut(name))).collect();
        return Err(format!("no setting {}; without names you get them all, and skills/ gives the skills'", unknown.join(", ")));
    }
    let asked = rows.into_iter().filter(|row| names.iter().any(|name| is(row, name)));
    let (folders, rest): (Vec<Row>, Vec<Row>) = asked.partition(|row| row.folders.is_some());
    let all = rest.len();
    // The lists come last and share what the other rows leave, a part of it
    // kept for each: there are three at most.
    let kept = folders.len() * ANSWER / 10;
    let mut others = room.saturating_sub(kept);
    let mut rows = fitting(rest.into_iter().map(|row| row.told(0)), &mut others);
    let left = all - rows.len();
    room = others + kept;
    let lists = folders.len();
    for (i, row) in folders.into_iter().enumerate() {
        let row = row.told(room / (lists - i));
        room = room.saturating_sub(size(&row));
        rows.push(row);
    }
    Ok(answered(json!({ "settings": rows }), left))
}

pub(super) fn get(names: &[String]) -> Result<Value, String> {
    let settings = allowed()?;
    let around = Around::now(names, &settings.agent_blocked_accounts)?;
    answer(settings, around, names)
}

fn answer(settings: Settings, mut around: Around, names: &[String]) -> Result<Value, String> {
    let missing = std::mem::take(&mut around.missing);
    let without_skills = missing.contains_key("skills/");
    let missing = Value::from(missing);
    let mut answer = picked(rows(settings, around), names, ANSWER.saturating_sub(size(&missing)))?;
    if without_skills {
        answer["skills"] = Value::Null;
    }
    if missing != json!({}) {
        answer["missing"] = missing;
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
            accounts: vec![account(Provider::Claude, "work"), account(Provider::Claude, "home"), account(Provider::Codex, "spare")],
            items,
            power: crate::power::power_state(),
            clis: vec![(Provider::Claude, json!({ "version": "9.9.9", "update": "idle" }))],
            trusted: None,
            missing: Map::new(),
        }
    }

    fn shown(settings: &str, names: &[&str]) -> Result<Value, String> {
        let item = |skill, name: &str| Item { skill, name: name.into(), roles: json!(["chat", "lead"]) };
        let items = vec![item(true, "review"), item(true, "unused"), item(false, "team.md")];
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        picked(rows(serde_json::from_str(settings).unwrap(), around(items)), &names, ANSWER)
    }

    fn value(answer: &Value, name: &str) -> Value {
        let rows = answer["settings"].as_array().unwrap();
        rows.iter().find(|row| row["name"] == name).unwrap_or_else(|| panic!("no {name}: {answer}"))["value"].clone()
    }

    const SET: &str = r#"{ "keepAwake": false, "maxHelpers": 900, "copyOnSelect": "account",
        "agentBlockedAccounts": ["claude/work"], "codexTrustedRoots": ["/p/codex", "/p/a\u202eb\u200bc\u0085d"],
        "library": { "skills": { "review": ["claude", "!claude/work"], "gone": ["all"] }, "instructions": { "team.md": ["all"] },
            "folders": [{ "path": "/p/rules", "skills": { "review": ["none"] }, "slug": "rules" }] } }"#;

    #[test]
    fn the_rows_say_what_is_in_force_and_leave_the_skills_to_be_asked_for() {
        let all = shown(SET, &[]).unwrap();
        assert_eq!(value(&all, "keepAwake"), false);
        assert_eq!(value(&all, "maxHelpers"), 64, "held to its range, as a spawn holds it");
        assert_eq!(value(&all, "copyOnSelect"), "asSet");
        assert_eq!(value(&all, "agentSettings"), true, "on where the file names none");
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
        let none = picked(rows(Settings::default(), around(Vec::new())), &["skills/".into()], ANSWER).unwrap();
        assert_eq!(none, json!({ "settings": [] }));
    }

    /// The person's folders are in no full answer and under no prefix, of
    /// either CLI; the full answer says how to ask.
    #[test]
    fn folders_are_given_only_by_their_whole_name() {
        let all = shown(SET, &[]).unwrap();
        // Not the account that is closed to agents.
        assert_eq!(all["askByName"], json!(["codexTrustedRoots", "folders", "claudeTrustedFolders/home"]), "{all}");
        assert!(!all.to_string().contains("/p/"), "{all}");
        let lists = shown(SET, &["codexTrustedRoots", "folders"]).unwrap();
        // What shows as nothing, or turns the text around, is spelled out.
        assert_eq!(value(&lists, "codexTrustedRoots"), json!(["/p/codex", "/p/a\\u{202e}b\\u{200b}c\\u{85}d"]));
        assert_eq!(value(&lists, "folders"), json!([{ "path": "/p/rules", "skills": { "review": ["none"] } }]));
        for row in lists["settings"].as_array().unwrap() {
            assert!(row["change"] == WINDOW && row["lists"].as_str().unwrap().contains("the user's projects"), "{row}");
        }
        for prefix in ["claudeTrustedFolders/", "codexTrustedRoots/", "folders/"] {
            assert!(shown(SET, &[prefix]).is_err(), "{prefix}");
        }
        let one = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            one_claude_account(&names).map(|name| name.map(str::to_owned))
        };
        assert_eq!(one(&["maxHelpers", "claudeTrustedFoldersOf"]), Ok(None));
        assert_eq!(one(&["claudeTrustedFolders/work", "claudeTrustedFolders/work"]), Ok(Some("work".into())));
        for many in [
            &["claudeTrustedFolders"][..],
            &["claudeTrustedFolders/"],
            &["claudeTrustedFolders/work/"],
            &["claudeTrustedFolders/work", "claudeTrustedFolders/home"],
            &["claudeTrustedFolders/work", "claudeTrustedFolders/"],
        ] {
            assert!(one(many).unwrap_err().contains("one account in a request"), "{many:?}");
        }
    }

    #[test]
    fn a_list_of_folders_is_held_to_a_size_and_says_what_it_leaves_out() {
        let told = |folders: &[String], room: usize| {
            Row::folders("any".into(), "folders", folders, |folder| folder, |folder| json!(folder)).told(room)["value"].clone()
        };
        let long = "x".repeat(FOLDER_CHARS + 1);
        // The long one first: it is left out for its length, not for its place.
        let few = [long.clone(), "/p/a".into(), "x".repeat(FOLDER_CHARS)];
        assert_eq!(told(&few, ANSWER), json!({ "folders": few[1..], "more": 1 }));
        let many: Vec<String> = [long].into_iter().chain((0..FOLDERS + 5).map(|n| format!("/p/{n}"))).collect();
        let value = told(&many, ANSWER);
        assert_eq!((value["folders"].as_array().unwrap().len(), &value["more"]), (FOLDERS, &json!(6)));
        assert_eq!(value["folders"][0], "/p/0");
        assert_eq!(told(&few[1..2], 0), json!({ "folders": [], "more": 1 }), "no room is not no folders");
    }

    /// Whatever the person has set, an answer is one the CLIs take whole.
    #[test]
    fn a_whole_answer_is_held_to_what_a_cli_takes() {
        let paths = |of: &str| (0..150).map(|n| format!("/{of}/{n}/{}", "x".repeat(800))).collect::<Vec<_>>();
        let rules: Vec<Value> = paths("rules").into_iter().map(|path| json!({ "path": path, "skills": {}, "slug": "x" })).collect();
        let set = json!({ "codexTrustedRoots": paths("codex"), "library": { "folders": rules } }).to_string();
        let settings = || serde_json::from_str::<Settings>(&set).unwrap();
        let skills = || (0..400).map(|n| Item { skill: true, name: format!("skill-{n}"), roles: json!(["chat"]) }).collect();
        let fits = |answer: &Value| assert!(answer.to_string().len() <= ANSWER, "{}", answer.to_string().len());

        let mut trusting = around(Vec::new());
        trusting.trusted = Some(("home".into(), paths("claude"), false));
        let names = ["codexTrustedRoots", "folders", "claudeTrustedFolders/home"];
        let lists = picked(rows(settings(), trusting), &names.map(String::from), ANSWER).unwrap();
        fits(&lists);
        for name in names {
            let value = value(&lists, name);
            let given = value["folders"].as_array().unwrap().len();
            assert!(given >= 8 && value["more"] == 150 - given, "each gets its share: {name} {given}");
        }

        let some = picked(rows(settings(), around(skills())), &["skills/".into(), "folders".into()], ANSWER).unwrap();
        fits(&some);
        let given = some["settings"].as_array().unwrap().len();
        assert!(given > 200 && some["more"] == 801 - given, "{given} {}", some["more"]);
        assert!(!value(&some, "folders")["folders"].as_array().unwrap().is_empty(), "the skills do not take all of it");

        let mut many = around(Vec::new());
        many.accounts.extend((0..2000).map(|n| AccountInfo { provider: Provider::Claude, name: format!("a{n}"), path: String::new() }));
        many.missing.insert("skills/".into(), "x".repeat(500).into());
        let all = answer(settings(), many, &[]).unwrap();
        fits(&all);
        assert!(all["more"].as_u64().unwrap() > 1000 && value(&all, "keepAwake").is_boolean(), "{}", all["more"]);
        assert!(shown(SET, &[]).unwrap().get("more").is_none(), "nothing is left out of an ordinary one");
    }

    /// From the account's own file, one account's alone, and never a word of
    /// the file's that is no trusted folder. What changes trust is no tool's.
    #[test]
    fn a_chat_reads_the_folders_one_claude_account_trusts() {
        let own = OwnSettings::new("mcp-trusted", None);
        let accounts = own.dir.join("accounts");
        let account = |name: &str, config: Option<&str>| {
            let dir = accounts.join("anthropic").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            if let Some(config) = config {
                std::fs::write(dir.join(".claude.json"), config).unwrap();
            }
        };
        let config = |folder: &str| {
            json!({ "oauthAccount": { "emailAddress": "someone@example.com" }, "projects": {
                folder: { "hasTrustDialogAccepted": true, "history": ["a prompt"] },
                "/not/trusted": { "hasTrustDialogAccepted": false },
            } })
            .to_string()
        };
        account("work", Some(&config("/p/work")));
        account("home", Some(&config("/p/home")));
        account("new", None);
        // A config of an older Claude Code, which goes before the marks.
        account("old", Some(&config("/p/old")));
        std::fs::write(accounts.join("anthropic/old/.config.json"), "{}").unwrap();
        account("cut", Some(r#"{"projects":{"/p/secret":"#));
        account("hidden", Some(&config("/p/a\u{202e}b\u{200b}c\u{85}d")));
        // Closed to agents: one that would give folders, one that does not read.
        account("closed", Some(&config("/p/closed")));
        account("closed-cut", Some("{"));
        let blocked = ["claude/closed", "claude/closed-cut", "codex/home"];
        let write = |on: bool| {
            own.write(&json!({ "accountsRoot": accounts, "agentSettings": on, "agentBlockedAccounts": blocked }).to_string());
        };
        write(true);
        let caller = "settings-trusted";
        let token = agents::register(caller, Provider::Codex, "", "", None, true, json!({})).unwrap();
        let _presenting = agents::presenting(caller, &token);
        let call = |tool: &str, arguments: Value| {
            let out = dispatch::call(caller, &json!({ "name": tool, "arguments": arguments }), &Call::new());
            (out["isError"] == true, out["content"][0]["text"].as_str().unwrap().to_owned())
        };
        let get = |names: &[&str]| call("luna_settings_get", json!({ "names": names }));

        let (failed, text) = get(&["claudeTrustedFolders/work"]);
        assert!(!failed && text.contains("/p/work") && text.contains("folders of the user's projects"), "{text}");
        for other in ["/p/home", "/not/trusted", "someone@example.com", "a prompt"] {
            assert!(!text.contains(other), "{other}: {text}");
        }
        assert!(!text.contains("may not go here"), "{text}");
        let (failed, text) = get(&["claudeTrustedFolders/old"]);
        assert!(!failed && text.contains("/p/old") && text.contains("may not go here"), "{text}");
        let (failed, text) = get(&["claudeTrustedFolders/hidden"]);
        assert!(!failed && text.contains(r"/p/a\\u{202e}b\\u{200b}c\\u{85}d"), "{text}");
        // As an account there is not, and before its config is read.
        let none = get(&["claudeTrustedFolders/none"]);
        assert!(none.0 && none.1.contains("no Claude Code account \"none\" agents may use; luna_account_list lists them"), "{none:?}");
        for closed in ["closed", "closed-cut"] {
            let (failed, text) = get(&[&format!("claudeTrustedFolders/{closed}")]);
            assert_eq!((failed, text), (true, none.1.replace("none", closed)));
        }
        let (failed, text) = get(&[]);
        assert!(!failed && text.contains("claudeTrustedFolders/home") && !text.contains("claudeTrustedFolders/closed"), "{text}");
        let (failed, text) = get(&["claudeTrustedFolders/new"]);
        assert!(!failed && text.contains(r#""value":[]"#), "no config yet: {text}");
        let (failed, text) = get(&["claudeTrustedFolders/cut"]);
        assert!(failed && text.contains("claude/cut cannot be read now") && !text.contains("secret"), "never no folders: {text}");
        assert!(!text.contains(&*own.dir.to_string_lossy()), "{text}");

        for refused in [
            &["claudeTrustedFolders/"][..],
            &["claudeTrustedFolders/work", "claudeTrustedFolders/home"],
            &["claudeTrustedFolders/../anthropic/work"],
            &["claudeTrustedFolders/codex/work"],
        ] {
            let (failed, text) = get(refused);
            assert!(failed && !text.contains("/p/"), "{refused:?}: {text}");
        }
        for all in [&[][..], &["accounts/"]] {
            let (failed, text) = get(all);
            assert!(!failed && !text.contains("/p/"), "{all:?}: {text}");
        }

        let change = json!([{ "name": "claudeTrustedFolders/work", "was": ["/p/work"], "value": [] }]);
        let (failed, text) = call("luna_setting_set", json!({ "changes": change }));
        assert!(failed && text.contains("only by the user, in Accounts"), "{text}");
        let left = std::fs::read_to_string(accounts.join("anthropic/work/.claude.json")).unwrap();
        assert_eq!(left, config("/p/work"));
        write(false);
        let (failed, text) = get(&["claudeTrustedFolders/work"]);
        assert!(failed && text.contains("the user has turned this off") && !text.contains("/p/"), "{text}");
        agents::forget(caller);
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
