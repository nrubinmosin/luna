//! The decisions shown in Placement, using the core's closest-scope rules.

use super::{ALL, AccountRef, Folder, Overview, RunPlace, RunsOn};
use crate::panels::Provider;

/// Sort by the full chain of listed folders, with each parent before any of
/// its descendants. The core supplies the chain using its own path rules.
pub(super) fn folder_order(folders: &[Folder]) -> Vec<&Folder> {
    let mut ordered: Vec<_> = folders.iter().collect();
    ordered
        .sort_by(|a, b| a.parents.iter().rev().chain(std::iter::once(&a.path)).cmp(b.parents.iter().rev().chain(std::iter::once(&b.path))));
    ordered
}

pub(super) fn folder_summary_text(folder: &Folder) -> String {
    let caption = "Skill settings cover everything inside, including new repositories. Worktrees follow their project.";
    if folder.repositories.is_empty() {
        return caption.into();
    }
    let names = folder.repositories.join(", ");
    if folder.more_repositories == 0 {
        format!("{caption} Repositories: {names}")
    } else {
        format!("{caption} Repositories: {names}, +{}", folder.more_repositories)
    }
}

pub(super) fn folder_overrides<'a>(folder: &Folder, folders: &'a [Folder]) -> Vec<&'a str> {
    folder_order(folders)
        .into_iter()
        .filter(|f| !f.skills.is_empty() && f.parents.contains(&folder.path))
        .map(|f| f.path.as_str())
        .collect()
}

#[cfg(test)]
#[test]
fn folder_scope_orders_listed_ancestors_and_accepts_an_older_overview() {
    let folders: Vec<Folder> = serde_json::from_value(serde_json::json!([
        { "path": "/work/app/tools", "parents": ["/work/app", "/work"], "found": true, "skills": {"review": []} },
        { "path": "/alpha", "found": true },
        { "path": "/work/app", "parents": ["/work"], "found": true },
        { "path": "/work", "found": true, "repositories": ["app", "landing"], "moreRepositories": 2 }
    ]))
    .unwrap();
    let ordered = folder_order(&folders);
    assert_eq!(ordered.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["/alpha", "/work", "/work/app", "/work/app/tools"]);
    assert!(ordered[2].scope_parent.is_none());
    assert!(folder_summary_text(ordered[2]).contains("including new repositories. Worktrees follow their project."));
    assert!(folder_summary_text(ordered[1]).ends_with("Repositories: app, landing, +2"));
    assert_eq!(folder_overrides(ordered[1], &folders), ["/work/app/tools"]);
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Scope {
    #[default]
    All,
    Provider(Provider),
    Account(AccountRef),
}

impl Scope {
    pub fn all(o: &Overview) -> Vec<Self> {
        let mut scopes = vec![Self::All];
        for provider in Provider::ALL {
            scopes.push(Self::Provider(provider));
            scopes.extend(o.accounts.iter().filter(|a| a.provider == provider).cloned().map(Self::Account));
        }
        scopes
    }

    pub fn key(&self) -> String {
        match self {
            Self::All => ALL.into(),
            Self::Provider(p) => p.key().into(),
            Self::Account(a) => a.key(),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::All => "All accounts".into(),
            Self::Provider(p) => format!("All {}", p.label()),
            Self::Account(a) => a.key(),
        }
    }

    pub fn parent(&self) -> Option<Self> {
        match self {
            Self::All => None,
            Self::Provider(_) => Some(Self::All),
            Self::Account(a) => Some(Self::Provider(a.provider)),
        }
    }

    pub fn ancestors(&self) -> impl Iterator<Item = Self> {
        std::iter::successors(Some(self.clone()), Self::parent)
    }

    pub fn contains(&self, account: &AccountRef) -> bool {
        match self {
            Self::All => true,
            Self::Provider(p) => *p == account.provider,
            Self::Account(a) => a == account,
        }
    }
}

pub(super) fn reach_at(reach: &[String], scope: &Scope) -> Option<bool> {
    let key = scope.key();
    if scope != &Scope::All && super::excluded(reach, &key) {
        return Some(false);
    }
    reach.contains(&key).then_some(true)
}

pub(super) fn reach_from(reach: &[String], scope: &Scope) -> Option<(Scope, bool)> {
    scope.ancestors().find_map(|s| Some((s.clone(), reach_at(reach, &s)?)))
}

pub(super) fn positive_accounts(reach: &[String], o: &Overview) -> Vec<String> {
    o.accounts.iter().filter(|a| super::how(reach, a).is_some()).map(AccountRef::key).collect()
}

pub(super) fn folder_ticks<'a>(reach: &'a [String], o: &Overview) -> std::borrow::Cow<'a, [String]> {
    if reach.iter().any(|selector| selector.starts_with('!')) {
        std::borrow::Cow::Owned(positive_accounts(reach, o))
    } else {
        std::borrow::Cow::Borrowed(reach)
    }
}

pub(super) fn change_reach(reach: &[String], scope: &Scope, decision: Option<bool>) -> Vec<String> {
    let key = scope.key();
    let mut next: Vec<_> = reach.iter().filter(|r| **r != key && r.strip_prefix('!') != Some(key.as_str())).cloned().collect();
    match decision {
        Some(true) => next.push(key),
        Some(false) if scope != &Scope::All => next.push(format!("!{key}")),
        _ => {}
    }
    next
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AccountFile {
    File(String),
    None,
}

impl AccountFile {
    pub fn label(&self) -> &str {
        match self {
            Self::File(name) => name,
            Self::None => "None",
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::File(name) => Some(name),
            Self::None => None,
        }
    }

    /// Where the choice counts. None covers both places.
    pub fn runs_on(&self, o: &Overview) -> RunsOn {
        match self {
            Self::File(name) => placed_files(o).find(|i| i.name == *name).map_or(RunsOn::Both, |i| i.runs_on),
            Self::None => RunsOn::Both,
        }
    }

    pub fn missing(&self, o: &Overview) -> bool {
        self.name().is_some_and(|name| o.missing_instructions.iter().any(|i| i.name == name))
    }
}

/// The files that can be a scope's choice, those the library no longer has
/// but that still hold one included.
fn placed_files(o: &Overview) -> impl Iterator<Item = &super::Instructions> {
    o.instructions.iter().chain(&o.missing_instructions).filter(|i| !i.per_session)
}

pub(super) fn account_files(o: &Overview, scope: &Scope) -> Vec<AccountFile> {
    let key = scope.key();
    let mut files = Vec::new();
    if o.no_instructions.contains(&key) {
        files.push(AccountFile::None);
    }
    files.extend(placed_files(o).filter(|i| i.accounts.contains(&key)).map(|i| AccountFile::File(i.name.clone())));
    files
}

/// The choices of `scope` that count at `place`: a file for that place alone
/// goes before a choice for both, which is used in the other place.
fn account_files_at(o: &Overview, scope: &Scope, place: RunPlace) -> Vec<AccountFile> {
    let mut files: Vec<_> = account_files(o, scope).into_iter().filter(|file| file.runs_on(o).takes(place)).collect();
    if files.iter().any(|file| file.runs_on(o) != RunsOn::Both) {
        files.retain(|file| file.runs_on(o) != RunsOn::Both);
    }
    files
}

/// Where a choice of `scope` for both places is used in one alone: that
/// place, and the choice that has the other.
pub(super) fn used_in(o: &Overview, scope: &Scope, file: &AccountFile) -> Option<(RunPlace, AccountFile)> {
    let mut at = RunPlace::ALL.map(|place| (place, account_files_at(o, scope, place)));
    if file.runs_on(o) != RunsOn::Both {
        return None;
    }
    at.sort_by_key(|(_, files)| !files.contains(file));
    let [(place, own), (_, others)] = at;
    if !own.contains(file) || others.contains(file) {
        return None;
    }
    Some((place, others.into_iter().next()?))
}

/// A choice of `scope` as its list has it: its name and, where that is one
/// alone, the place it counts in.
pub(super) fn choice_label(o: &Overview, scope: &Scope, file: &AccountFile) -> String {
    match used_in(o, scope, file) {
        Some((place, _)) => format!("{} · used in {}", file.label(), place.label()),
        None => file.runs_on(o).qualify(file.label()),
    }
}

/// Two choices of one scope compete only where both run.
pub(super) fn competing(o: &Overview, scope: &Scope) -> bool {
    RunPlace::ALL.into_iter().any(|place| account_files_at(o, scope, place).len() > 1)
}

/// `scope` has a choice already where a file with these places would run.
pub(super) fn slot_taken(o: &Overview, scope: &Scope, runs_on: RunsOn) -> bool {
    RunPlace::ALL.into_iter().any(|place| runs_on.takes(place) && !account_files_at(o, scope, place).is_empty())
}

/// The choice an account's sessions get at `place`: one that does not run
/// there is passed over, and a wider scope's stands.
pub(super) fn file_from(o: &Overview, scope: &Scope, place: RunPlace) -> Option<(Scope, AccountFile)> {
    scope.ancestors().find_map(|s| Some((s.clone(), account_files_at(o, &s, place).into_iter().next()?)))
}

/// What `scope` comes to, in words: once where both places have the same,
/// else each place with its own.
pub(super) fn files_in_words(o: &Overview, scope: &Scope, say: impl Fn(Option<(Scope, AccountFile)>) -> String) -> String {
    let [pc, env] = RunPlace::ALL.map(|place| file_from(o, scope, place));
    if pc == env {
        return say(pc);
    }
    format!("{}: {} · {}: {}", RunPlace::ThisPc.label(), say(pc), RunPlace::Environments.label(), say(env))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Instructions;

    fn account() -> Scope {
        Scope::Account(AccountRef { provider: Provider::Claude, name: "work".into() })
    }

    #[test]
    fn exclusions_and_reinclusions_follow_the_closest_decision() {
        let claude = Scope::Provider(Provider::Claude);
        let reach = change_reach(&[ALL.into()], &claude, Some(false));
        assert_eq!(reach_from(&reach, &account()), Some((claude.clone(), false)));
        let reach = change_reach(&reach, &account(), Some(true));
        assert_eq!(reach_from(&reach, &account()), Some((account(), true)));
        let reach = change_reach(&reach, &account(), None);
        assert_eq!(reach_from(&reach, &account()), Some((claude.clone(), false)));
        assert_eq!(reach_from(&change_reach(&reach, &claude, None), &account()), Some((Scope::All, true)));
    }

    #[test]
    fn an_explicit_none_is_distinct_from_a_file_named_none() {
        let o = Overview {
            instructions: vec![Instructions { name: "none".into(), accounts: vec![ALL.into()], ..Default::default() }],
            no_instructions: vec![account().key()],
            ..Default::default()
        };
        for place in RunPlace::ALL {
            assert_eq!(file_from(&o, &account(), place), Some((account(), AccountFile::None)));
            assert_eq!(file_from(&o, &Scope::All, place), Some((Scope::All, AccountFile::File("none".into()))));
        }
    }

    /// One file only for This PC and one only for Environments may both be
    /// the choice of all accounts; a closer choice takes only its own place.
    #[test]
    fn a_choice_counts_only_where_its_file_runs() {
        let file = |name: &str, runs_on, accounts: &[&str]| Instructions {
            name: name.into(),
            runs_on,
            accounts: accounts.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        };
        let mut o = Overview {
            instructions: vec![
                file("env", RunsOn::Environments, &["all"]),
                file("mine", RunsOn::ThisPc, &["claude/work"]),
                file("pc", RunsOn::ThisPc, &["all"]),
            ],
            ..Default::default()
        };
        let named = |o: &Overview, scope: &Scope, place| file_from(o, scope, place).map(|(_, f)| f.label().to_owned());
        assert_eq!(named(&o, &account(), RunPlace::ThisPc).as_deref(), Some("mine"));
        assert_eq!(named(&o, &account(), RunPlace::Environments).as_deref(), Some("env"));
        assert!(!competing(&o, &Scope::All));
        assert!(slot_taken(&o, &account(), RunsOn::Both) && !slot_taken(&o, &account(), RunsOn::Environments));
        let say = |f: Option<(Scope, AccountFile)>| f.map_or("none".into(), |(_, f)| f.label().to_owned());
        assert_eq!(files_in_words(&o, &Scope::All, say), "This PC: pc · Environments: env");
        o.instructions.push(file("pc-too", RunsOn::ThisPc, &["all"]));
        assert!(competing(&o, &Scope::All));
    }

    /// A file for one place goes before one for both in the same scope, which
    /// says the place it is used in; so does None.
    #[test]
    fn a_choice_for_both_places_is_used_in_the_one_no_other_has() {
        let file = |name: &str, runs_on| Instructions { name: name.into(), runs_on, accounts: vec![ALL.into()], ..Default::default() };
        let mut o = Overview { instructions: vec![file("main", RunsOn::Both), file("pc-rules", RunsOn::ThisPc)], ..Default::default() };
        let (main, pc) = (AccountFile::File("main".into()), AccountFile::File("pc-rules".into()));
        assert!(!competing(&o, &Scope::All));
        assert_eq!(file_from(&o, &account(), RunPlace::ThisPc), Some((Scope::All, pc.clone())));
        assert_eq!(file_from(&o, &account(), RunPlace::Environments), Some((Scope::All, main.clone())));
        assert_eq!(used_in(&o, &Scope::All, &main), Some((RunPlace::Environments, pc.clone())));
        assert_eq!(choice_label(&o, &Scope::All, &main), "main · used in Environments");
        assert_eq!(choice_label(&o, &Scope::All, &pc), "pc-rules · This PC only");
        assert_eq!(used_in(&o, &account(), &main), None, "nothing is chosen there");
        // Gone from the library, it has its place all the same.
        let gone = o.instructions.pop().unwrap();
        o.missing_instructions.push(gone);
        assert_eq!(choice_label(&o, &Scope::All, &main), "main · used in Environments");
        assert!(pc.missing(&o) && !main.missing(&o));
        o.missing_instructions[0].runs_on = RunsOn::Environments;
        assert_eq!(choice_label(&o, &Scope::All, &main), "main · used in This PC");
        o.missing_instructions[0].runs_on = RunsOn::ThisPc;
        o.instructions = std::mem::take(&mut o.missing_instructions);
        o.no_instructions = vec![ALL.into()];
        assert_eq!(choice_label(&o, &Scope::All, &AccountFile::None), "None · used in Environments");
        assert!(!competing(&o, &Scope::All));
    }

    #[test]
    fn a_folder_seeds_from_effective_accounts_and_can_label_an_empty_override() {
        let Scope::Account(work) = account() else { unreachable!() };
        let home = AccountRef { provider: Provider::Claude, name: "home".into() };
        let codex = AccountRef { provider: Provider::Codex, name: "main".into() };
        let o = Overview { accounts: vec![work, home, codex], ..Default::default() };
        let old = vec![ALL.into(), "!claude".into(), "claude/work".into()];
        assert_eq!(positive_accounts(&old, &o), ["claude/work", "codex/main"]);
        let ticks = folder_ticks(&old, &o);
        assert_eq!(reach_at(&ticks, &Scope::All), None);
        assert_eq!(reach_at(&ticks, &account()), Some(true));
        assert_eq!(change_reach(&ticks, &account(), None), ["codex/main"]);

        let all = super::super::tidy(change_reach(&ticks, &Scope::All, Some(true)));
        assert_eq!(folder_ticks(&all, &o).as_ref(), ["all"]);
        assert!(change_reach(&all, &Scope::All, None).is_empty());
    }
}
