//! Who gets what, and the words for it. The sentence on a page, the line in
//! the list, the boxes and **Check a session** all ask here, and all go by
//! what arrives rather than by what is chosen: an account may keep a file of
//! its own, and a file for one place goes before one for both.

use super::placement::{AccountFile, Scope, closest_files, file_from, missing_at, reach_from, setting_folder};
use super::{AccountRef, Audience, Entry, Folder, Instructions, Overview, Place, PlaceTarget, Role, RunPlace, RunsOn, Skill, SystemText};
use crate::dto::SkillRun;
use crate::kit::text::visible;
use crate::panels::Provider;
use std::collections::BTreeSet;
use std::ops::Range;

/// The boxes that are on: accounts by `provider/name`, and a CLI's key for
/// the accounts it gets later.
pub(super) type Boxes = BTreeSet<String>;

/// The scope a box stands for.
pub(super) fn scope_of(key: &str) -> Scope {
    let provider = |p: &str| Provider::ALL.into_iter().find(|x| x.key() == p);
    match key.split_once('/') {
        Some((p, name)) => provider(p).map_or(Scope::All, |provider| Scope::Account(AccountRef { provider, name: name.into() })),
        None => provider(key).map_or(Scope::All, Scope::Provider),
    }
}

/// An environment as it answered, with the places This PC keeps
/// (`Overview::placed_by`).
#[derive(Clone)]
pub(super) struct Env {
    pub name: String,
    pub o: Overview,
}

/// An account, and where there is one of that name.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Known {
    pub account: AccountRef,
    pub pc: bool,
    /// The environments with it, by name.
    pub envs: Vec<String>,
}

impl Known {
    pub fn key(&self) -> String {
        self.account.key()
    }
}

/// The library as it stands everywhere the window can see.
#[derive(Clone)]
pub(super) struct World {
    pub pc: Overview,
    pub envs: Vec<Env>,
    /// Environments that cannot be asked now, each with why ("is stopped").
    pub unread: Vec<(String, &'static str)>,
    pub known: Vec<Known>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Skill,
    /// An account's own CLAUDE.md or AGENTS.md: one for each place.
    Main,
    /// Instructions for some roles, added when a session starts.
    Added,
}

/// A skill or an instructions file, as far as who gets it goes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Item {
    pub kind: Kind,
    pub name: String,
    pub description: String,
    pub reach: Vec<String>,
    pub audience: Audience,
    pub runs_on: RunsOn,
    /// Why no session gets it.
    pub problem: Option<String>,
    /// What a skill does beyond its text.
    pub runs: Vec<SkillRun>,
}

impl From<&Skill> for Item {
    fn from(s: &Skill) -> Item {
        Item {
            kind: Kind::Skill,
            name: s.name.clone(),
            description: s.description.clone(),
            reach: s.accounts.clone(),
            audience: s.audience,
            runs_on: s.runs_on,
            problem: s.problem.clone(),
            runs: s.runs.clone(),
        }
    }
}

impl From<&Instructions> for Item {
    fn from(i: &Instructions) -> Item {
        Item {
            kind: if i.per_session { Kind::Added } else { Kind::Main },
            name: i.name.clone(),
            description: i.description.clone(),
            reach: i.accounts.clone(),
            audience: i.audience,
            runs_on: i.runs_on,
            problem: i.problem.clone(),
            runs: Vec::new(),
        }
    }
}

impl Item {
    pub fn entry(&self) -> Entry {
        match self.kind {
            Kind::Skill => Entry::Skill(self.name.clone()),
            _ => Entry::Instructions(self.name.clone()),
        }
    }

    pub fn places(&self) -> impl Iterator<Item = RunPlace> + use<> {
        let on = self.runs_on;
        RunPlace::ALL.into_iter().filter(move |p| on.takes(*p))
    }

    fn noun(&self) -> &'static str {
        if self.kind == Kind::Skill { "skill" } else { "file" }
    }
}

/// Why a chosen account does not get an item.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Held {
    /// It has a file, or a skill, that Luna did not write.
    Own,
    /// Codex reads AGENTS.override.md first.
    Override,
    /// Another file goes first.
    File(String),
    /// A file that goes first is no longer in the library.
    Gone(String),
    /// None is chosen as closely.
    Nothing,
    /// Its copy is on its way.
    Coming,
    /// Its copy could not be written, and why.
    Failed(String),
}

/// What a box shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tick {
    Off,
    On,
    /// Chosen, and not arriving now.
    Dash,
}

/// Where a session runs: This PC, or an environment by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Spot<'a> {
    Pc,
    Env(&'a str),
    /// Environments in general, where none that answers has the account.
    Envs,
}

impl Spot<'_> {
    fn place(self) -> RunPlace {
        if self == Spot::Pc { RunPlace::ThisPc } else { RunPlace::Environments }
    }

    fn on(self) -> String {
        match self {
            Spot::Pc => "On This PC".into(),
            Spot::Env(name) => format!("In {}", visible(name)),
            Spot::Envs => "In environments".into(),
        }
    }
}

/// The file a CLI reads for an account.
pub(super) fn main_name(p: Provider) -> &'static str {
    match p {
        Provider::Claude => "CLAUDE.md",
        Provider::Codex => "AGENTS.md",
    }
}

pub(crate) fn list(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

pub(crate) fn cap(text: &str) -> String {
    // A file is called as it is written, at the start of a sentence too.
    if text.split_whitespace().next().is_some_and(|word| word.trim_end_matches('.').contains('.')) {
        return text.to_owned();
    }
    // An account's name is written as it is.
    if text.starts_with("claude/") || text.starts_with("codex/") {
        return text.into();
    }
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// Accounts in fewer words: "all Codex" for "every Codex account".
fn brief(who: &str) -> String {
    Provider::ALL
        .into_iter()
        .fold(who.to_owned(), |text, p| text.replace(&format!("every {} account", p.label()), &format!("all {}", p.label())))
}

/// Accounts in words, and whether they take a plural verb.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Who {
    pub text: String,
    pub many: bool,
}

impl Who {
    pub fn nobody(&self) -> bool {
        self.text == "nobody"
    }

    fn verb(&self, one: &'static str, many: &'static str) -> &'static str {
        if self.many { many } else { one }
    }
}

/// How a run of a sentence is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Strong,
    Bad,
    Warn,
}

/// A sentence, with the words that stand out.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Say {
    pub text: String,
    pub marks: Vec<(Range<usize>, Mark)>,
}

impl Say {
    pub fn plain(mut self, text: impl AsRef<str>) -> Say {
        self.text.push_str(text.as_ref());
        self
    }

    pub fn mark(mut self, mark: Mark, text: impl AsRef<str>) -> Say {
        let start = self.text.len();
        self.text.push_str(text.as_ref());
        self.marks.push((start..self.text.len(), mark));
        self
    }

    pub fn strong(self, text: impl AsRef<str>) -> Say {
        self.mark(Mark::Strong, text)
    }

    pub fn then(mut self, more: Say) -> Say {
        let at = self.text.len();
        self.text.push_str(&more.text);
        self.marks.extend(more.marks.into_iter().map(|(r, m)| (r.start + at..r.end + at, m)));
        self
    }
}

/// One listed folder for one skill.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FolderLine {
    /// The environment it is in; None: This PC.
    pub env: Option<String>,
    pub path: String,
    /// Its name, after the folder it lies in.
    pub label: String,
    pub depth: usize,
    /// Its own choice.
    pub own: Option<Vec<String>>,
    /// The closest outer folder with a choice, which it goes by where it has
    /// none.
    pub from: Option<String>,
    pub ignored: bool,
    /// What is wrong with it now.
    pub note: Option<&'static str>,
    /// A choice may start here from what it gets now.
    pub can_seed: bool,
}

impl FolderLine {
    /// Its name with its environment.
    pub fn named(&self) -> String {
        match &self.env {
            Some(env) => format!("{} in {}", self.label, visible(env)),
            None => self.label.clone(),
        }
    }
}

fn leaf(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|l| !l.is_empty()).unwrap_or(path)
}

/// A listed folder's name: its last part, or the outer listed folder's name
/// and the way from there.
pub(super) fn folder_label(folders: &[Folder], f: &Folder) -> String {
    let outer = f.parents.iter().find_map(|p| folders.iter().find(|x| x.path == *p));
    let text = match outer.and_then(|o| Some((o, f.path.strip_prefix(o.path.trim_end_matches(['/', '\\']))?))) {
        Some((o, rest)) => format!("{}{rest}", folder_label(folders, o)),
        None => leaf(&f.path).to_owned(),
    };
    visible(&text)
}

pub(super) fn folder_can_seed(folder: &Folder) -> bool {
    !folder.ignored && folder.checked != Some(false) && folder.parents_checked != Some(false)
}

/// Whether two copies' owner is `account`, as an account's own copy.
fn account_copy<'a>(o: &'a Overview, account: &AccountRef, is: impl Fn(&Place) -> bool) -> Option<&'a Place> {
    o.places.iter().find(|p| is(p) && matches!(&p.target, Some(PlaceTarget::Account(owner)) if owner == account))
}

/// The copy of a skill a session in `folder` finds: its account's, else the
/// outermost folder's that has one. A closer folder may still decide whether
/// the session uses it.
pub(super) fn skill_copy<'a>(o: &'a Overview, folder: Option<&Folder>, account: &AccountRef, name: &str) -> Option<&'a Place> {
    let is = |p: &Place| p.skill.as_deref() == Some(name);
    account_copy(o, account, is).or_else(|| {
        let folder = folder?;
        folder.parents.iter().rev().chain(std::iter::once(&folder.path)).find_map(|at| {
            o.places.iter().find(|p| {
                is(p)
                    && matches!(&p.target, Some(PlaceTarget::Folder { path, provider, name })
                        if path == at && *provider == account.provider && *name == account.name)
            })
        })
    })
}

/// What stands in a copy's way, if anything. One that is behind is read as
/// it is until the next pass.
fn copy_held(copy: &Place) -> Option<Held> {
    match copy.status.as_str() {
        "current" | "behind" => None,
        "taken" | "occupied" => Some(Held::Own),
        "missing" if copy.due => Some(Held::Coming),
        "missing" => Some(Held::Failed("its copy is not there".into())),
        _ => Some(Held::Failed(copy.problem.clone().unwrap_or_else(|| "its copy could not be written".into()))),
    }
}

impl World {
    pub fn new(pc: Overview, envs: Vec<Env>, unread: Vec<(String, &'static str)>) -> World {
        let mut known: Vec<Known> = pc.accounts.iter().map(|a| Known { account: a.clone(), pc: true, envs: Vec::new() }).collect();
        for env in &envs {
            for account in &env.o.accounts {
                match known.iter_mut().find(|k| k.account == *account) {
                    Some(k) => k.envs.push(env.name.clone()),
                    None => known.push(Known { account: account.clone(), pc: false, envs: vec![env.name.clone()] }),
                }
            }
        }
        // Each CLI's together, This PC's first.
        known.sort_by_key(|k| (k.account.provider != Provider::Claude, !k.pc));
        World { pc, envs, unread, known }
    }

    pub fn item(&self, entry: &Entry) -> Option<Item> {
        match entry {
            Entry::Skill(n) => self.pc.skills.iter().find(|s| s.name == *n).map(Item::from),
            Entry::Instructions(n) => self.pc.instructions.iter().find(|i| i.name == *n).map(Item::from),
            Entry::System(_) => None,
        }
    }

    pub fn overview(&self, env: Option<&str>) -> Option<&Overview> {
        match env {
            None => Some(&self.pc),
            Some(name) => self.envs.iter().find(|e| e.name == name).map(|e| &e.o),
        }
    }

    /// Whether an account may be in environments the window cannot see.
    fn blind(&self) -> bool {
        self.envs.is_empty() || !self.unread.is_empty()
    }

    /// Whether there is, or may be, an account of that name at `place`.
    pub fn exists(&self, k: &Known, place: RunPlace) -> bool {
        match place {
            RunPlace::ThisPc => k.pc,
            RunPlace::Environments => !k.envs.is_empty() || self.blind(),
        }
    }

    /// The accounts a choice about `places` can matter to.
    pub fn accounts(&self, places: &[RunPlace]) -> impl Iterator<Item = &Known> {
        self.known.iter().filter(move |k| places.iter().any(|p| self.exists(k, *p)))
    }

    /// Every box of `places`, each CLI's accounts and then its new ones.
    pub fn keys(&self, places: &[RunPlace]) -> Vec<String> {
        Provider::ALL
            .into_iter()
            .flat_map(|p| {
                let named = self.accounts(places).filter(|k| k.account.provider == p).map(Known::key).collect::<Vec<_>>();
                named.into_iter().chain([p.key().to_owned()])
            })
            .collect()
    }

    fn spots(&self, key: &str, place: RunPlace) -> Vec<Spot<'_>> {
        let Some(k) = self.known.iter().find(|k| k.key() == key) else {
            return vec![if place == RunPlace::ThisPc { Spot::Pc } else { Spot::Envs }];
        };
        match place {
            RunPlace::ThisPc if k.pc => vec![Spot::Pc],
            RunPlace::Environments if !k.envs.is_empty() => {
                self.envs.iter().filter(|e| k.envs.contains(&e.name)).map(|e| Spot::Env(&e.name)).collect()
            }
            RunPlace::Environments if self.blind() => vec![Spot::Envs],
            _ => Vec::new(),
        }
    }

    /// Chosen for `key` at `place`, whatever then arrives.
    pub fn chosen(&self, item: &Item, key: &str, place: RunPlace) -> bool {
        if !item.runs_on.takes(place) {
            return false;
        }
        let scope = scope_of(key);
        if item.kind != Kind::Main {
            return reach_from(&item.reach, &scope).is_some_and(|(_, on)| on);
        }
        // One that a missing file keeps from its place is chosen as well, and
        // so is what is read in their stead.
        let file = AccountFile::File(item.name.clone());
        closest_files(&self.pc, &scope, place).contains(&file) || file_from(&self.pc, &scope, place).is_some_and(|(_, f)| f == file)
    }

    /// What a chosen item's account gets in its stead at `spot`, if it does.
    fn held_at(&self, item: &Item, key: &str, spot: Spot<'_>) -> Option<Held> {
        let scope = scope_of(key);
        let o = match spot {
            Spot::Pc => Some(&self.pc),
            Spot::Env(name) => self.overview(Some(name)),
            Spot::Envs => None,
        };
        let account = if let Scope::Account(a) = &scope { Some(a) } else { None };
        if item.kind == Kind::Main {
            // What the account has of its own stands before any choice.
            if let (Some(o), Some(a)) = (o, account)
                && let Some(own) = self.own_file(o, a)
            {
                return Some(own);
            }
            match file_from(&self.pc, &scope, spot.place()) {
                Some((_, AccountFile::File(name))) if name == item.name => {}
                Some((_, AccountFile::File(name))) => return Some(Held::File(name)),
                _ => {
                    let gone = missing_at(&self.pc, &scope, spot.place());
                    return Some(gone.map_or(Held::Nothing, |file| Held::Gone(file.label().into())));
                }
            }
            let copy = o.zip(account).and_then(|(o, a)| account_copy(o, a, |p| p.instructions.as_deref() == Some(&item.name)));
            return copy.and_then(copy_held);
        }
        if item.kind == Kind::Added {
            let problem = self
                .pc
                .role_problems
                .iter()
                .find(|p| spot == Spot::Pc && p.entry == item.name && p.account == key && item.audience.has(p.role));
            return problem.map(|p| Held::Failed(p.message.clone()));
        }
        let (o, a) = o.zip(account)?;
        account_copy(o, a, |p| p.skill.as_deref() == Some(&item.name)).and_then(copy_held)
    }

    /// An account's own main file, where it has one Luna leaves alone.
    fn own_file(&self, o: &Overview, a: &AccountRef) -> Option<Held> {
        if a.provider == Provider::Codex && o.overridden.contains(&a.name) {
            return Some(Held::Override);
        }
        account_copy(o, a, |p| p.instructions.is_some()).filter(|p| matches!(p.status.as_str(), "taken" | "occupied")).map(|_| Held::Own)
    }

    /// Whether `key` gets the item at `place`: in one environment of several
    /// is enough.
    pub fn arrives(&self, item: &Item, key: &str, place: RunPlace) -> bool {
        item.problem.is_none()
            && self.chosen(item, key, place)
            && self.spots(key, place).into_iter().any(|spot| self.held_at(item, key, spot).is_none())
    }

    pub fn tick(&self, item: &Item, key: &str) -> Tick {
        if !item.places().any(|p| self.chosen(item, key, p)) {
            Tick::Off
        } else if item.places().any(|p| self.arrives(item, key, p)) {
            Tick::On
        } else {
            Tick::Dash
        }
    }

    /// The boxes that get it, and the places where anyone does or nothing
    /// else is the reason that nobody does.
    fn real(&self, item: &Item) -> (Boxes, Vec<RunPlace>) {
        let used: Vec<_> = item.places().collect();
        let keys = self.keys(&used);
        let set = keys.iter().filter(|k| used.iter().any(|p| self.arrives(item, k, *p))).cloned().collect();
        let held = |p: RunPlace| {
            keys.iter().any(|k| self.chosen(item, k, p) && self.spots(k, p).into_iter().any(|spot| self.held_at(item, k, spot).is_some()))
        };
        let places: Vec<_> = used.iter().copied().filter(|p| keys.iter().any(|k| self.arrives(item, k, *p)) || !held(*p)).collect();
        (set, if places.is_empty() { used } else { places })
    }

    /// The boxes chosen for it at the places it is for.
    pub fn picked(&self, item: &Item) -> Boxes {
        let used: Vec<_> = item.places().collect();
        self.keys(&used).into_iter().filter(|k| used.iter().any(|p| self.chosen(item, k, *p))).collect()
    }

    /// Every box is on, and still another main file is read at one of its
    /// places: ticking all of them takes that back too.
    pub fn shares(&self, item: &Item) -> bool {
        let file = AccountFile::File(item.name.clone());
        item.kind == Kind::Main
            && item
                .places()
                .any(|p| self.keys(&[p]).iter().any(|k| file_from(&self.pc, &scope_of(k), p).is_none_or(|(_, read)| read != file)))
    }

    /// The boxes a folder's own choice has on, among the accounts of its side.
    pub fn folder_boxes(&self, reach: &[String], env: Option<&str>) -> Boxes {
        self.folder_keys(env).into_iter().filter(|k| reach_from(reach, &scope_of(k)).is_some_and(|(_, on)| on)).collect()
    }

    /// The boxes of a folder: only the accounts where it is.
    pub fn folder_keys(&self, env: Option<&str>) -> Vec<String> {
        Provider::ALL
            .into_iter()
            .flat_map(|p| {
                let here = move |k: &&Known| k.account.provider == p && env.map_or(k.pc, |env| k.envs.iter().any(|e| e == env));
                self.known.iter().filter(here).map(Known::key).chain([p.key().to_owned()]).collect::<Vec<_>>()
            })
            .collect()
    }

    /// `on` in words, among the boxes `keys`.
    pub fn who(&self, on: &Boxes, keys: &[String]) -> Who {
        struct Part {
            text: String,
            all: bool,
            /// What it leaves out.
            except: Vec<String>,
            many: bool,
        }
        let part = |p: Provider| {
            let prefix = format!("{}/", p.key());
            let (mine, off): (Vec<_>, Vec<_>) = keys.iter().filter(|k| k.starts_with(&prefix)).cloned().partition(|k| on.contains(k));
            let named = |text: String, many| Some(Part { text, all: false, except: Vec::new(), many });
            match (on.contains(p.key()), mine.as_slice()) {
                (true, []) if !off.is_empty() => named(format!("new {} accounts", p.label()), true),
                (true, _) => Some(Part { text: format!("every {} account", p.label()), all: true, except: off, many: false }),
                (false, []) => None,
                (false, mine) => named(list(mine), mine.len() > 1),
            }
        };
        let mut parts: Vec<_> = Provider::ALL.into_iter().filter_map(part).collect();
        let except = |names: &[String]| if names.is_empty() { String::new() } else { format!(" except {}", list(names)) };
        if parts.is_empty() {
            return Who { text: "nobody".into(), many: false };
        }
        if parts.len() == Provider::ALL.len() && parts.iter().all(|p| p.all) {
            let off: Vec<_> = parts.iter().flat_map(|p| p.except.clone()).collect();
            return Who { text: format!("everyone{}", except(&off)), many: false };
        }
        // An exception goes last: the next name would read as one more of it.
        parts.sort_by_key(|p| !p.except.is_empty());
        let many = parts.len() > 1 || parts[0].many;
        let words: Vec<_> = parts.iter().map(|p| format!("{}{}", p.text, except(&p.except))).collect();
        Who { text: list(&words), many }
    }

    /// The listed folders, This PC's and then each environment's, for a skill.
    pub fn folders(&self, skill: &str) -> Vec<FolderLine> {
        let of = |env: Option<&str>, o: &Overview| {
            super::placement::folder_order(&o.folders)
                .into_iter()
                .map(|f| {
                    let outer = f.parents.iter().filter_map(|p| o.folders.iter().find(|x| x.path == *p));
                    let from = outer.into_iter().find(|x| !x.ignored && x.skills.contains_key(skill));
                    FolderLine {
                        env: env.map(str::to_owned),
                        path: f.path.clone(),
                        label: folder_label(&o.folders, f),
                        depth: f.parents.iter().filter(|p| o.folders.iter().any(|x| x.path == **p)).count(),
                        own: f.skills.get(skill).cloned(),
                        from: from.map(|f| folder_label(&o.folders, f)),
                        ignored: f.ignored,
                        note: match f.checked {
                            Some(false) => Some("could not be checked"),
                            _ => (!f.found).then_some("not there now"),
                        },
                        can_seed: folder_can_seed(f),
                    }
                })
                .collect::<Vec<_>>()
        };
        let mut lines = of(None, &self.pc);
        lines.extend(self.envs.iter().flat_map(|e| of(Some(&e.name), &e.o)));
        lines
    }

    /// Of the accounts an audience change is about, those that keep a main file
    /// of their own on This PC, and its name.
    pub fn keep_own(&self, change: Option<&super::AudienceChange>) -> Vec<(String, &'static str)> {
        let accounts = change.iter().flat_map(|c| c.before.iter().chain(&c.after)).collect::<BTreeSet<_>>();
        let own = |key: &String| {
            let Scope::Account(a) = scope_of(key) else { return None };
            // One no library file is chosen for has no place, only what was found.
            let found = || self.pc.found_instructions.iter().any(|f| matches!(&f.target, PlaceTarget::Account(b) if *b == a));
            match self.own_file(&self.pc, &a) {
                Some(Held::Override) => Some("AGENTS.override.md"),
                Some(_) => Some(main_name(a.provider)),
                None => found().then(|| main_name(a.provider)),
            }
        };
        accounts.into_iter().filter_map(|key| Some((key.clone(), own(key)?))).collect()
    }

    /// The rules worth a word: not those that give it to whom it goes without
    /// them. One inside a folder that differs is told even so.
    fn told_rules(&self, item: &Item) -> Vec<(FolderLine, Who)> {
        let mut told: Vec<(Option<String>, String)> = Vec::new();
        let mut rules = self.rules(item);
        rules.retain(|(f, _)| {
            let env = f.env.as_deref();
            let same = f.own.as_ref().is_some_and(|own| self.folder_boxes(own, env) == self.folder_boxes(&item.reach, env));
            let outer = f.from.as_ref().is_some_and(|from| told.contains(&(f.env.clone(), from.clone())));
            if !same || outer {
                told.push((f.env.clone(), f.label.clone()));
            }
            !same || outer
        });
        rules
    }

    /// The folders with a choice of their own that counts, each with who
    /// gets it there.
    fn rules(&self, item: &Item) -> Vec<(FolderLine, Who)> {
        if item.kind != Kind::Skill {
            return Vec::new();
        }
        self.folders(&item.name)
            .into_iter()
            .filter(|f| !f.ignored && item.runs_on.takes(if f.env.is_some() { RunPlace::Environments } else { RunPlace::ThisPc }))
            .filter_map(|f| {
                let who = self.folder_who(f.own.as_ref()?, f.env.as_deref());
                Some((f, who))
            })
            .collect()
    }

    pub fn folder_who(&self, reach: &[String], env: Option<&str>) -> Who {
        self.who(&self.folder_boxes(reach, env), &self.folder_keys(env))
    }

    /// What the chosen accounts that do not get it have in its stead, a group
    /// for each place and reason.
    fn instead(&self, item: &Item) -> Vec<Instead<'_>> {
        let mut out: Vec<Instead<'_>> = Vec::new();
        let used: Vec<_> = item.places().collect();
        for place in used.iter().copied() {
            for key in self.keys(&[place]) {
                if !self.chosen(item, &key, place) {
                    continue;
                }
                for spot in self.spots(&key, place) {
                    let Some(held) = self.held_at(item, &key, spot) else { continue };
                    // Its own file is CLAUDE.md for one and AGENTS.md for another.
                    let cli = scope_of(&key).provider().filter(|_| held == Held::Own);
                    match out.iter_mut().find(|i| i.spot == spot && i.held == held && i.cli == cli) {
                        Some(i) => i.keys.push(key.clone()),
                        None => out.push(Instead { spot, held, cli, keys: vec![key.clone()], part: false }),
                    }
                }
            }
        }
        for i in &mut out {
            i.part = i.keys.iter().any(|k| used.iter().any(|p| self.arrives(item, k, *p)));
        }
        out
    }

    fn instead_who(&self, i: &Instead<'_>) -> Who {
        let named: Vec<_> = i.keys.iter().filter(|k| k.contains('/')).cloned().collect();
        if matches!(i.held, Held::File(_) | Held::Gone(_) | Held::Nothing) {
            return self.who(&i.keys.iter().cloned().collect(), &self.keys(&[i.spot.place()]));
        }
        Who { many: named.len() > 1, text: list(&named) }
    }

    fn instead_said(&self, item: &Item, i: &Instead<'_>) -> Say {
        let who = self.instead_who(i);
        let say = if i.part {
            Say::default().plain(format!("{}, ", i.spot.on())).strong(&who.text)
        } else {
            Say::default().strong(cap(&who.text))
        };
        let reads = who.verb("reads", "read");
        match &i.held {
            Held::Own if item.kind == Kind::Main => {
                let own = who.verb("its", "their");
                say.plain(format!(" {reads} {own} own ")).strong(i.cli.map_or("file", main_name)).plain(" instead.")
            }
            Held::Own => {
                say.plain(format!(" {} a skill of {} own with this name instead.", who.verb("has", "have"), who.verb("its", "their")))
            }
            Held::Override => say.plain(format!(" {reads} ")).strong("AGENTS.override.md").plain(" instead."),
            Held::File(name) => say.plain(format!(" {reads} ")).strong(name).plain(" instead."),
            Held::Gone(name) => {
                say.plain(format!(" {} set to ", who.verb("is", "are"))).strong(name).plain(", which is no longer in the library.")
            }
            Held::Nothing => say.plain(format!(" {} set to read none.", who.verb("is", "are"))),
            Held::Coming => say.plain(format!(" {} not have it yet: its copy is being laid out.", who.verb("does", "do"))),
            Held::Failed(why) => say.plain(format!(" {} not have it: ", who.verb("does", "do"))).mark(Mark::Bad, visible(why)).plain("."),
        }
    }

    /// The files of the accounts' own that keep a main file out, for the list
    /// of what to fix.
    pub fn own_files(&self, item: &Item) -> Vec<String> {
        self.instead(item)
            .iter()
            .filter(|i| matches!(i.held, Held::Own | Held::Override))
            .map(|i| self.instead_said(item, i).text)
            .collect()
    }

    /// A CLI's own box is about the accounts there will be, and those of an
    /// environment that was not read are none Luna can keep as they are.
    pub fn new_note(&self, item: &Item) -> Option<String> {
        if !item.runs_on.takes(RunPlace::Environments) {
            return None;
        }
        let [(first, why), rest @ ..] = self.unread.as_slice() else { return None };
        let first = visible(first);
        let (who, there) = match rest {
            [] => (format!("{first} {why}"), format!("that only {first} has")),
            _ => {
                let names: Vec<_> = self.unread.iter().map(|(n, _)| visible(n)).collect();
                (format!("{} do not answer now", list(&names)), "that only they have".into())
            }
        };
        Some(format!("{who}, so accounts {there} are not shown. They go by “new accounts” and change with it."))
    }

    /// Environments whose folder rules cannot be told now, where they matter.
    fn unknown_rules(&self, item: &Item) -> bool {
        item.kind == Kind::Skill && item.runs_on.takes(RunPlace::Environments) && !self.unread.is_empty()
    }

    /// "ci is stopped, so its folder rules are not known."
    pub fn unread_said(&self, what: &str) -> Option<String> {
        let [(first, why), rest @ ..] = self.unread.as_slice() else { return None };
        let names: Vec<_> = std::iter::once(first).chain(rest.iter().map(|(n, _)| n)).map(|n| visible(n)).collect();
        Some(match rest {
            [] => format!("{} {why}, so its {what} are not known.", names[0]),
            _ => format!("{} do not answer now, so their {what} are not known.", list(&names)),
        })
    }

    /// Who gets an item, in one sentence or a few.
    pub fn sentence(&self, item: &Item) -> Say {
        let noun = item.noun();
        let used: Vec<_> = item.places().collect();
        let picked = self.who(&self.picked(item), &self.keys(&used));
        if let Some(problem) = &item.problem {
            let say = Say::default().strong("Nobody").plain(format!(" gets this {noun}: "));
            let say = say.mark(Mark::Bad, trimmed(&visible(problem))).plain(".");
            if picked.nobody() {
                return say;
            }
            return say.plain(" Once that is put right, ").strong(&picked.text).plain(format!(" {} it.", picked.verb("gets", "get")));
        }
        let (set, places) = self.real(item);
        let who = self.who(&set, &self.keys(&places));
        let rules = self.told_rules(item);
        let only = rules.iter().position(|(_, w)| who.nobody() && !w.nobody());
        let mut say = Say::default();
        let some = match only {
            Some(i) => {
                let (f, w) = &rules[i];
                say = say.plain("Only in the ").strong(&f.label).plain(" folder");
                if let Some(env) = &f.env {
                    say = say.plain(" in ").strong(visible(env));
                }
                say = say.plain(": ").strong(&w.text).plain(format!(" {} this {noun}", w.verb("gets", "get")));
                true
            }
            None => {
                let one = matches!(set.iter().next(), Some(k) if set.len() == 1 && k.contains('/'));
                let text = if one { format!("Only {}", who.text) } else { cap(&who.text) };
                say = say.strong(text).plain(format!(" {} this {noun}", who.verb("gets", "get")));
                if who.nobody() {
                    say = say.plain(if picked.nobody() { " yet" } else { " now" });
                }
                !who.nobody()
            }
        };
        if some {
            if let Some(roles) = roles_text(item.audience) {
                say = say.plain(", for ").strong(roles).plain(" only");
            }
            // A folder of an environment says where it is already.
            if only.is_none_or(|i| rules[i].0.env.is_none()) {
                say = match places.as_slice() {
                    [RunPlace::ThisPc] => say.plain(", on ").strong("This PC").plain(" only"),
                    [RunPlace::Environments] => say.plain(", in ").strong("environments").plain(" only"),
                    _ => say,
                };
            }
        }
        say = say.plain(".");
        for (i, (f, w)) in rules.iter().enumerate() {
            if only == Some(i) {
                continue;
            }
            let place = |say: Say| match &f.env {
                Some(env) => say.strong(&f.label).plain(" folder in ").strong(visible(env)),
                None => say.strong(&f.label).plain(" folder"),
            };
            say = if w.nobody() {
                place(say.plain(" Not in the ")).plain(".")
            } else {
                place(say.plain(" In the ")).plain(": ").strong(&w.text).plain(".")
            };
        }
        for i in self.instead(item) {
            say = say.plain(" ").then(self.instead_said(item, &i));
        }
        if !some
            && self.unknown_rules(item)
            && let Some(unread) = self.unread_said("folder rules")
        {
            say = say.plain(" ").mark(Mark::Warn, unread);
        }
        say
    }

    /// The same in a few words, for the list.
    pub fn short(&self, item: &Item) -> String {
        if let Some(problem) = &item.problem {
            return format!("Nobody · {}", trimmed(&visible(problem)));
        }
        let (set, places) = self.real(item);
        let who = self.who(&set, &self.keys(&places));
        let rules = self.told_rules(item);
        let only = rules.iter().position(|(_, w)| who.nobody() && !w.nobody());
        let mut parts = vec![match only {
            Some(i) => format!("{}, in {} only", cap(&brief(&rules[i].1.text)), rules[i].0.named()),
            None => cap(&brief(&who.text)),
        }];
        if only.is_none() && who.nobody() && self.unknown_rules(item) {
            let one = self.unread.len() == 1;
            parts.push(if one { format!("{} not known", visible(&self.unread[0].0)) } else { "some environments not known".into() });
        }
        parts.extend(roles_text(item.audience).map(|r| format!("{r} only")));
        if places.len() == 1 && !who.nobody() {
            parts.push(if places[0] == RunPlace::ThisPc { "This PC only" } else { "environments only" }.into());
        }
        for i in self.instead(item) {
            if i.part && places.len() > 1 {
                let at = i.spot.on();
                parts.push(format!("not {} {}{}", brief(&self.instead_who(&i).text), at[..1].to_lowercase(), &at[1..]));
            }
        }
        for (i, (f, w)) in rules.iter().enumerate() {
            if only != Some(i) {
                parts.push(format!("{} in {}", if w.nobody() { "not" } else { "different" }, f.named()));
            }
        }
        parts.join(" · ")
    }

    /// The file an account reads where this one is not what it gets, beside
    /// its box.
    pub fn reads(&self, item: &Item, key: &str) -> Option<String> {
        if item.kind != Kind::Main || !key.contains('/') {
            return None;
        }
        let on = self.tick(item, key) == Tick::On;
        for place in item.places() {
            for spot in self.spots(key, place) {
                let held = if self.chosen(item, key, place) { self.held_at(item, key, spot) } else { self.read_at(key, spot) };
                let text = match held {
                    None | Some(Held::Nothing) => continue,
                    Some(Held::Own | Held::Override) => "reads its own file".into(),
                    Some(Held::File(name)) => format!("reads {name}"),
                    Some(Held::Gone(name)) => format!("set to {name}, which is gone"),
                    Some(Held::Coming) => "being laid out".into(),
                    Some(Held::Failed(_)) => "not written there".into(),
                };
                let at = spot.on();
                return Some(if on { format!("{text} {}{}", at[..1].to_lowercase(), &at[1..]) } else { text });
            }
        }
        None
    }

    /// What an account reads at `spot`, as another file sees it.
    fn read_at(&self, key: &str, spot: Spot<'_>) -> Option<Held> {
        let scope = scope_of(key);
        let o = match spot {
            Spot::Pc => Some(&self.pc),
            Spot::Env(name) => self.overview(Some(name)),
            Spot::Envs => None,
        };
        if let (Some(o), Scope::Account(a)) = (o, &scope)
            && let Some(own) = self.own_file(o, a)
        {
            return Some(own);
        }
        match file_from(&self.pc, &scope, spot.place()) {
            Some((_, AccountFile::File(name))) => Some(Held::File(name)),
            Some((_, AccountFile::None)) => None,
            None => missing_at(&self.pc, &scope, spot.place()).map(|file| Held::Gone(file.label().into())),
        }
    }

    /// Why some boxes have a dash, and the accounts whose own file is it.
    pub fn dash_note(&self, item: &Item) -> Option<(String, Vec<AccountRef>)> {
        let used: Vec<_> = item.places().collect();
        let dashed: Vec<_> = self.keys(&used).into_iter().filter(|k| self.tick(item, k) == Tick::Dash).collect();
        if dashed.is_empty() {
            return None;
        }
        if item.problem.is_some() {
            return Some((format!("A dash: chosen, but not getting it until the {} is put right.", item.noun()), Vec::new()));
        }
        let groups = self.instead(item);
        let mut held = groups.iter().filter(|i| !i.part).peekable();
        if held.peek().is_some() && held.all(|i| i.held == Held::Coming) {
            return Some(("A dash: chosen, and its copy is being laid out.".into(), Vec::new()));
        }
        let of = |held: fn(&Held) -> bool| groups.iter().filter(|i| held(&i.held) && !i.part).collect::<Vec<_>>();
        let own = of(|h| *h == Held::Own);
        let mut text =
            if item.kind == Kind::Main { "A dash: chosen, but reading another file." } else { "A dash: chosen, but not getting it." }
                .to_owned();
        let mut accounts = Vec::new();
        if !own.is_empty() {
            let keys: Vec<_> = own.iter().flat_map(|i| i.keys.clone()).collect::<Boxes>().into_iter().collect();
            let what = if item.kind == Kind::Main { "file" } else { "skill" };
            text.push_str(&format!(
                " Luna never changes an account's own {what}. Move it away and {} {} this one.",
                list(&keys),
                if keys.len() > 1 { "get" } else { "gets" }
            ));
            let here = own.iter().filter(|i| i.spot == Spot::Pc).flat_map(|i| &i.keys);
            accounts = here.filter_map(|k| if let Scope::Account(a) = scope_of(k) { Some(a) } else { None }).collect();
        }
        if !of(|h| *h == Held::Override).is_empty() {
            text.push_str(" Codex reads AGENTS.override.md before the file Luna writes.");
        }
        if !of(|h| matches!(h, Held::File(_))).is_empty() {
            text.push_str(" A file for one place goes before a file for both.");
        }
        Some((text, accounts))
    }
}

/// Accounts that do not get what is chosen for them, for one reason.
struct Instead<'a> {
    spot: Spot<'a>,
    held: Held,
    cli: Option<Provider>,
    keys: Vec<String>,
    /// They get it somewhere else.
    part: bool,
}

/// The kinds of session in words, where not all of them get it.
pub(super) fn roles_text(a: Audience) -> Option<String> {
    (!a.every()).then(|| list(&Role::ALL.into_iter().filter(|r| a.has(*r)).map(|r| r.label().to_lowercase()).collect::<Vec<_>>()))
}

/// Without the full stop its sentence gives it.
fn trimmed(text: &str) -> &str {
    text.trim_end().trim_end_matches('.')
}

/// Who reads one of Luna's texts.
pub(super) fn system_who(name: &str) -> &'static str {
    match name {
        "role-lead" => "Every lead",
        "role-helper" => "Every helper",
        "note" => "Every lead and helper, after each task",
        "environment" => "Every session in an environment",
        _ => "Sessions, when they need it",
    }
}

pub(super) fn system_sentence(s: &SystemText) -> Say {
    let who = match s.name.as_str() {
        "note" => Say::default().strong("Every lead and helper").plain(" reads this text after each task."),
        "environment" => Say::default().strong("Every session in an environment").plain(" reads this text."),
        "role-lead" | "role-helper" => Say::default().strong(system_who(&s.name)).plain(" reads this text."),
        _ => Say::default().plain("Luna gives sessions this text when they need it."),
    };
    match s.state.as_str() {
        "library" => who.plain(" It is ").strong("your version").plain("."),
        "broken" => {
            let why = s.problem.as_deref().unwrap_or("it will not do");
            who.plain(" Your version cannot be used: ").mark(Mark::Bad, trimmed(&visible(why))).plain(". Luna's own is read until it can.")
        }
        _ => who.plain(" It is ").strong("Luna's own version").plain("."),
    }
}

/// The session **Check a session** is asked about.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ask {
    pub account: AccountRef,
    pub role: Role,
    /// The environment by its name; None: This PC.
    pub env: Option<String>,
    /// A listed folder's path; None: any other folder.
    pub folder: Option<String>,
}

/// Whether the session gets something, why, and the folder whose choice
/// decided.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Verdict {
    pub gets: bool,
    pub why: String,
    pub folder: Option<String>,
}

impl World {
    fn spot<'a>(&'a self, q: &'a Ask) -> Spot<'a> {
        q.env.as_deref().map_or(Spot::Pc, Spot::Env)
    }

    /// The file of its own the session's account reads there.
    pub fn session_own_file(&self, q: &Ask) -> Option<&'static str> {
        match self.own_file(self.overview(q.env.as_deref())?, &q.account)? {
            Held::Override => Some("AGENTS.override.md"),
            _ => Some(main_name(q.account.provider)),
        }
    }

    pub fn verdict(&self, item: &Item, q: &Ask) -> Verdict {
        let spot = self.spot(q);
        let (place, key) = (spot.place(), q.account.key());
        let no = |why: String| Verdict { gets: false, why, folder: None };
        let yes = |why: String| Verdict { gets: true, why, folder: None };
        let Some(o) = self.overview(q.env.as_deref()) else { return no("The environment does not answer".into()) };
        if let Some(problem) = &item.problem {
            return no(format!("{}, so no session gets it", trimmed(&visible(problem))));
        }
        if !item.runs_on.takes(place) {
            return no(if place == RunPlace::ThisPc { "For environments only" } else { "For This PC only" }.into());
        }
        if !item.audience.has(q.role) {
            return no(format!("For {} only", roles_text(item.audience).unwrap_or_default()));
        }
        let picked = q.folder.as_ref().and_then(|p| o.folders.iter().find(|f| f.path == *p));
        let rule = picked.filter(|_| item.kind == Kind::Skill).and_then(|f| setting_folder(o, Some(f), &item.name));
        let held = |given: Verdict| {
            if item.kind != Kind::Skill {
                return given;
            }
            let paused = o.source_problem.is_some() || o.removal_confirmation.is_some();
            let why = match skill_copy(o, picked, &q.account, &item.name).map(copy_held) {
                Some(None) => return given,
                Some(Some(Held::Own)) => "it has a skill of its own with this name".into(),
                // A pass comes before each session's start.
                Some(Some(Held::Coming)) => {
                    return Verdict { why: format!("{}. Its copy is being laid out", given.why), ..given };
                }
                Some(Some(Held::Failed(why))) => visible(&why),
                // Claude Code's folder skills are made as the session starts.
                _ if !paused => return given,
                _ => "Luna writes no copies until the library is put right".into(),
            };
            Verdict { gets: false, why: format!("{}, but {}", given.why, trimmed(&why)), folder: given.folder }
        };
        if let Some((f, current)) = rule.zip(picked) {
            let reach = &f.skills[&item.name];
            let mut at = format!("the {} folder", folder_label(&o.folders, f));
            if f.path != current.path {
                at.push_str(&format!(", which holds {}", folder_label(&o.folders, current)));
            }
            let on = reach_from(reach, &Scope::Account(q.account.clone())).is_some_and(|(_, on)| on);
            let given = Verdict {
                gets: on,
                why: match on {
                    true => format!("Given in {at}"),
                    false if self.folder_who(reach, q.env.as_deref()).nobody() => format!("Kept out of {at}"),
                    false => format!("Not given to {key} in {at}"),
                },
                folder: Some(f.path.clone()),
            };
            return if on { held(given) } else { given };
        }
        if !self.chosen(item, &key, place) {
            let rules = self.rules(item);
            let nobody = self.picked(item).is_empty() && rules.iter().all(|(_, who)| who.nobody());
            let mut elsewhere: Vec<_> = rules
                .into_iter()
                .filter(|(f, _)| f.own.as_ref().is_some_and(|r| self.folder_boxes(r, f.env.as_deref()).contains(&key)))
                .map(|(f, _)| f)
                .collect();
            // A folder of another place is named only where none here gives it.
            if elsewhere.iter().any(|f| f.env == q.env) {
                elsewhere.retain(|f| f.env == q.env);
            }
            let elsewhere: Vec<_> = elsewhere
                .into_iter()
                .map(|f| match &f.env {
                    env if *env == q.env => format!("the {} folder", f.label),
                    Some(env) => format!("the {} folder in {}", f.label, visible(env)),
                    None => format!("the {} folder on This PC", f.label),
                })
                .collect();
            return no(match elsewhere.len() {
                0 if nobody => "Not given to anyone yet".into(),
                0 => format!("Not given to {key}"),
                _ => format!("Only in {}", list(&elsewhere)),
            });
        }
        let file = main_name(q.account.provider);
        if item.kind == Kind::Main {
            return match self.held_at(item, &key, spot) {
                None => yes(format!("The main file ({file}) of {key}")),
                Some(Held::Coming) => yes(format!("The main file ({file}) of {key}. Its copy is being laid out")),
                Some(Held::Own) => no(format!("{key} reads its own {file} instead")),
                Some(Held::Override) => no(format!("{key} reads AGENTS.override.md instead")),
                Some(Held::File(name)) => no(format!("{key} reads {name} here: a file for one place goes first")),
                Some(Held::Gone(name)) => no(format!("{key} is set to {name}, which is no longer in the library")),
                Some(Held::Nothing) => no(format!("{key} is set to read none")),
                Some(Held::Failed(why)) => no(format!("Given to {key}, but {}", trimmed(&visible(&why)))),
            };
        }
        if item.kind == Kind::Added {
            let problem = o.role_problems.iter().find(|p| p.entry == item.name && p.account == key && p.role == q.role);
            if let Some(p) = problem {
                return no(format!("The account's config may keep it out: {}", trimmed(&visible(&p.message))));
            }
            if o.source_problem.is_some() || o.removal_confirmation.as_ref().is_some_and(|p| p.replacement) {
                return no("No session gets it until the library is put right".into());
            }
        }
        let on = self.picked(item);
        let who = self.who(&on, &self.keys(&[place]));
        let mut why = match who.text.as_str() {
            "everyone" => "Given to every account".into(),
            text if text.starts_with("every ") && !who.many && !text.contains(" except ") => format!("Given to {text}"),
            _ => format!("Given to {key}"),
        };
        if item.kind == Kind::Added && q.account.provider == Provider::Codex {
            why.push_str(", unless the project's own Codex config keeps it out");
        }
        held(yes(why))
    }

    /// One of Luna's texts for that session; None: it is not for such a one.
    pub fn system_verdict(&self, s: &SystemText, q: &Ask) -> Option<Verdict> {
        let reads = match s.name.as_str() {
            "role-lead" => q.role == Role::Lead,
            "role-helper" => q.role == Role::Helper,
            "note" => q.role != Role::Chat,
            "environment" => q.env.is_some(),
            _ => false,
        };
        let why = if s.state == "library" { "Your version" } else { "Luna's own version" };
        reads.then(|| Verdict { gets: true, why: why.into(), folder: None })
    }

    /// What else to know before the answer is taken for granted.
    pub fn session_note(&self, q: &Ask) -> Option<&'static str> {
        let o = self.overview(q.env.as_deref())?;
        let folder = q.folder.as_ref().and_then(|p| o.folders.iter().find(|f| f.path == *p));
        if o.source_problem.is_some() || o.removal_confirmation.is_some() {
            Some("The library is paused, so the copies in the accounts may be older than this.")
        } else if folder.is_some_and(|f| f.ignored) {
            Some("This folder's choices are not used: its path leads outside ~/projects.")
        } else if folder.is_some_and(|f| f.checked == Some(false) || f.parents_checked == Some(false)) {
            Some("The folder could not be checked. This goes by what is saved for it.")
        } else if folder.is_some_and(|f| !f.found) {
            Some("The folder is not there now. This goes by what is saved for it.")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::demo;
    use serde_json::{Value, json};

    fn read(o: Value) -> Overview {
        serde_json::from_value(o).unwrap()
    }

    /// The design's example library, changed by `f` on This PC and in the
    /// environment that answers.
    fn world(f: impl FnOnce(&mut Value, &mut Value)) -> World {
        let (mut pc, mut env) = (demo::overview(false), demo::overview(true));
        f(&mut pc, &mut env);
        let pc = read(pc);
        let o = read(env).placed_by(&pc);
        World::new(pc, vec![Env { name: demo::ENV.into(), o }], Vec::new())
    }

    fn skill(w: &World, name: &str) -> Item {
        w.item(&Entry::Skill(name.into())).unwrap()
    }

    fn file(w: &World, name: &str) -> Item {
        w.item(&Entry::Instructions(name.into())).unwrap()
    }

    fn ask(account: &str, env: Option<&str>, folder: Option<&str>) -> Ask {
        let Scope::Account(account) = scope_of(account) else { panic!("{account}") };
        Ask { account, role: Role::Chat, env: env.map(str::to_owned), folder: folder.map(str::to_owned) }
    }

    fn reach_of<'a>(o: &'a mut Value, name: &str) -> &'a mut Value {
        let list = o["skills"].as_array_mut().unwrap();
        &mut list.iter_mut().find(|s| s["name"] == name).unwrap()["accounts"]
    }

    const SHOP: &str = "E:\\Projects\\shop";
    const LEGACY: &str = "E:\\Projects\\shop\\legacy";
    const GUEST_SHOP: &str = "/home/agent/projects/shop";

    #[test]
    fn a_page_says_who_gets_it_in_a_sentence() {
        let w = world(|_, _| {});
        let said = |item: Item| w.sentence(&item).text;
        assert_eq!(said(skill(&w, "commit-message")), "Everyone gets this skill.");
        assert_eq!(said(skill(&w, "release")), "Only claude/work gets this skill. Not in the luna folder.");
        assert_eq!(
            said(skill(&w, "codex-patterns")),
            "Every Codex account gets this skill. Not in the shop folder. In the shop\\legacy folder: every Codex account."
        );
        assert_eq!(said(skill(&w, "sql-migrations")), "Only in the shop folder: everyone gets this skill.");
        assert_eq!(
            said(skill(&w, "draft-notes")),
            "Nobody gets this skill: It has no SKILL.md file. Once that is put right, everyone gets it."
        );
        assert_eq!(said(file(&w, "helper-brief")), "Everyone gets this file, for helpers only.");
        assert_eq!(
            said(file(&w, "pc-rules")),
            "Everyone except claude/lab gets this file, on This PC only. claude/lab reads its own CLAUDE.md instead."
        );
    }

    /// A dash is what is chosen and does not arrive, never what a session
    /// would get.
    #[test]
    fn a_tick_is_what_arrives() {
        let w = world(|_, _| {});
        let main = file(&w, "pc-rules");
        assert_eq!(w.tick(&main, "claude/work"), Tick::On);
        assert_eq!(w.tick(&main, "claude/lab"), Tick::Dash);
        assert_eq!(w.tick(&skill(&w, "draft-notes"), "claude/work"), Tick::Dash);
        assert_eq!(w.tick(&skill(&w, "release"), "claude/home"), Tick::Off);
    }

    /// A copy on its way is no fault: the page says so, and a session, whose
    /// start waits for a pass, gets it. One missing for no known reason is.
    #[test]
    fn a_copy_on_its_way_is_told_from_one_that_is_not_there() {
        let with = |due: bool| {
            world(|_, env| {
                for place in env["places"].as_array_mut().unwrap().iter_mut().filter(|p| p["target"]["name"] == "box") {
                    (place["status"], place["due"]) = (json!("missing"), json!(due));
                }
            })
        };
        for (due, page, answer) in [
            (true, "does not have it yet: its copy is being laid out.", "Its copy is being laid out"),
            (false, "does not have it: its copy is not there.", "but its copy is not there"),
        ] {
            let w = with(due);
            for item in [skill(&w, "deploy-staging"), file(&w, "container-rules")] {
                assert!(w.sentence(&item).text.contains(page), "{}", w.sentence(&item).text);
                let verdict = w.verdict(&item, &ask("claude/box", Some(demo::ENV), None));
                assert_eq!(verdict.gets, due, "{verdict:?}");
                assert!(verdict.why.ends_with(answer), "{verdict:?}");
                let note = w.dash_note(&item).unwrap().0;
                assert_eq!(note == "A dash: chosen, and its copy is being laid out.", due, "{note}");
            }
        }
    }

    /// What only a folder of an environment gives names both; a folder that
    /// keeps it out is no such one; and an environment that cannot be asked
    /// is told apart from one with no choice.
    #[test]
    fn a_skill_that_only_an_environments_folder_gives_says_where() {
        let alone = |o: &mut Value| o["folders"] = json!([]);
        let w = world(|pc, env| {
            alone(pc);
            env["folders"][0]["skills"] = json!({ "sql-migrations": ["claude/box"] });
        });
        let item = skill(&w, "sql-migrations");
        assert_eq!(w.sentence(&item).text, "Only in the shop folder in dev-box: claude/box gets this skill.");
        assert!(w.short(&item).contains("shop"), "{}", w.short(&item));
        let verdict = w.verdict(&item, &ask("claude/box", Some(demo::ENV), Some(GUEST_SHOP)));
        assert_eq!((verdict.gets, verdict.folder.as_deref()), (true, Some(GUEST_SHOP)));

        // Asked of another place, or of an account it does not go to.
        let why = |key, env| w.verdict(&item, &ask(key, env, None)).why;
        assert_eq!(why("claude/box", Some(demo::ENV)), "Only in the shop folder");
        assert_eq!(why("claude/work", None), "Not given to claude/work");
        let everyone = world(|_, _| {});
        let why = |env| everyone.verdict(&skill(&everyone, "sql-migrations"), &ask("claude/work", env, None)).why;
        assert_eq!(why(Some(demo::ENV)), "Only in the shop folder on This PC");

        let none = world(|pc, _| alone(pc));
        assert_eq!(none.verdict(&skill(&none, "sql-migrations"), &ask("claude/work", None, None)).why, "Not given to anyone yet");
        assert_eq!(none.sentence(&skill(&none, "sql-migrations")).text, "Nobody gets this skill yet.");
        let kept = world(|pc, env| {
            alone(pc);
            env["folders"][0]["skills"] = json!({ "sql-migrations": [] });
        });
        assert!(kept.sentence(&skill(&kept, "sql-migrations")).text.starts_with("Nobody gets this skill"));

        let mut unread = none.clone();
        unread.unread.push((demo::STOPPED.into(), "is stopped"));
        let said = unread.sentence(&skill(&unread, "sql-migrations")).text;
        assert_eq!(said, "Nobody gets this skill yet. ci is stopped, so its folder rules are not known.");
        // One that is not for environments has nothing to do with theirs.
        assert_eq!(unread.sentence(&file(&unread, "pc-rules")).text, none.sentence(&file(&none, "pc-rules")).text);
    }

    #[test]
    fn the_closest_folder_decides_and_an_empty_choice_keeps_out() {
        let w = world(|_, _| {});
        let item = skill(&w, "codex-patterns");
        let on = |folder| w.verdict(&item, &ask("codex/main", None, folder));
        assert!(on(None).gets);
        let shop = on(Some(SHOP));
        assert_eq!((shop.gets, shop.why.as_str(), shop.folder.as_deref()), (false, "Kept out of the shop folder", Some(SHOP)));
        assert_eq!((on(Some(LEGACY)).gets, on(Some(LEGACY)).folder.as_deref()), (true, Some(LEGACY)));
        // The outer one decides for a skill the inner one says nothing of.
        let sql = w.verdict(&skill(&w, "sql-migrations"), &ask("claude/work", None, Some(LEGACY)));
        assert_eq!(
            (sql.gets, sql.why.as_str(), sql.folder.as_deref()),
            (true, "Given in the shop folder, which holds shop\\legacy", Some(SHOP))
        );
        assert_eq!(w.verdict(&skill(&w, "sql-migrations"), &ask("claude/work", None, None)).why, "Only in the shop folder");
    }

    /// The place comes before a folder's choice, and before the account's.
    #[test]
    fn the_place_comes_before_every_choice() {
        let w = world(|pc, _| {
            pc["folders"][1]["skills"] = json!({ "deploy-staging": ["all"] });
            *reach_of(pc, "deploy-staging") = json!(["all"]);
        });
        let item = skill(&w, "deploy-staging");
        for folder in [None, Some(SHOP)] {
            let no = w.verdict(&item, &ask("claude/work", None, folder));
            assert_eq!((no.gets, no.why.as_str()), (false, "For environments only"));
        }
        assert!(w.verdict(&item, &ask("claude/work", Some(demo::ENV), None)).gets);
    }

    /// A folder's choice that changes nothing is not told as a difference; the
    /// same choice inside a folder that differs is one.
    #[test]
    fn a_folder_choice_equal_to_elsewhere_is_not_different() {
        let with = |shop: Value, legacy: Value| {
            let w = world(|pc, env| {
                *reach_of(pc, "release") = json!(["all"]);
                env["folders"] = json!([]);
                for f in pc["folders"].as_array_mut().unwrap() {
                    let path = f["path"].as_str().unwrap().to_owned();
                    f["skills"] = match path.as_str() {
                        SHOP => shop.clone(),
                        LEGACY => legacy.clone(),
                        _ => json!({}),
                    };
                }
            });
            let item = skill(&w, "release");
            (w.sentence(&item).text, w.short(&item))
        };
        let all = json!({ "release": ["claude", "codex"] });
        assert_eq!(with(all.clone(), json!({})), ("Everyone gets this skill.".into(), "Everyone".into()));
        assert_eq!(with(all.clone(), all.clone()).1, "Everyone");
        let (said, short) = with(json!({ "release": [] }), all);
        assert_eq!(said, "Everyone gets this skill. Not in the shop folder. In the shop\\legacy folder: everyone.");
        assert_eq!(short, "Everyone · not in shop · different in shop\\legacy");
    }

    /// A copy that failed is the account's and the folder's it is for, and
    /// no other's.
    #[test]
    fn a_failed_copy_holds_back_only_its_own_account_and_folder() {
        let w = world(|pc, _| {
            for place in pc["places"].as_array_mut().unwrap() {
                let at = &place["target"];
                if place["skill"] == "sql-migrations" && at["name"] == "home" || place["skill"] == "commit-message" && at["name"] == "home"
                {
                    place["status"] = json!("failed");
                    place["problem"] = json!("The disk is full.");
                }
            }
        });
        let everywhere = skill(&w, "commit-message");
        assert_eq!((w.tick(&everywhere, "claude/home"), w.tick(&everywhere, "claude/lab")), (Tick::Dash, Tick::On));
        let no = w.verdict(&everywhere, &ask("claude/home", None, None));
        assert!(!no.gets && no.why.contains("The disk is full"), "{}", no.why);
        let sql = skill(&w, "sql-migrations");
        assert!(!w.verdict(&sql, &ask("claude/home", None, Some(SHOP))).gets);
        assert!(w.verdict(&sql, &ask("claude/lab", None, Some(SHOP))).gets);
    }

    /// A chosen file that is gone is passed over for the next wider choice, and
    /// where there is none nobody reads anything there. The core's own rule is
    /// in a crate built on this one; its test is
    /// `a_missing_file_for_one_place_is_named_in_the_overview`.
    #[test]
    fn a_missing_main_file_gives_way_as_it_does_in_the_core() {
        let gone = |accounts: &[&str]| {
            json!([{ "name": "old-rules", "description": "", "accounts": accounts, "audience": "every", "runsOn": "thisPc",
                     "perSession": false, "problem": null, "bytes": 0 }])
        };
        let w = world(|pc, _| {
            pc["missingInstructions"] = gone(&["claude/work"]);
            for file in pc["instructions"].as_array_mut().unwrap().iter_mut().filter(|i| i["name"] == "pc-rules") {
                file["runsOn"] = json!("both");
            }
        });
        let main = file(&w, "pc-rules");
        assert_eq!(w.tick(&main, "claude/work"), Tick::On, "{:?}", main.reach);
        assert!(w.verdict(&main, &ask("claude/work", None, None)).gets);
        // At the same closeness it keeps the place from the other file.
        let w = world(|pc, _| {
            pc["missingInstructions"] = gone(&["all"]);
            for file in pc["instructions"].as_array_mut().unwrap().iter_mut().filter(|i| i["name"] == "pc-rules") {
                file["runsOn"] = json!("both");
            }
        });
        let main = file(&w, "pc-rules");
        let no = w.verdict(&main, &ask("claude/work", None, None));
        assert_eq!((no.gets, no.why.as_str()), (false, "claude/work is set to old-rules, which is no longer in the library"));
        assert!(w.sentence(&main).text.contains("old-rules, which is no longer in the library"), "{}", w.sentence(&main).text);
    }

    /// "New accounts" turned over keeps the accounts Luna knows; those of an
    /// environment that was not read it cannot, and the row says so.
    #[test]
    fn new_accounts_says_whose_accounts_it_does_not_know() {
        let mut w = world(|_, _| {});
        let skill_note = |w: &World| w.new_note(&skill(w, "commit-message"));
        assert_eq!(skill_note(&w), None);
        w.unread.push((demo::STOPPED.into(), "is stopped"));
        assert_eq!(
            skill_note(&w).as_deref(),
            Some("ci is stopped, so accounts that only ci has are not shown. They go by “new accounts” and change with it.")
        );
        assert_eq!(w.new_note(&file(&w, "pc-rules")), None, "for This PC only");
        w.unread.push(("lab".into(), "is connecting"));
        assert!(skill_note(&w).unwrap().starts_with("ci and lab do not answer now, so accounts that only they have"));
    }

    #[test]
    fn names_are_listed_as_a_person_would() {
        let of = |names: &[&str]| list(&names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>());
        assert_eq!([of(&["a"]), of(&["a", "b"]), of(&["a", "b", "c"])], ["a", "a and b", "a, b and c"]);
    }
}
