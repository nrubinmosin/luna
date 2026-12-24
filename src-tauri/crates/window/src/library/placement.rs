//! The library's choices, by the core's closest-scope rules.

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

/// The closest listed folder with a choice for `skill`: `folder`, or one it
/// lies in.
pub(super) fn setting_folder<'a>(o: &'a Overview, folder: Option<&'a Folder>, skill: &str) -> Option<&'a Folder> {
    let f = folder.filter(|f| !f.ignored)?;
    std::iter::once(f)
        .chain(f.parents.iter().filter_map(|path| o.folders.iter().find(|f| f.path == *path)))
        .find(|f| !f.ignored && f.skills.contains_key(skill))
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
    assert_eq!((ordered[1].repositories.len(), ordered[1].more_repositories), (2, 2));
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

    pub fn provider(&self) -> Option<Provider> {
        match self {
            Self::All => None,
            Self::Provider(p) => Some(*p),
            Self::Account(a) => Some(a.provider),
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
/// goes before a choice for both, which is used in the other place. One that
/// the library no longer has still takes that place from the others, and then
/// gives nothing itself (the core's `LibrarySettings::at` and `chosen`).
fn account_files_at(o: &Overview, scope: &Scope, place: RunPlace) -> Vec<AccountFile> {
    let mut files: Vec<_> = account_files(o, scope).into_iter().filter(|file| file.runs_on(o).takes(place)).collect();
    if files.iter().any(|file| file.runs_on(o) != RunsOn::Both) {
        files.retain(|file| file.runs_on(o) != RunsOn::Both);
    }
    files.retain(|file| !file.missing(o));
    files
}

/// The choices of the closest scope that has any at `place`, one that another
/// goes before included.
pub(super) fn closest_files(o: &Overview, scope: &Scope, place: RunPlace) -> Vec<AccountFile> {
    let at = |s: Scope| {
        let here: Vec<_> = account_files(o, &s).into_iter().filter(|f| f.runs_on(o).takes(place) && !f.missing(o)).collect();
        (!here.is_empty()).then_some(here)
    };
    scope.ancestors().find_map(at).unwrap_or_default()
}

/// The missing file that keeps `scope` from its closest choice at `place`,
/// where nothing is read there for it.
pub(super) fn missing_at(o: &Overview, scope: &Scope, place: RunPlace) -> Option<AccountFile> {
    if file_from(o, scope, place).is_some() {
        return None;
    }
    let missing = |s: Scope| account_files(o, &s).into_iter().find(|f| f.missing(o) && f.runs_on(o).takes(place));
    scope.ancestors().find_map(missing)
}

/// Two choices of one scope compete only where both run.
pub(super) fn competing(o: &Overview, scope: &Scope) -> bool {
    RunPlace::ALL.into_iter().any(|place| account_files_at(o, scope, place).len() > 1)
}

/// The choice an account's sessions get at `place`: one that does not run
/// there, or that the library no longer has, is passed over, and a wider
/// scope's stands.
pub(super) fn file_from(o: &Overview, scope: &Scope, place: RunPlace) -> Option<(Scope, AccountFile)> {
    scope.ancestors().find_map(|s| Some((s.clone(), account_files_at(o, &s, place).into_iter().next()?)))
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
        // Gone from the library, it keeps its place from the other and gives
        // nothing there, as the core has it
        // (`a_missing_file_for_one_place_is_named_in_the_overview`).
        let gone = o.instructions.pop().unwrap();
        o.missing_instructions.push(gone);
        assert!(pc.missing(&o) && !main.missing(&o));
        assert_eq!(file_from(&o, &account(), RunPlace::ThisPc), None);
        assert_eq!(missing_at(&o, &account(), RunPlace::ThisPc), Some(pc.clone()));
        assert_eq!(file_from(&o, &account(), RunPlace::Environments), Some((Scope::All, main.clone())));
        // Chosen closer than another, it is passed over for that one.
        let mut wider = o.clone();
        wider.missing_instructions[0].accounts = vec![account().key()];
        for place in RunPlace::ALL {
            assert_eq!(file_from(&wider, &account(), place), Some((Scope::All, main.clone())));
            assert_eq!(missing_at(&wider, &account(), place), None);
        }
        o.instructions = std::mem::take(&mut o.missing_instructions);
        o.no_instructions = vec![ALL.into()];
        assert_eq!(file_from(&o, &account(), RunPlace::ThisPc), Some((Scope::All, pc)));
        assert_eq!(file_from(&o, &account(), RunPlace::Environments), Some((Scope::All, AccountFile::None)));
        assert!(!competing(&o, &Scope::All));
    }
}
