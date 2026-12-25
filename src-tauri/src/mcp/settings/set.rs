//! `luna_setting_set`: a list of changes, all made or none, each against the
//! value the chat read (`was`). What takes away, or gives nobody a right, is
//! made at once. With one that gives more among them the whole list waits for
//! the operator's yes (agents/operator.rs). The setting and the direction
//! decide that (`Change::gives`), never who calls (ADR-0050). All is checked
//! again on the settings as they are under their lock, the yes too, which is
//! to what it was shown and nothing else, and saved by one write.

use super::*;
use crate::agents::operator::{ask_for_settings, Entry, Said, Wanted};
use crate::library::{self, Who};
use crate::settings::{Audience, Role, RunsOn};
use serde::Deserialize;

const MOST: usize = 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    name: String,
    was: Value,
    value: Value,
}

/// A change whose name and value will do, whatever the settings say now.
enum Change {
    KeepAwake(bool),
    CompactTokens(u32),
    CopyOnSelect(CopyOnSelect),
    MaxHelpers(u32),
    Account { key: String, open: bool },
    SkillAccounts { skill: String, reach: Vec<String> },
    SkillRoles { skill: String, roles: Audience },
}

/// What was made of it: the values before and after, as `rows` has them.
struct Made {
    name: String,
    was: Value,
    value: Value,
}

impl Made {
    fn moved(&self) -> bool {
        !same(&self.was, &self.value)
    }
}

fn log_lines(who: &str, made: &[Made], how: &str) -> Vec<String> {
    let all = made.iter().enumerate().filter(|(_, m)| m.moved());
    all.map(|(i, m)| format!("{who} set {}: {} → {} ({} of {}, {how})", m.name, m.was, m.value, i + 1, made.len())).collect()
}

fn typed<T: serde::de::DeserializeOwned>(asked: &Asked, takes: &str) -> Result<T, String> {
    T::deserialize(&asked.value).map_err(|_| format!("{} takes {takes}", asked.name))
}

impl Change {
    fn of(asked: &Asked, around: &Around) -> Result<Change, String> {
        let name = asked.name.as_str();
        Ok(match name {
            "keepAwake" => Change::KeepAwake(typed(asked, "true or false")?),
            "copyOnSelect" => Change::CopyOnSelect(match typed::<String>(asked, "off, on or asSet")?.as_str() {
                "off" => CopyOnSelect::Off,
                "on" => CopyOnSelect::On,
                "asSet" => CopyOnSelect::Account,
                _ => return Err("copyOnSelect takes off, on or asSet".into()),
            }),
            // A number the window would hold to its range is refused: another
            // than was asked for is nobody's choice.
            "delegateAutoCompactTokens" => {
                use luna_window::{DELEGATE_COMPACT_MAX as MAX, DELEGATE_COMPACT_MIN as MIN, DELEGATE_COMPACT_STEP as STEP};
                let takes = format!("0 for off, or {MIN} to {MAX} in steps of {STEP}");
                let tokens = typed(asked, &takes)?;
                if crate::settings::delegate_auto_compact_tokens(tokens).unwrap_or(0) != tokens {
                    return Err(format!("{name} takes {takes}"));
                }
                Change::CompactTokens(tokens)
            }
            "maxHelpers" => {
                let range = crate::agents::spawn::HELPERS_RANGE;
                let takes = format!("{} to {}", range.start(), range.end());
                let n = typed(asked, &takes)?;
                if !range.contains(&n) {
                    return Err(format!("{name} takes {takes}"));
                }
                Change::MaxHelpers(n)
            }
            _ => {
                if let Some(account) = name.strip_prefix("accounts/").filter(|account| around.has(account)) {
                    return Ok(Change::Account { key: account.into(), open: typed(asked, "true or false")? });
                }
                let of_skill = name.strip_prefix("skills/").and_then(|rest| rest.rsplit_once('/'));
                let held = of_skill.filter(|(skill, _)| around.items.iter().any(|item| item.skill && item.name == *skill));
                match held {
                    Some((skill, "accounts")) => {
                        let reach = library::tidy_reach(typed(asked, "a list of accounts")?).map_err(|e| format!("{name}: {}", cut(&e)))?;
                        Change::SkillAccounts { skill: skill.into(), reach }
                    }
                    Some((skill, "roles")) => {
                        let takes = "a list of chat, lead and helper, one at least";
                        let roles: Vec<Role> = typed(asked, takes)?;
                        // None would be every role to the settings.
                        if roles.is_empty() {
                            return Err(format!(
                                "{name} takes {takes}. A skill for nobody has no accounts, and no rule of its own in a folder"
                            ));
                        }
                        Change::SkillRoles { skill: skill.into(), roles: Audience::of(&roles) }
                    }
                    _ => return Err(not_here(name)),
                }
            }
        })
    }

    /// The value in force, as its row has it.
    fn now(&self, s: &Settings) -> Value {
        let helpers = crate::agents::spawn::helper_settings_of(s);
        match self {
            Change::KeepAwake(_) => json!(s.keep_awake),
            Change::CompactTokens(_) => json!(helpers.delegate_auto_compact_tokens),
            Change::CopyOnSelect(_) => json!(copy_word(s.copy_on_select)),
            Change::MaxHelpers(_) => json!(helpers.max_helpers),
            Change::Account { key, .. } => json!(!s.agent_blocked_accounts.contains(key)),
            Change::SkillAccounts { skill, .. } => json!(s.library.skills.get(skill).cloned().unwrap_or_default()),
            Change::SkillRoles { skill, .. } => json!(library::skill_audience(&s.library, skill).roles()),
        }
    }

    /// Why it cannot be made as the settings are, its value aside.
    fn unfit(&self, s: &Settings, around: &Around) -> Option<String> {
        let Change::SkillAccounts { skill, reach } = self else { return None };
        let had = s.library.skills.get(skill).map(Vec::as_slice).unwrap_or_default();
        // Edited into the file by hand: what it gives now cannot be weighed.
        if let Err(e) = library::tidy_reach(had.to_vec()) {
            return Some(format!("what is set now needs repair by the user, in Library: {}", cut(&e)));
        }
        // One that is gone may stay in the list, and is no news to it.
        let unknown = reach.iter().filter(|entry| !had.contains(entry)).find(|entry| {
            let account = entry.strip_prefix('!').unwrap_or(entry);
            account.contains('/') && !around.has(account)
        })?;
        Some(format!("Luna has no account {}", cut(unknown)))
    }

    /// Whether it lets anybody do or get what they did not before.
    fn gives(&self, s: &Settings) -> bool {
        match self {
            Change::KeepAwake(_) | Change::CompactTokens(_) | Change::CopyOnSelect(_) => false,
            Change::MaxHelpers(n) => *n > crate::agents::spawn::helper_settings_of(s).max_helpers,
            Change::Account { key, open } => *open && s.agent_blocked_accounts.contains(key),
            Change::SkillAccounts { skill, reach } => {
                let had = s.library.skills.get(skill).map(Vec::as_slice).unwrap_or_default();
                !library::moves(had, reach, &[]).0.is_empty()
            }
            Change::SkillRoles { skill, roles } => {
                let had = library::skill_audience(&s.library, skill);
                roles.roles().into_iter().any(|role| !had.takes(role))
            }
        }
    }

    /// As the operator is shown it; None where nothing changes.
    fn wanted(&self, s: &Settings, around: &Around) -> Option<Wanted> {
        const BRINGS: &str =
            "Its sessions then get the skill, which can bring permissions and commands of its own. Read it in Library first.";
        const EVERYWHERE: &str = "This PC and environments";
        let on = |on: bool| if on { "on" } else { "off" }.to_owned();
        let tokens = |n: u32| if n == 0 { "CLI decides".to_owned() } else { format!("at {n} tokens") };
        let gives = self.gives(s);
        let entries = |setting, was: Said, value: Said| Wanted {
            setting,
            item: None,
            gives,
            was,
            value,
            adds: Vec::new(),
            drops: Vec::new(),
            lets: None,
            place: EVERYWHERE,
        };
        let base = |setting, was: String, value: String| entries(setting, Said::Words(was), Said::Words(value));
        let of_skill = |w: Wanted, skill: &str| Wanted {
            item: Some(skill.into()),
            lets: gives.then(|| BRINGS.into()),
            place: match s.library.runs_on.skill_on(skill) {
                RunsOn::Both => EVERYWHERE,
                RunsOn::ThisPc => "This PC",
                RunsOn::Environments => "Environments",
            },
            ..w
        };
        let helpers = crate::agents::spawn::helper_settings_of(s);
        let wanted = match self {
            Change::KeepAwake(to) => Wanted { place: "This PC", ..base("Stay awake while sessions work", on(s.keep_awake), on(*to)) },
            Change::CompactTokens(to) => base("Shorten long conversations", tokens(helpers.delegate_auto_compact_tokens), tokens(*to)),
            Change::CopyOnSelect(to) => {
                let word = |value| match value {
                    CopyOnSelect::Off => "off",
                    CopyOnSelect::On => "on",
                    CopyOnSelect::Account => "as set in each account",
                };
                base("Copy text as you select it", word(s.copy_on_select).into(), word(*to).into())
            }
            Change::MaxHelpers(n) => Wanted {
                lets: gives.then(|| format!("One chat may then have up to {n} helpers at work, each on its account's usage.")),
                ..base("Helpers at work in one chat", helpers.max_helpers.to_string(), n.to_string())
            },
            Change::Account { key, open } => Wanted {
                item: Some(key.clone()),
                lets: gives.then(|| "Any chat or lead with Luna tools may then start helpers on this account.".into()),
                ..base("Helpers and leads may use it", on(!s.agent_blocked_accounts.contains(key)), on(*open))
            },
            Change::SkillAccounts { skill, reach } => {
                let had = s.library.skills.get(skill).map(Vec::as_slice).unwrap_or_default();
                let (adds, drops) = library::moves(had, reach, &around.accounts);
                let said = |who: Vec<Who>| who.into_iter().map(who_said).collect();
                let (adds, drops) = (said(adds), said(drops));
                of_skill(Wanted { adds, drops, ..entries("Accounts that get a skill", accounts_said(had), accounts_said(reach)) }, skill)
            }
            Change::SkillRoles { skill, roles } => {
                let had = library::skill_audience(&s.library, skill);
                let only = |some: &Audience, not: &Audience| roles_said(some.roles().into_iter().filter(|role| !not.takes(*role)));
                let (adds, drops) = (only(roles, &had), only(&had, roles));
                let all =
                    |of: &Audience| roles_said(of.roles().into_iter()).into_iter().map(|role| role.words).collect::<Vec<_>>().join(", ");
                of_skill(Wanted { adds, drops, ..base("Sessions a skill is for", all(&had), all(roles)) }, skill)
            }
        };
        (!same(&self.now(s), &self.after(s))).then_some(wanted)
    }

    /// The value it would leave, as its row has it.
    fn after(&self, s: &Settings) -> Value {
        let mut s = s.clone();
        self.make(&mut s);
        self.now(&s)
    }

    fn make(&self, s: &mut Settings) {
        match self {
            Change::KeepAwake(on) => s.keep_awake = *on,
            Change::CompactTokens(tokens) => s.delegate_auto_compact_tokens = *tokens,
            Change::CopyOnSelect(value) => s.copy_on_select = *value,
            Change::MaxHelpers(n) => s.max_helpers = *n,
            Change::Account { key, open } => crate::agents::spawn::account::open_account(s, key, *open),
            Change::SkillAccounts { skill, reach } => library::set_skill_reach(&mut s.library, skill, reach.clone()),
            Change::SkillRoles { skill, roles } => library::set_skill_audience(&mut s.library, skill, *roles),
        }
    }

    fn skill(&self) -> Option<&str> {
        match self {
            Change::SkillAccounts { skill, .. } | Change::SkillRoles { skill, .. } => Some(skill),
            _ => None,
        }
    }
}

impl Around {
    fn has(&self, account: &str) -> bool {
        self.accounts.iter().any(|a| account.split_once('/') == Some((a.provider.as_str(), a.name.as_str())))
    }
}

/// A CLI by the name the window has for it.
fn cli_said(provider: &str) -> &str {
    match provider {
        "claude" => "Claude Code",
        "codex" => "Codex",
        other => other,
    }
}

/// A skill's accounts, by the entries of its list.
fn accounts_said(reach: &[String]) -> Said {
    let said = |entry: &String| match entry.strip_prefix('!') {
        Some(out) if out.contains('/') => Entry { words: "not".into(), name: Some(out.into()) },
        Some(out) => Entry::words(format!("no {} account", cli_said(out))),
        None if entry == "all" => Entry::words("every account"),
        None if entry.contains('/') => Entry::name(entry),
        None => Entry::words(format!("every {} account", cli_said(entry))),
    };
    match reach {
        [] => Said::Words("no account".into()),
        _ => Said::Entries(reach.iter().map(said).collect()),
    }
}

fn who_said(who: Who) -> Entry {
    match who {
        Who::Account(name) => Entry::name(name),
        Who::Others(p) => Entry::words(format!("any other {} account, there now or added later", cli_said(p.as_str()))),
        Who::Later => Entry::words("accounts of a CLI Luna learns later"),
    }
}

fn roles_said(roles: impl Iterator<Item = Role>) -> Vec<Entry> {
    let said = |role| match role {
        Role::Chat => "chats",
        Role::Lead => "leads",
        Role::Helper => "helpers",
    };
    roles.map(|role| Entry::words(said(role))).collect()
}

/// Where in Luna's window the user changes it.
fn place(name: &str) -> Option<&'static str> {
    Some(match name.split('/').next().unwrap_or_default() {
        "maxHelpers" | "agentSettings" => "Settings → Helpers",
        "waitingTexts" => "Settings → New chats",
        "codexTrustedRoots" | "trustCodexHooks" => "Settings → Trusted folders",
        "luna" | "cli" => "Settings → Updates",
        "accounts" | "claudeTrustedFolders" => "Accounts",
        "accountsRoot" | "settingsParents" | "settingsSyncOnStart" => "Accounts",
        "skills" | "instructions" | "noInstructions" | "folders" | "runsOn" | "librarySource" => "Library",
        "power" => "Power",
        _ => return None,
    })
}

/// Why nothing here changes `name`.
fn not_here(name: &str) -> String {
    let shown = format!("{:?}", name.chars().take(80).collect::<String>());
    match place(name) {
        _ if name == "power" => "power is luna_power_set's".into(),
        Some(_) if name.starts_with("accounts/") => format!("Luna has no account {shown}"),
        Some(_) if name.starts_with("skills/") => format!("{shown} is not a skill's accounts or roles in the Library"),
        Some(place) => format!("{shown} is changed only by the user, in {place}"),
        None => format!("no setting {shown}"),
    }
}

/// Whether two values say the same: a list in any order.
fn same(a: &Value, b: &Value) -> bool {
    let set = |v: &Value| v.as_array().map(|items| items.iter().map(Value::to_string).collect::<std::collections::BTreeSet<_>>());
    match (set(a), set(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

fn none_made(why: &[String]) -> String {
    format!("nothing was changed: {}", why.join("; "))
}

/// What `changes` come to on `s`, the ones that give more first, as the
/// operator is shown them. An error names each that cannot be made.
fn checked(s: &Settings, asked: &[Asked], changes: &[Change], around: &Around) -> Result<Vec<Wanted>, String> {
    if !s.agent_settings {
        return Err(OFF.into());
    }
    let mut wrong = Vec::new();
    for (asked, change) in asked.iter().zip(changes) {
        let (name, now) = (&asked.name, change.now(s));
        if !same(&asked.was, &now) {
            wrong.push(format!("{name} is {now} now, not {}", short(&asked.was)));
        } else if let Some(why) = change.unfit(s, around) {
            wrong.push(format!("{name}: {why}"));
        }
    }
    if !wrong.is_empty() {
        return Err(none_made(&wrong));
    }
    let mut wanted: Vec<Wanted> = changes.iter().filter_map(|change| change.wanted(s, around)).collect();
    wanted.sort_by_key(|w| !w.gives);
    Ok(wanted)
}

fn asks(wanted: &[Wanted]) -> bool {
    wanted.iter().any(|w| w.gives)
}

/// The changes, on `s`; `granted`: what the operator said yes to. An error
/// leaves it unsaved.
fn make(s: &mut Settings, asked: &[Asked], changes: &[Change], around: &Around, granted: Option<&[Wanted]>) -> Result<Vec<Made>, String> {
    let wanted = checked(s, asked, changes, around)?;
    if asks(&wanted) && granted != Some(&wanted[..]) {
        return Err(none_made(&["this is no longer what the user was asked about. Read the settings again".into()]));
    }
    let made = |s: &Settings| changes.iter().map(|change| change.now(s)).collect::<Vec<_>>();
    let before = made(s);
    changes.iter().for_each(|change| change.make(s));
    let rows = asked.iter().zip(before).zip(made(s));
    Ok(rows.map(|((asked, was), value)| Made { name: asked.name.clone(), was, value }).collect())
}

/// The Library's settings as the changes would leave them, looked at before the
/// settings are locked: the folders with rules of their own can be slow to
/// answer. Refused where a Codex session would see a skill kept from it, for
/// want of room to hide them all: the window says so on a page, and here
/// nobody would.
fn weigh(asked: &[Asked], changes: &[Change], around: &Around, granted: Option<&[Wanted]>) -> Result<Value, String> {
    let before = allowed()?;
    let mut after = before.clone();
    make(&mut after, asked, changes, around, granted)?;
    if let Some(full) = library::no_room_to_hide(&before.library, &after.library)? {
        return Err(none_made(&[format!(
            "{} skills would have to be hidden from a Codex session on {}, and {} fit, so one that is not for it would show. \
             Only the user makes this change, in Library",
            full.hidden, full.account, full.fits
        )]));
    }
    Ok(json!(after.library))
}

/// What a chat sent, cut for an error.
fn short(value: &Value) -> String {
    cut(&value.to_string())
}

fn cut(text: &str) -> String {
    if text.chars().count() > 120 {
        format!("{}…", text.chars().take(120).collect::<String>())
    } else {
        text.into()
    }
}

/// The changes `asked` names, with what they are judged by looked up now.
fn read(asked: &[Asked]) -> Result<(Vec<Change>, Around), String> {
    let mut look: Vec<String> = asked.iter().map(|a| a.name.clone()).collect();
    if look.iter().any(|name| name.starts_with("skills/")) {
        look.push("accounts/".into());
    }
    // What the names need alone: the rest of the rows is not looked up, and
    // none of these is a list of folders, for which closed accounts matter.
    look.retain(|name| name.starts_with("skills/") || name.starts_with("accounts/"));
    let around = if look.is_empty() { Around::empty() } else { Around::now(&look, &[])? };
    let (mut changes, mut wrong) = (Vec::new(), Vec::new());
    for (i, one) in asked.iter().enumerate() {
        if asked[..i].iter().any(|other| other.name == one.name) {
            wrong.push(format!("{} is in the list twice", short(&json!(one.name))));
            continue;
        }
        match Change::of(one, &around) {
            Ok(change) => changes.push(change),
            Err(why) => wrong.push(why),
        }
    }
    if wrong.is_empty() {
        Ok((changes, around))
    } else {
        Err(none_made(&wrong))
    }
}

/// The operator's yes to `wanted`, or why there is none. It is taken back as
/// soon as one of the values moves or the switch goes off.
fn put_to_operator(
    caller: &str,
    wanted: &[Wanted],
    asked: &[Asked],
    changes: &[Change],
    around: &Around,
    canceled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let stands = || {
        let now = crate::settings::known().ok().and_then(|s| checked(&s, asked, changes, around).ok());
        !canceled() && now.as_deref() == Some(wanted)
    };
    let Err(why) = ask_for_settings(caller, wanted.to_vec(), &stands) else { return Ok(()) };
    let places: std::collections::BTreeSet<&str> = asked.iter().filter_map(|a| place(&a.name)).collect();
    let places = places.into_iter().collect::<Vec<_>>().join(", ");
    Err(format!("{}. Tell the user what you wanted to set and why; they can do it themselves in {places}", none_made(&[why])))
}

/// `canceled`: whether the call has been given up on while the operator
/// thinks.
pub(in crate::mcp) fn set(caller: &str, changes: &Value, canceled: &dyn Fn() -> bool) -> Result<Value, String> {
    let allowed = std::cell::Cell::new(false);
    let done = set_once_allowed(caller, changes, canceled, &allowed);
    // Their dialog went as if the changes were made, and the chat may say
    // nothing: the operator hears it from Luna.
    if done.is_err() && allowed.get() {
        crate::emit::to_ui("settings://not-made", ());
    }
    done
}

/// `yes`: set once the operator has allowed the changes. An error after that
/// is of a list of which nothing is saved.
fn set_once_allowed(caller: &str, changes: &Value, canceled: &dyn Fn() -> bool, yes: &std::cell::Cell<bool>) -> Result<Value, String> {
    let settings = allowed()?;
    let asked: Vec<Asked> = Deserialize::deserialize(changes).map_err(|_| "each of changes takes name, was and value, and no more")?;
    if asked.is_empty() || asked.len() > MOST {
        return Err(format!("changes takes 1 to {MOST}"));
    }
    let (mut changes, mut around) = read(&asked)?;
    let wanted = checked(&settings, &asked, &changes, &around)?;
    let granted = asks(&wanted).then_some(&wanted[..]);
    if granted.is_some() {
        // What would be refused after a yes is not asked.
        if changes.iter().any(|change| change.skill().is_some()) {
            weigh(&asked, &changes, &around, granted)?;
        }
        put_to_operator(caller, &wanted, &asked, &changes, &around, canceled)?;
        yes.set(true);
        // An account or a skill may have come or gone since.
        (changes, around) = read(&asked)?;
    }
    let how = if granted.is_some() { "allowed by the user" } else { "at once" };
    let skills: Vec<&str> = changes.iter().filter_map(Change::skill).collect();
    let weighed = if skills.is_empty() { None } else { Some(weigh(&asked, &changes, &around, granted)?) };
    #[cfg(test)]
    if let Some(meanwhile) = MEANWHILE.take() {
        meanwhile();
    }
    let read = std::cell::Cell::new(false);
    let work = |s: &mut Settings| {
        read.set(true);
        // Nor is a yes good for a call given up on, or a session handed over,
        // while what it is for was weighed and waited for the locks.
        if granted.is_some() && (canceled() || !crate::agents::still_persons_chat(caller)) {
            return Err(none_made(&["the call was given up on".into()]));
        }
        let made = make(s, &asked, &changes, &around, granted)?;
        if weighed.as_ref().is_some_and(|weighed| json!(s.library) != *weighed) {
            return Err(none_made(&["the Library's settings changed meanwhile. Call again".into()]));
        }
        Ok(made)
    };
    let done = if skills.is_empty() {
        let mut made = Vec::new();
        let saving = crate::settings::update_checked(|s| {
            made = work(s)?;
            Ok(())
        });
        saving.map(|()| {
            saved(caller, &made, how);
            (made, None)
        })
    } else {
        library::change_reaches(&skills, work, |made| saved(caller, made, how))
    };
    // Not read under the lock, it broke since `allowed` read it: the parser's
    // words can quote it.
    let (made, left) = done.map_err(|e| if read.get() { e } else { UNREAD.into() })?;
    follow(&changes, &made);
    let shown: Vec<Value> = made.iter().map(|m| json!({ "name": m.name, "was": m.was, "value": m.value })).collect();
    let mut answer = json!({ "changes": shown, "asked": granted.is_some() });
    if let Some(left) = left {
        answer["left"] = json!(left);
    }
    Ok(answer)
}

#[cfg(test)]
thread_local! {
    /// What a test has happen once the changes are weighed, before the locks.
    static MEANWHILE: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

/// Said as soon as they are saved, before the Library's pass: the log, and the
/// window's open pages, which would else send the old values back at the next
/// click. Library takes none until it has read again.
fn saved(caller: &str, made: &[Made], how: &str) {
    let who = match crate::agents::chat_name(caller) {
        Some(name) => format!("{name:?} ({caller})"),
        None => caller.to_owned(),
    };
    log_lines(&who, made, how).iter().for_each(|line| crate::log::info("settings", line));
    if made.iter().any(Made::moved) {
        crate::emit::to_ui("settings://changed", ());
    }
}

/// What goes by the new values.
fn follow(changes: &[Change], made: &[Made]) {
    for (change, _) in changes.iter().zip(made).filter(|(_, m)| m.moved()) {
        match change {
            Change::KeepAwake(on) => drop(crate::power::keep_awake_changed(*on)),
            Change::MaxHelpers(_) => crate::agents::spawn::max_helpers_changed(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
