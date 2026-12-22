//! The decisions shown in Placement, using the core's closest-scope rules.

use super::{ALL, AccountRef, Folder, Overview};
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

    pub fn reach<'a>(&self, o: &'a Overview) -> &'a [String] {
        match self {
            Self::File(name) => o.instructions.iter().find(|i| i.name == *name).map_or(&[], |i| &i.accounts),
            Self::None => &o.no_instructions,
        }
    }
}

pub(super) fn account_files(o: &Overview, scope: &Scope) -> Vec<AccountFile> {
    let key = scope.key();
    let mut files = Vec::new();
    if o.no_instructions.contains(&key) {
        files.push(AccountFile::None);
    }
    files.extend(o.instructions.iter().filter(|i| !i.per_session && i.accounts.contains(&key)).map(|i| AccountFile::File(i.name.clone())));
    files
}

pub(super) fn file_from(o: &Overview, scope: &Scope) -> Option<(Scope, AccountFile)> {
    scope.ancestors().find_map(|s| Some((s.clone(), account_files(o, &s).into_iter().next()?)))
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
        assert_eq!(file_from(&o, &account()), Some((account(), AccountFile::None)));
        assert_eq!(file_from(&o, &Scope::All), Some((Scope::All, AccountFile::File("none".into()))));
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
