//! Which accounts a skill or an instructions file is meant for: all of them, a
//! provider's, or ones picked by name, and of several instructions files the one
//! that names an account most closely.

use super::*;

pub(super) const ALL: &str = "all";

/// How closely a reach takes in this account: 2 by its name, 1 by its
/// provider, 0 as one of all; None when excluded or unmatched.
pub(super) fn closeness(reach: &[String], a: &AccountInfo) -> Option<u8> {
    let provider = a.provider.as_str();
    let (rank, excluded) = reach
        .iter()
        .filter_map(|r| {
            let (selector, excluded) = r.strip_prefix('!').map_or((r.as_str(), false), |s| (s, true));
            let rank = match selector {
                s if s.split_once('/') == Some((provider, a.name.as_str())) => 2,
                s if s == provider => 1,
                ALL if !excluded => 0,
                _ => return None,
            };
            Some((rank, excluded))
        })
        .max()?;
    (!excluded).then_some(rank)
}

/// Whether a reach takes in this account.
pub(super) fn reaches(reach: &[String], a: &AccountInfo) -> bool {
    closeness(reach, a).is_some()
}

/// Whom a reach takes in, as `moves` counts them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    /// `provider/name`.
    Account(String),
    /// Every account of the provider's that is not named.
    Others(Provider),
    /// Those of a CLI there is none of yet.
    Later,
}

/// Whom `new` takes in that `old` does not, and the other way about: of
/// `accounts` and those either names, by name, and all others of a provider as
/// one: those an environment has of its own, and the ones added later. Of two
/// reaches that `tidy_reach` lets through: an entry it refuses could stand
/// for an account there is not.
pub(crate) fn moves(old: &[String], new: &[String], accounts: &[AccountInfo]) -> (Vec<Who>, Vec<Who>) {
    let (mut gets, mut loses) = (Vec::new(), Vec::new());
    let mut say = |before: bool, after: bool, who: Who| match (before, after) {
        (false, true) => gets.push(who),
        (true, false) => loses.push(who),
        _ => {}
    };
    let named = |p: Provider| {
        let entries = old.iter().chain(new).filter_map(|r| r.strip_prefix('!').unwrap_or(r).split_once('/'));
        entries.filter(move |(q, _)| *q == p.as_str()).map(|(_, name)| name)
    };
    for p in Provider::ALL {
        let known = accounts.iter().filter(|a| a.provider == p).map(|a| a.name.as_str());
        for name in known.chain(named(p)).collect::<BTreeSet<_>>() {
            let a = stand_in(p, name);
            say(reaches(old, &a), reaches(new, &a), Who::Account(format!("{}/{name}", p.as_str())));
        }
        // No name, which no entry has, stands for all the others.
        let other = stand_in(p, "");
        say(reaches(old, &other), reaches(new, &other), Who::Others(p));
    }
    let all = |reach: &[String]| reach.iter().any(|r| r == ALL);
    say(all(old), all(new), Who::Later);
    (gets, loses)
}

/// Each entry `all`, a provider or `provider/account`, with exclusions
/// allowed for providers and named accounts.
pub(super) fn check_reach(reach: &[String], allow_exclusions: bool) -> Result<(), String> {
    let provider = |p: &str| Provider::ALL.iter().any(|x| x.as_str() == p);
    for r in reach {
        if !allow_exclusions && r.starts_with('!') {
            return Err(format!("{r} is an exclusion. Only skills and instructions for some roles can use exclusions"));
        }
        let selector = r.strip_prefix('!').unwrap_or(r);
        let fits = r == ALL
            || provider(selector)
            || selector.split_once('/').is_some_and(|(p, n)| provider(p) && !n.is_empty() && !n.contains('/'));
        if !fits {
            return Err(format!("{r} is not all, a provider, provider/account, or a provider or account exclusion"));
        }
    }
    Ok(())
}

/// An invalid account reach stays in settings until repaired.
pub(crate) fn account_instruction_reach(reach: &[String]) -> Result<&[String], String> {
    if let Some(r) = reach.iter().find(|r| r.starts_with('!')) {
        check_reach(std::slice::from_ref(r), false)?;
    }
    Ok(reach)
}

/// An invalid exclusion cannot narrow a selection. Freeze the accounts its
/// positive entries cover, or all accounts if there is no positive scope.
pub(super) fn frozen_instructions(lib: &LibrarySettings, account: &AccountInfo) -> Option<String> {
    let problem = |reach: &[String]| {
        let error = account_instruction_reach(reach).err()?;
        let mut includes = reach.iter().filter(|entry| check_reach(std::slice::from_ref(*entry), false).is_ok()).peekable();
        (includes.peek().is_none() || includes.any(|entry| reaches(std::slice::from_ref(entry), account))).then_some(error)
    };
    problem(&lib.no_instructions).map(|error| format!("The no-instructions reach needs repair. {error}")).or_else(|| {
        lib.instructions
            .iter()
            .filter(|(name, _)| laid_into_accounts(lib, name))
            .find_map(|(name, reach)| Some(format!("The reach for {name} needs repair. {}", problem(reach)?)))
    })
}

/// Collapse redundant includes in positive-only reaches. With exclusions,
/// keep narrower includes since they can restore reach.
pub(crate) fn tidy_reach(mut reach: Vec<String>) -> Result<Reach, String> {
    check_reach(&reach, true)?;
    if reach.iter().any(|r| r.starts_with('!')) {
        let mut seen = BTreeSet::new();
        reach.retain(|r| seen.insert(r.clone()));
        return Ok(reach);
    }
    if reach.iter().any(|r| r == ALL) {
        return Ok(vec![ALL.into()]);
    }
    let mut out: Reach = Vec::new();
    for r in &reach {
        let covered = r.split_once('/').is_some_and(|(p, _)| reach.iter().any(|x| x == p));
        if !covered && !out.contains(r) {
            out.push(r.clone());
        }
    }
    Ok(out)
}

/// One click in Placement: `scope` (`all`, a provider or an account) takes
/// instructions `name`, or none at all where that is absent, as its choice,
/// or gives it up and goes by the wider scopes again.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstructionsChoice {
    pub name: Option<String>,
    pub scope: String,
    pub chosen: bool,
}

/// Makes the choice, of those laid into accounts alone, and changes no other
/// scope. `scope` is taken from the others that would have it in the same
/// place: it is one instructions' at a time in one place, so where two
/// reaches meet on an account the closer one decides and never a tie. One
/// that runs in both places, as no instructions does, takes it from every
/// other. One that runs in a single place takes it from those of that place;
/// one for both keeps it for the other place (settings.rs
/// `LibrarySettings::at`), unless a file of that place has it there, which
/// leaves it none. An account is named beside `all` or its provider on
/// purpose here, unlike in a skill's reach: named, it beats another's
/// provider.
pub(crate) fn choose_instructions(lib: &mut LibrarySettings, choice: &InstructionsChoice) -> Result<(), String> {
    let InstructionsChoice { name, scope, chosen } = choice;
    check_reach(std::slice::from_ref(scope), false)?;
    if let Some(n) = name.as_ref().filter(|n| !laid_into_accounts(lib, n)) {
        return Err(format!("{n} is for some roles only now. Set its accounts under Additional instructions."));
    }
    let runs_on = name.as_ref().map_or(RunsOn::Both, |n| lib.runs_on.instructions_on(n));
    let others: Vec<(String, RunsOn)> = lib
        .instructions
        .iter()
        .filter(|(n, r)| Some(*n) != name.as_ref() && laid_into_accounts(lib, n) && account_instruction_reach(r).is_ok())
        .filter(|(_, r)| *chosen && r.contains(scope))
        .map(|(n, _)| (n.clone(), lib.runs_on.instructions_on(n)))
        .collect();
    let elsewhere = others.iter().any(|(_, on)| !on.meets(runs_on));
    let takes = |from: RunsOn| runs_on == RunsOn::Both || from == runs_on || from == RunsOn::Both && elsewhere;
    for (n, _) in others.iter().filter(|(_, on)| takes(*on)) {
        lib.instructions.entry(n.clone()).or_default().retain(|r| r != scope);
    }
    if name.is_some() && *chosen && takes(RunsOn::Both) && account_instruction_reach(&lib.no_instructions).is_ok() {
        lib.no_instructions.retain(|r| r != scope);
    }
    let own = match name {
        Some(n) => lib.instructions.entry(n.clone()).or_default(),
        None => &mut lib.no_instructions,
    };
    // One that needs repair gives nothing: a choice starts it over.
    if account_instruction_reach(own).is_err() {
        own.clear();
    }
    own.retain(|r| r != scope);
    if *chosen {
        own.push(scope.clone());
    }
    lib.instructions.retain(|_, r| !r.is_empty());
    Ok(())
}

/// Sets the whole reach of instructions given per session for some roles
/// (audience.rs): they go beside each other and beside an account's own file,
/// and take nothing from any. One laid into accounts is refused, as its
/// other scopes would be set along with the one meant.
pub(super) fn set_role_reach(lib: &mut LibrarySettings, name: &str, mut reach: Reach) -> Result<(), String> {
    if laid_into_accounts(lib, name) {
        return Err(format!("{name} is for every session now. Choose it in Placement, one scope at a time."));
    }
    check_reach(&reach, true)?;
    let mut seen = BTreeSet::new();
    reach.retain(|r| seen.insert(r.clone()));
    if reach.is_empty() {
        lib.instructions.remove(name);
    } else {
        lib.instructions.insert(name.to_string(), reach);
    }
    Ok(())
}

/// The instructions an account's own file gets, of those `have` says the
/// library has and that are laid into accounts (audience.rs
/// `laid_into_accounts`): the one whose reach takes it in most closely, or
/// none when that is `no_instructions`' (which wins a tie, as the safer
/// side). Two at one closeness only come of settings edited by hand: the
/// first by name wins.
pub(super) fn chosen<'a>(lib: &'a LibrarySettings, have: impl Fn(&str) -> bool, a: &AccountInfo) -> Result<Option<&'a str>, String> {
    if let Some(problem) = frozen_instructions(lib, a) {
        return Err(problem);
    }
    let mut best: Option<(u8, Option<&str>)> =
        closeness(account_instruction_reach(&lib.no_instructions).unwrap_or_default(), a).map(|c| (c, None));
    for (name, reach) in lib.instructions.iter().filter(|(n, _)| have(n) && laid_into_accounts(lib, n)) {
        if let Some(c) = account_instruction_reach(reach).ok().and_then(|reach| closeness(reach, a)) {
            if best.is_none_or(|(b, _)| c > b) {
                best = Some((c, Some(name.as_str())));
            }
        }
    }
    Ok(best.and_then(|(_, n)| n))
}

/// An answer belongs to the two names and the selector set shown. A
/// template or health refresh alone does not invalidate the question.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SelectorChoice {
    revision: String,
    move_shared: bool,
}

/// Only This PC sees the names of files and skills involved in the choice.
#[derive(serde::Serialize)]
pub(crate) struct SelectorReview {
    revision: String,
    from: Vec<String>,
    to: Vec<String>,
}

fn named_rules(s: &crate::settings::Settings, key: &str) -> Vec<String> {
    let mut rules = Vec::new();
    if s.agent_blocked_accounts.iter().any(|k| k == key) {
        rules.push("agent block".into());
    }
    let lib = &s.library;
    let mut note = |reach: &[String], name: &dyn Fn() -> String| {
        for entry in reach {
            if entry == key {
                rules.push(name());
            } else if entry.strip_prefix('!') == Some(key) {
                rules.push(format!("excluded from {}", name()));
            }
        }
    };
    note(&lib.no_instructions, &|| "no instructions".into());
    for (name, reach) in &lib.instructions {
        note(reach, &|| format!("instructions {name}"));
    }
    for (name, reach) in &lib.skills {
        note(reach, &|| format!("skill {name}"));
    }
    for folder in &lib.folders {
        for (name, reach) in &folder.skills {
            note(reach, &|| format!("skill {name} in {}", folder.path));
        }
    }
    rules
}

fn selector_revision(s: &crate::settings::Settings, from: &str, to: &str) -> Result<Option<String>, String> {
    use sha2::{Digest, Sha256};
    if named_rules(s, from).is_empty() && named_rules(s, to).is_empty() {
        return Ok(None);
    }
    let bytes = serde_json::to_vec(&(from, to, &s.agent_blocked_accounts, &s.library)).map_err(|e| e.to_string())?;
    Ok(Some(format!("{:x}", Sha256::digest(bytes))))
}

fn selector_keys(provider: Provider, name: &str, to: &str) -> Result<(String, String), String> {
    if crate::core_volume::root().is_some() {
        return Err("Shared account settings belong to This PC.".into());
    }
    crate::accounts::validate_name(name)?;
    crate::accounts::validate_name(to)?;
    Ok((format!("{}/{name}", provider.as_str()), format!("{}/{to}", provider.as_str())))
}

pub(crate) fn account_selectors(provider: Provider, name: String, to: String) -> Result<Option<SelectorReview>, String> {
    let (from, to) = selector_keys(provider, &name, &to)?;
    let s = crate::settings::get_checked()?;
    Ok(selector_revision(&s, &from, &to)?.map(|revision| SelectorReview {
        revision,
        from: named_rules(&s, &from),
        to: named_rules(&s, &to),
    }))
}

pub(crate) fn check_selector_choice(
    s: &crate::settings::Settings,
    from: &str,
    to: &str,
    choice: Option<&SelectorChoice>,
) -> Result<(), String> {
    if selector_revision(s, from, to)?.as_deref() != choice.map(|c| c.revision.as_str()) {
        return Err("Shared account settings changed. Check them on This PC.".into());
    }
    Ok(())
}

/// Called under the settings write lock, also for a native rename with
/// no question. A newly added selector needs its own decision.
pub(crate) fn apply_selector_choice(
    s: &mut crate::settings::Settings,
    from: &str,
    to: &str,
    choice: Option<&SelectorChoice>,
    carry: CarryAlong,
) -> Result<(), String> {
    check_selector_choice(s, from, to, choice)?;
    if choice.is_some_and(|c| c.move_shared) {
        if s.agent_blocked_accounts.iter().any(|k| k == to) {
            s.agent_blocked_accounts.retain(|k| k != from);
        } else {
            for k in s.agent_blocked_accounts.iter_mut().filter(|k| *k == from) {
                *k = to.to_owned();
            }
        }
        carry(&mut s.library);
    }
    Ok(())
}

/// A guest's folder already moved. Only the two shared selectors on
/// This PC follow it, never a native folder, parent or ledger entry.
pub(crate) fn move_account_selectors(provider: Provider, name: String, to: String, revision: String) -> Result<(), String> {
    let (from, to) = selector_keys(provider, &name, &to)?;
    let choice = SelectorChoice { revision, move_shared: true };
    let _guard = lock()?;
    crate::settings::update_checked(|s| apply_selector_choice(s, &from, &to, Some(&choice), &|lib| rename_account(lib, &from, Some(&to))))
}

/// An account renamed (`to`) or deleted (None), as `provider/name`: every
/// reach that named it follows. A folder's reach left empty stays, keeping
/// the skill from every account there, as it kept it from all but that one.
pub fn rename_account(lib: &mut LibrarySettings, from: &str, to: Option<&str>) {
    let folders = lib.folders.iter_mut().flat_map(|f| f.skills.values_mut());
    let reaches =
        lib.instructions.values_mut().chain(lib.skills.values_mut()).chain(std::iter::once(&mut lib.no_instructions)).chain(folders);
    for reach in reaches {
        let excluded = format!("!{from}");
        match to {
            Some(to) => {
                for r in reach {
                    if r == from {
                        *r = to.to_string();
                    } else if *r == excluded {
                        *r = format!("!{to}");
                    }
                }
            }
            None => reach.retain(|r| r != from && *r != excluded),
        }
    }
    lib.instructions.retain(|_, reach| !reach.is_empty());
    lib.skills.retain(|_, reach| !reach.is_empty());
}

/// What a rename of an account changes in the settings, for accounts.rs to
/// make in the same write as its own: the reaches (`rename_account`).
pub(crate) type CarryAlong<'a> = &'a dyn Fn(&mut LibrarySettings);

/// The account `provider/name` at `from` renamed `to`, under the library's
/// lock from before its folder moves (`move_folder`, which gives the new
/// folder) to after the settings are written (`settings`, given what the
/// library changes in them): a pass in between would take the copies at the
/// new path for someone else's and forget what it knew of the old one. The
/// ledger's notes under the folder follow it. Settings that will not write
/// put everything back as it was. With no lock, nothing is done.
pub(crate) fn rename_account_held(
    provider: Provider,
    from: &Path,
    name: &str,
    to: &str,
    move_folder: impl FnOnce() -> Result<PathBuf, String>,
    settings: impl FnOnce(CarryAlong) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let _guard = lock_or("The account was not renamed")?;
    carry_rename(&Dirs::current(), provider, from, name, to, move_folder, settings)
}

fn carry_rename(
    dirs: &Dirs,
    provider: Provider,
    from: &Path,
    name: &str,
    to: &str,
    move_folder: impl FnOnce() -> Result<PathBuf, String>,
    settings: impl FnOnce(CarryAlong) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let (before, mut ledger) = ledger_as_it_is(dirs)?;
    // Before the folder moves: said then, nothing has to be moved back.
    index_reads(dirs)?;
    let dest = move_folder()?;
    let moves = [(from.to_path_buf(), dest.clone())];
    for (a, b) in &moves {
        ledger.moved(a, b);
    }
    let (old_key, new_key) = (format!("{}/{name}", provider.as_str()), format!("{}/{to}", provider.as_str()));
    let carry = |lib: &mut LibrarySettings| rename_account(lib, &old_key, Some(&new_key));
    let mut hooks = None;
    let saved = ledger.save(dirs).and_then(|()| {
        hooks = follow_account(dirs, provider, name, Some(to))?;
        settings(&carry)
    });
    match saved {
        Ok(()) => Ok(dest),
        Err(e) => Err(match put_back(dirs, before.as_deref(), &moves).and(hooks.map_or(Ok(()), |hooks| hooks.put_back())) {
            Ok(()) => e,
            Err(left) => format!("{e}. Not all of it could be put back: {left}"),
        }),
    }
}

/// A rename undone: each folder moved back, the account's last (it is what
/// the chats on the old name point at), then the ledger as it was, or —
/// where a folder would not move back — as it was with that folder's notes
/// where the folder now is, so that the ledger and the disk agree. What would
/// not, said.
fn put_back(dirs: &Dirs, before: Option<&[u8]>, moves: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let mut stuck = Vec::new();
    let mut said = Vec::new();
    for (a, b) in moves.iter().rev() {
        if let Err(e) = rename_back(b, a) {
            said.push(format!("{} is still there, not at {}: {e}", b.display(), a.display()));
            stuck.push((a, b));
        }
    }
    let restored = match before {
        Some(bytes) if stuck.is_empty() => Ledger::store(dirs, bytes).map_err(|e| e.to_string()),
        None if stuck.is_empty() => Ledger::forget(dirs).map_err(|e| e.to_string()),
        _ => {
            let mut ledger: Ledger = before.and_then(|b| Ledger::parse(b).ok()).unwrap_or_default();
            for (a, b) in &stuck {
                ledger.moved(a, b);
            }
            ledger.save(dirs)
        }
    };
    if let Err(e) = restored {
        said.push(format!("{} holds the notes under the new name: {e}", dirs.ledger().display()));
    }
    for line in &said {
        crate::log::warn("library", &format!("undoing an account's rename: {line}"));
    }
    if said.is_empty() {
        Ok(())
    } else {
        Err(said.join("; "))
    }
}

// A folder a test makes refuse to move back.
#[cfg(test)]
thread_local! {
    static STUCK: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn rename_back(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if STUCK.with(|s| s.borrow().as_deref() == Some(from)) {
        return Err(std::io::Error::other("held for the test"));
    }
    std::fs::rename(from, to)
}

/// The ledger's bytes (None: there is none yet) and what they say, for a
/// rename or a deletion to change and save.
fn ledger_as_it_is(dirs: &Dirs) -> Result<(Option<Vec<u8>>, Ledger), String> {
    Ledger::read(dirs)
}

/// The account `provider/name` at `dir` deleted (`remove`), under the
/// library's lock: its reaches go with it, in
/// `settings`, then the ledger's notes under its folder. Each step can be
/// done again: a deletion that failed partway is finished by the next, the
/// folder gone already. Its folder copies outside it are a pass's to take
/// out, as copies no longer wanted.
pub(crate) fn delete_account_held(
    provider: Provider,
    dir: &Path,
    name: &str,
    remove: impl FnOnce() -> Result<(), String>,
    settings: impl FnOnce(CarryAlong) -> Result<(), String>,
) -> Result<(), String> {
    let _guard = lock_or("The account was not deleted")?;
    carry_delete(&Dirs::current(), provider, dir, name, remove, settings)
}

fn carry_delete(
    dirs: &Dirs,
    provider: Provider,
    dir: &Path,
    name: &str,
    remove: impl FnOnce() -> Result<(), String>,
    settings: impl FnOnce(CarryAlong) -> Result<(), String>,
) -> Result<(), String> {
    let (_, mut ledger) = ledger_as_it_is(dirs)?;
    // Unreadable, it would leave the next account of this name the ticks.
    index_reads(dirs)?;
    remove()?;
    let key = format!("{}/{name}", provider.as_str());
    settings(&|lib| rename_account(lib, &key, None))?;
    follow_account(dirs, provider, name, None)?;
    if ledger.dropped(dir) {
        ledger.save(dirs)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reach_widens_by_the_accounts_it_takes_in_and_not_by_its_entries() {
        let widens = |old: &[&str], new: &[&str]| !moves(&reach(old), &reach(new), &[]).0.is_empty();
        for (old, new) in [
            (&["claude"][..], &["claude/work"][..]),
            (&["all"], &["claude", "codex/home"]),
            (&["claude"], &["claude", "!claude/work"]),
            (&["claude", "claude/work"], &["claude"]),
            (&["all", "!claude"], &["codex"]),
            (&["claude/work"], &[]),
            (&[], &["!claude"]),
        ] {
            assert!(!widens(old, new), "{old:?} to {new:?} gives nobody more");
        }
        for (old, new) in [
            (&[][..], &["claude/work"][..]),
            (&["claude/work"], &["claude"]),
            (&["claude/work"], &["claude/home"]),
            // Gives one and takes the other.
            (&["claude/work", "claude/home"], &["claude/work", "codex/home"]),
            // An entry less, and an account more.
            (&["claude", "!claude/work"], &["claude"]),
            (&["all", "!codex"], &["all"]),
            // An account named takes itself out of its provider's exclusion.
            (&["all", "!claude"], &["all", "!claude", "claude/work"]),
            // The accounts there are now are the same: a provider Luna learns
            // later is not.
            (&["claude", "codex"], &["all"]),
        ] {
            assert!(widens(old, new), "{old:?} to {new:?} gives somebody more");
        }
        let there = [stand_in(Provider::Claude, "home"), stand_in(Provider::Claude, "work"), stand_in(Provider::Codex, "main")];
        let moves = |old: &[&str], new: &[&str]| moves(&reach(old), &reach(new), &there);
        let account = |name: &str| Who::Account(name.into());
        let others = Who::Others(Provider::Claude);
        assert_eq!(moves(&["claude/work"], &["claude"]).0, [account("claude/home"), others.clone()]);
        assert_eq!(
            moves(&["claude", "!claude/work"], &["codex/main", "claude/work"]),
            (vec![account("claude/work"), account("codex/main")], vec![account("claude/home"), others])
        );
        assert_eq!(moves(&["claude", "codex"], &["all"]).0, [Who::Later]);
    }

    #[test]
    fn a_reach_takes_in_all_a_provider_or_one_account() {
        let f = Fixture::new("reach");
        f.skill("review", "v1");
        f.instructions("main", "Be brief.\n");
        let lib = LibrarySettings {
            instructions: first(reach(&["codex"])),
            skills: BTreeMap::from([("review".into(), reach(&["claude/work"]))]),
            ..Default::default()
        };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        assert!(!f.account(0).join("CLAUDE.md").exists());
        assert!(f.account(1).join("AGENTS.md").is_file());
        assert!(f.account(0).join("skills/review/SKILL.md").is_file());
        assert!(!f.account(1).join("skills/review").exists());

        // Narrowed: the account no longer meant goes, as for a skill unticked.
        let lib = LibrarySettings { skills: BTreeMap::from([("review".into(), reach(&["codex/home"]))]), ..lib };
        f.run(&lib, &mut ledger, true);
        assert!(!f.account(0).join("skills/review").exists());
        assert!(f.account(1).join("skills/review/SKILL.md").is_file());

        assert_eq!(tidy_reach(reach(&["claude/work", "all"])).unwrap(), all());
        assert_eq!(tidy_reach(reach(&["claude/work", "codex/home", "claude", "codex/home"])).unwrap(), reach(&["codex/home", "claude"]));
        assert!(tidy_reach(reach(&["gemini"])).is_err());
        assert!(tidy_reach(reach(&["claude/"])).is_err());
    }

    #[test]
    fn exclusions_keep_skills_from_matching_accounts_and_keep_broad_defaults() {
        let mut f = Fixture::new("reach-exclusions");
        f.skill("review", "Review it.");
        let lib = LibrarySettings {
            skills: BTreeMap::from([("review".into(), tidy_reach(reach(&["all", "!claude/home"])).unwrap())]),
            ..Default::default()
        };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        assert!(f.account(0).join("skills/review/SKILL.md").is_file());
        assert!(f.account(1).join("skills/review/SKILL.md").is_file());
        assert!(!f.account(2).join("skills/review").exists());
        let path = f.base.join("accounts/anthropic/new");
        std::fs::create_dir_all(&path).unwrap();
        f.accounts.push(AccountInfo { provider: Provider::Claude, name: "new".into(), path: path.to_string_lossy().into_owned() });
        f.run(&lib, &mut ledger, true);
        assert!(path.join("skills/review/SKILL.md").is_file());
    }

    #[test]
    fn the_closest_selector_wins_with_exclusions_winning_ties() {
        let f = Fixture::new("reach-ties");
        let a = &f.accounts[2];
        for r in [
            &["all", "claude", "!claude/home"][..],
            &["claude/home", "!claude/home"],
            &["!claude/home", "claude/home"],
            &["claude", "!claude"],
        ] {
            assert_eq!(closeness(&reach(r), a), None, "{r:?}");
        }
        let override_reach = reach(&["all", "!claude", "claude/home"]);
        assert_eq!(tidy_reach(override_reach.clone()).unwrap(), override_reach);
        assert_eq!(closeness(&override_reach, &f.accounts[0]), None);
        assert_eq!(closeness(&override_reach, &f.accounts[1]), Some(0));
        assert_eq!(closeness(&override_reach, a), Some(2));
        for r in ["!all", "!!claude", "!unknown/home", "!claude/", "!claude/home/extra"] {
            assert!(check_reach(&reach(&[r]), true).is_err(), "{r}");
        }
    }

    #[test]
    fn account_instruction_reaches_refuse_exclusions() {
        let except_home = reach(&["all", "!claude/home"]);
        let mut lib = LibrarySettings::default();
        for name in [Some("main".to_owned()), None] {
            let choice = InstructionsChoice { name, scope: "!claude/home".into(), chosen: true };
            assert!(choose_instructions(&mut lib, &choice).unwrap_err().contains("Only skills and instructions for some roles"));
        }
        lib.audience.instructions.insert("main".into(), Audience::CHATS);
        assert!(set_role_reach(&mut lib, "main", except_home).is_ok());
        let role = r#"{"instructions":{"main":["all","!claude"]},"audience":{"roles":{"instructions":{"main":["chat"]}}}}"#;
        assert_eq!(serde_json::from_str::<LibrarySettings>(role).unwrap().instructions["main"], reach(&["all", "!claude"]));
    }

    #[test]
    fn selector_destination_alone_requires_consent() {
        let mut s = crate::settings::Settings::default();
        let (old, new) = ("codex/work", "codex/office");
        s.agent_blocked_accounts.push(new.into());
        assert!(selector_revision(&s, old, new).unwrap().is_some());
        s.agent_blocked_accounts.clear();
        s.library.no_instructions = reach(&[new]);
        assert!(selector_revision(&s, old, new).unwrap().is_some());
    }

    #[test]
    fn selector_choice_is_bound_to_both_names_and_the_current_rules() {
        let mut s = crate::settings::Settings::default();
        let (old, new) = ("codex/work", "codex/office");
        let carry = |lib: &mut LibrarySettings| rename_account(lib, old, Some(new));
        s.agent_blocked_accounts.push("claude/work".into());
        s.library.no_instructions = reach(&["codex"]);
        assert!(selector_revision(&s, old, new).unwrap().is_none());
        s.library.skills.insert("review".into(), reach(&["all", "!codex/work"]));
        let mut choice = SelectorChoice { revision: selector_revision(&s, old, new).unwrap().unwrap(), move_shared: true };
        assert!(apply_selector_choice(&mut s, old, new, None, &carry).is_err());
        assert!(apply_selector_choice(&mut s, old, "codex/other", Some(&choice), &carry).is_err());
        s.agent_blocked_accounts.push(old.into());
        assert!(apply_selector_choice(&mut s, old, new, Some(&choice), &carry).is_err());
        choice.revision = selector_revision(&s, old, new).unwrap().unwrap();
        choice.move_shared = false;
        apply_selector_choice(&mut s, old, new, Some(&choice), &carry).unwrap();
        assert_eq!(s.agent_blocked_accounts, ["claude/work", old]);
        assert_eq!(s.library.skills["review"], ["all", "!codex/work"]);
        choice.move_shared = true;
        apply_selector_choice(&mut s, old, new, Some(&choice), &carry).unwrap();
        assert_eq!(s.agent_blocked_accounts, ["claude/work", new]);
        assert_eq!(s.library.skills["review"], ["all", "!codex/office"]);
        assert!(apply_selector_choice(&mut s, old, new, Some(&choice), &carry).is_err());
    }

    #[test]
    fn a_renamed_account_keeps_its_reach_and_a_deleted_one_leaves_it() {
        let mut lib = LibrarySettings {
            instructions: BTreeMap::from([("main".into(), reach(&["claude/work", "codex"])), ("work".into(), reach(&["claude/work"]))]),
            no_instructions: reach(&["claude/work"]),
            skills: BTreeMap::from([("review".into(), vec!["claude/work".into()]), ("notes".into(), reach(&["all", "!claude/work"]))]),
            ..Default::default()
        };
        rename_account(&mut lib, "claude/work", Some("claude/office"));
        assert_eq!(lib.instructions["main"], reach(&["claude/office", "codex"]));
        assert_eq!(lib.instructions["work"], reach(&["claude/office"]));
        assert_eq!(lib.no_instructions, reach(&["claude/office"]));
        assert_eq!(lib.skills["review"], vec!["claude/office".to_string()]);
        assert_eq!(lib.skills["notes"], reach(&["all", "!claude/office"]));
        rename_account(&mut lib, "claude/office", None);
        assert_eq!(lib.instructions["main"], reach(&["codex"]));
        assert!(!lib.instructions.contains_key("work"), "instructions that go nowhere any more are dropped");
        assert!(lib.no_instructions.is_empty());
        assert!(!lib.skills.contains_key("review"), "a skill that goes nowhere any more is dropped");
        assert_eq!(lib.skills["notes"], all());
    }

    #[test]
    fn an_account_gets_the_instructions_that_name_it_most_closely() {
        let f = Fixture::new("closest");
        f.instructions("main", "For everyone.\n");
        f.instructions("claude", "For Claude Code.\n");
        f.instructions("work", "For work.\n");
        let mut lib = LibrarySettings {
            instructions: BTreeMap::from([
                ("main".into(), all()),
                ("claude".into(), reach(&["claude"])),
                ("work".into(), reach(&["claude/work"])),
            ]),
            ..Default::default()
        };
        let mut ledger = Ledger::default();
        let p = f.run(&lib, &mut ledger, true);
        assert_eq!(f.read(0, "CLAUDE.md"), "For work.\n", "named beats a provider and all");
        assert_eq!(f.read(2, "CLAUDE.md"), "For Claude Code.\n", "a provider beats all");
        assert_eq!(f.read(1, "AGENTS.md"), "For everyone.\n");
        assert_eq!(p.places.iter().filter(|x| x.instructions.is_some()).count(), 3, "one instructions file per account");

        // Named as getting none: Luna's copy goes, though `all` takes it in.
        lib.no_instructions = reach(&["claude/home"]);
        f.run(&lib, &mut ledger, true);
        assert!(!f.account(2).join("CLAUDE.md").exists());

        // Instructions not in the library compete for nothing: the next
        // closest has the account.
        std::fs::remove_file(f.dirs.instructions_file("work")).unwrap();
        f.run(&lib, &mut ledger, true);
        assert_eq!(f.read(0, "CLAUDE.md"), "For Claude Code.\n");

        // Two at one closeness (settings edited by hand): none wins over
        // instructions, the first by name over the rest.
        lib.instructions.insert("alpha".into(), reach(&["claude/home"]));
        lib.instructions.insert("beta".into(), reach(&["codex/home"]));
        lib.instructions.insert("gamma".into(), reach(&["codex/home"]));
        let have = |_: &str| true;
        assert_eq!(chosen(&lib, have, &f.accounts[2]).unwrap(), None);
        assert_eq!(chosen(&lib, have, &f.accounts[1]).unwrap(), Some("beta"));
    }

    #[test]
    fn a_scope_s_choice_is_taken_from_the_others() {
        let mut lib = LibrarySettings { instructions: first(reach(&["all", "codex/home"])), ..Default::default() };
        choose(&mut lib, Some("work"), "claude/work");
        assert_eq!(lib.instructions["main"], reach(&["all", "codex/home"]), "other entries stay");
        assert_eq!(lib.instructions["work"], reach(&["claude/work"]));

        // A provider and an account of it are two entries: both stand.
        choose(&mut lib, Some("cli"), "claude");
        assert_eq!(lib.instructions["work"], reach(&["claude/work"]));

        // Main named for the work account: work loses it, and goes nowhere.
        choose(&mut lib, Some("main"), "claude/work");
        choose(&mut lib, Some("main"), "claude/work");
        assert_eq!(lib.instructions["main"], reach(&["all", "codex/home", "claude/work"]), "kept beside all, once");
        assert!(!lib.instructions.contains_key("work"));

        // None for an account takes it from instructions, and back.
        choose(&mut lib, None, "codex/home");
        assert_eq!(lib.instructions["main"], reach(&["all", "claude/work"]));
        choose(&mut lib, Some("cli"), "codex/home");
        assert!(lib.no_instructions.is_empty());

        // `all` is one instructions' at a time.
        choose(&mut lib, Some("cli"), "all");
        assert_eq!(lib.instructions["main"], reach(&["claude/work"]));
        assert_eq!(lib.instructions["cli"], reach(&["claude", "codex/home", "all"]));
        for scope in ["claude", "codex/home", "all"] {
            inherit(&mut lib, Some("cli"), scope);
        }
        assert!(!lib.instructions.contains_key("cli"));

        // A reach that needs repair starts over with the choice.
        lib.instructions.insert("main".into(), reach(&["all", "!claude"]));
        choose(&mut lib, Some("main"), "codex");
        assert_eq!(lib.instructions["main"], reach(&["codex"]));
        let choice = |name: &str, scope: &str| InstructionsChoice { name: Some(name.into()), scope: scope.into(), chosen: true };
        assert!(choose_instructions(&mut lib, &choice("main", "!claude")).is_err());
        // Each kind has its own way in: neither sets the other's.
        lib.audience.instructions.insert("lead".into(), Audience::of(&[Role::Lead]));
        assert!(choose_instructions(&mut lib, &choice("lead", "all")).unwrap_err().contains("some roles only"));
        assert!(set_role_reach(&mut lib, "main", all()).unwrap_err().contains("one scope at a time"));
        assert_eq!(lib.instructions, BTreeMap::from([("main".into(), reach(&["codex"]))]));
    }

    /// A library laid out on a Claude Code and a Codex account with all a
    /// rename has to carry: instructions in the account's own file, a copy
    /// changed there since the last pass, one about to be no longer wanted
    /// (`old`), a skill named for the accounts, and a folder's skill waiting
    /// for the Codex account's sessions there. The ledger saved.
    fn laid_for_a_rename(f: &Fixture) -> LibrarySettings {
        for s in ["review", "old", "notes"] {
            f.skill(s, "v1");
        }
        f.instructions("main", "Be brief.\n");
        let repo = f.base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let lib = LibrarySettings {
            instructions: first(all()),
            skills: BTreeMap::from([("review".into(), reach(&["claude/work", "codex/home"])), ("old".into(), all())]),
            folders: vec![LibraryFolder { path: repo.to_string_lossy().into_owned(), skills: skills(&["notes"]), slug: "repo".into() }],
            ..Default::default()
        };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        for i in [0, 1] {
            std::fs::write(f.account(i).join("skills/review/SKILL.md"), "mine\n").unwrap();
        }
        std::fs::create_dir_all(&f.dirs.data).unwrap();
        ledger.save(&f.dirs).unwrap();
        lib
    }

    /// Account `i` renamed `to` as accounts.rs renames one, its settings
    /// written as `write` says.
    fn rename(f: &mut Fixture, i: usize, to: &str, lib: &mut LibrarySettings, write: Result<(), String>) -> Result<PathBuf, String> {
        let a = f.accounts[i].clone();
        let from = PathBuf::from(&a.path);
        let dest = from.with_file_name(to);
        let moved = carry_rename(
            &f.dirs,
            a.provider,
            &from,
            &a.name,
            to,
            || std::fs::rename(&from, &dest).map(|()| dest.clone()).map_err(|e| e.to_string()),
            |carry| write.map(|()| carry(lib)),
        );
        if moved.is_ok() {
            f.accounts[i] = AccountInfo { provider: a.provider, name: to.into(), path: dest.to_string_lossy().into_owned() };
        }
        moved
    }

    /// An account renamed before 0.20's first pass, on the ledger 0.19
    /// left: the rename reads it as every reader does, so a copy 0.19 kept
    /// in place as changed there stays the person's under the new name,
    /// never adopted even holding the library's bytes, and its blobs go.
    #[test]
    fn a_rename_on_0_19_s_ledger_keeps_its_kept_copies_the_persons() {
        let mut f = Fixture::new("rename-0-19");
        f.skill("review", "v1");
        let kept = f.account(2).join("skills").join("review");
        write_at(&kept, false, &read_dir_files(&f.dirs.skills().join("review")).unwrap()).unwrap();
        write_file(&f.dirs.old_blobs().join("00ab"), b"what 0.19 wrote").unwrap();
        let state = serde_json::json!({ "written": {}, "kept": { kept.to_string_lossy(): { "SKILL.md": "00" } } });
        write_file(&f.dirs.ledger(), state.to_string().as_bytes()).unwrap();
        let mut lib = LibrarySettings::default();

        rename(&mut f, 2, "house", &mut lib, Ok(())).unwrap();
        let moved = f.account(2).join("skills").join("review");
        let mut ledger = Ledger::load(&f.dirs);
        assert!(ledger.disowned.contains(&*moved.to_string_lossy()), "{:?}", ledger.disowned);
        assert!(std::fs::symlink_metadata(f.dirs.old_blobs()).is_err(), "0.19's blobs gone at that save");
        let every = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        assert_eq!(Fixture::status(&f.run(&every, &mut ledger, true), &moved), Status::Taken);
        f.run(&LibrarySettings::default(), &mut ledger, true);
        assert!(moved.join(SKILL_FILE).is_file(), "not Luna's to take out");
    }

    /// After a rename the next pass finds every copy as it left it: one
    /// changed there still Luna's to write over rather than someone else's,
    /// one no longer wanted still Luna's to take out, its instructions still
    /// Luna's, and the Codex account's folder copy in its plugin.
    #[test]
    fn a_renamed_account_keeps_all_the_library_knew_of_it() {
        let mut f = Fixture::new("rename-carry");
        let mut lib = laid_for_a_rename(&f);
        rename(&mut f, 0, "office", &mut lib, Ok(())).unwrap();
        rename(&mut f, 1, "house", &mut lib, Ok(())).unwrap();
        assert_eq!(lib.skills["review"], reach(&["claude/office", "codex/house"]));

        let mut ledger = Ledger::load(&f.dirs);
        lib.skills.remove("old");
        let p = f.run(&lib, &mut ledger, true);
        for i in [0, 1] {
            let account = f.account(i);
            assert_eq!(Fixture::status(&p, &account.join("skills").join("review")), Status::Current, "account {i}");
            assert!(f.read(i, "skills/review/SKILL.md").contains("v1"), "account {i}: written over as Luna's");
            assert!(!account.join("skills").join("old").exists(), "account {i}: taken out as Luna's");
            let file = account.join(instructions_name(f.accounts[i].provider));
            assert_eq!(Fixture::status(&p, &file), Status::Current, "account {i}");
            assert_eq!(std::fs::read(&file).unwrap(), b"Be brief.\n", "account {i}");
        }
        let plugin = codex_plugin_dir(&f.accounts[1], "repo").join("skills").join("notes");
        assert_eq!(Fixture::status(&p, &plugin), Status::Current);
    }

    /// Only the case of the name changes: the ledger's keys take the new
    /// spelling all the same.
    #[test]
    fn a_change_of_case_alone_is_carried_along_too() {
        let mut f = Fixture::new("rename-case");
        let mut lib = laid_for_a_rename(&f);
        rename(&mut f, 0, "Work", &mut lib, Ok(())).unwrap();
        rename(&mut f, 1, "Home", &mut lib, Ok(())).unwrap();
        let mut ledger = Ledger::load(&f.dirs);
        for i in [0, 1] {
            let dest = f.account(i).join(instructions_name(f.accounts[i].provider)).to_string_lossy().into_owned();
            assert!(ledger.written.contains_key(&dest), "{dest} under its new spelling");
        }
        let p = f.run(&lib, &mut ledger, true);
        assert_eq!(Fixture::status(&p, &f.account(0).join("skills").join("review")), Status::Current);
        assert!(f.read(0, "skills/review/SKILL.md").contains("v1"), "written over as Luna's");
    }

    /// Settings that will not write after the folder moved: the account's
    /// folder and the ledger are both back as they were.
    #[test]
    fn a_rename_whose_settings_will_not_write_puts_everything_back() {
        let mut f = Fixture::new("rename-back");
        let mut lib = laid_for_a_rename(&f);
        let ledger = std::fs::read(f.dirs.ledger()).unwrap();
        let settings = serde_json::to_string(&lib).unwrap();
        let account = f.account(0);
        let why = rename(&mut f, 0, "office", &mut lib, Err("disk full".into())).unwrap_err();
        assert_eq!(why, "disk full");
        assert!(account.join("CLAUDE.md").is_file(), "the account's folder is back");
        assert!(!account.with_file_name("office").exists());
        assert_eq!(std::fs::read(f.dirs.ledger()).unwrap(), ledger, "the ledger as it was");
        assert_eq!(serde_json::to_string(&lib).unwrap(), settings);
    }

    /// A folder that will not move back: the error says where it is, and the
    /// ledger has its notes there, the rest as they were.
    #[test]
    fn a_rename_that_cannot_be_undone_says_where_things_are() {
        let mut f = Fixture::new("rename-stuck");
        let mut lib = laid_for_a_rename(&f);
        let account = f.account(0);
        let office = account.with_file_name("office");
        STUCK.with(|s| *s.borrow_mut() = Some(office.clone()));
        let why = rename(&mut f, 0, "office", &mut lib, Err("disk full".into())).unwrap_err();
        STUCK.with(|s| *s.borrow_mut() = None);
        assert!(why.starts_with("disk full. Not all of it could be put back"), "{why}");
        assert!(why.contains(&*office.to_string_lossy()), "{why}");
        assert!(office.join("CLAUDE.md").is_file() && !account.exists());
        let ledger = Ledger::load(&f.dirs);
        assert!(ledger.written.keys().any(|k| Path::new(k) == office.join("CLAUDE.md")), "the notes where the folder is");
        assert!(ledger.written.keys().all(|k| !within(Path::new(k), &account)));
    }

    /// A ledger that will not save after the folder is gone: the settings are
    /// clean already, and deleting again, the folder gone, finishes the rest.
    #[test]
    fn a_deletion_that_failed_partway_is_finished_by_the_next() {
        let f = Fixture::new("delete-again");
        let mut lib = laid_for_a_rename(&f);
        let dir = f.account(0);
        let remove = || match dir.exists() {
            true => std::fs::remove_dir_all(&dir).map_err(|e| e.to_string()),
            false => Ok(()),
        };
        SAVE_FAILS.with(|s| s.set(true));
        let failed = carry_delete(&f.dirs, Provider::Claude, &dir, "work", remove, |carry| {
            carry(&mut lib);
            Ok(())
        });
        SAVE_FAILS.with(|s| s.set(false));
        assert!(failed.is_err() && !dir.exists());
        assert_eq!(lib.skills["review"], reach(&["codex/home"]), "the settings are clean all the same");
        assert!(Ledger::load(&f.dirs).written.keys().any(|k| within(Path::new(k), &dir)));
        carry_delete(&f.dirs, Provider::Claude, &dir, "work", remove, |carry| {
            carry(&mut lib);
            Ok(())
        })
        .unwrap();
        assert!(Ledger::load(&f.dirs).written.keys().all(|k| !within(Path::new(k), &dir)));
    }

    /// A ledger that will not parse refuses the rename before anything moves,
    /// rather than be saved empty.
    #[test]
    fn a_rename_over_a_ledger_that_will_not_read_moves_nothing() {
        let mut f = Fixture::new("rename-bad-ledger");
        let mut lib = laid_for_a_rename(&f);
        std::fs::write(f.dirs.ledger(), "{ half").unwrap();
        std::fs::remove_file(f.dirs.kept_ledger()).unwrap();
        let account = f.account(0);
        assert!(rename(&mut f, 0, "office", &mut lib, Ok(())).is_err());
        assert!(account.join("CLAUDE.md").is_file());
        assert_eq!(std::fs::read_to_string(f.dirs.ledger()).unwrap(), "{ half");
    }

    /// A deleted account's notes go with it; another
    /// account's stay.
    #[test]
    fn a_deleted_account_takes_what_the_library_knew_of_it_along() {
        let f = Fixture::new("delete-carry");
        let mut lib = laid_for_a_rename(&f);
        let dir = f.account(0);
        carry_delete(
            &f.dirs,
            Provider::Claude,
            &dir,
            "work",
            || std::fs::remove_dir_all(&dir).map_err(|e| e.to_string()),
            |carry| {
                carry(&mut lib);
                Ok(())
            },
        )
        .unwrap();
        let ledger = Ledger::load(&f.dirs);
        let mut notes = ledger.written.keys();
        assert!(notes.all(|k| !within(Path::new(k), &dir)));
        assert!(ledger.written.keys().any(|k| within(Path::new(k), &f.account(1))), "another account's stay");
        assert_eq!(lib.skills["review"], reach(&["codex/home"]));
    }
}
