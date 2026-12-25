//! What a click on an account's box writes. Only that box may change, for
//! every account Luna knows, whether the screen shows it or not: so a choice
//! is never written back from what the screen shows, and a wider choice that
//! would let something else through is answered by name.

use super::gets::{Boxes, Item, Kind, World, list, scope_of};
use super::placement::{AccountFile, Scope, account_files, change_reach, closest_files, file_from, reach_at, reach_from};
use super::{ALL, Entry, Library, Overview, RunPlace, RunsOn, tidy};
use crate::kit::text::visible;
use crate::panels::Provider;
use gpui::{Context, Task};
use std::collections::{BTreeSet, VecDeque};

/// One command behind a click.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Write {
    /// The whole choice of a skill, or of instructions for some roles.
    Reach(Entry, Vec<String>),
    /// One scope's main file, or none (`choose_account_file`).
    Choose { file: AccountFile, scope: Scope, chosen: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Click {
    /// A box, by its key: an account's, or a CLI's new ones.
    One(String),
    All,
    None,
}

fn on(reach: &[String], key: &str) -> bool {
    reach_from(reach, &scope_of(key)).is_some_and(|(_, on)| on)
}

fn named(reach: &[String], key: &str) -> bool {
    reach_at(reach, &scope_of(key)).is_some()
}

/// A reach with one box turned to `to`.
fn turned(reach: &[String], key: &str, to: bool) -> Vec<String> {
    let scope = scope_of(key);
    let without = change_reach(reach, &scope, None);
    if on(&without, key) == to { without } else { change_reach(reach, &scope, Some(to)) }
}

/// A reach after `click`; `accounts` are all the accounts Luna knows.
pub(super) fn reach_after(reach: &[String], accounts: &[String], click: &Click) -> Vec<String> {
    let key = match click {
        Click::All => return vec![ALL.into()],
        Click::None => return Vec::new(),
        Click::One(key) => key,
    };
    let to = !on(reach, key);
    let mut next = reach.to_vec();
    if !key.contains('/') {
        // This changes the choice for the whole CLI: each account that would
        // follow it is written by name first.
        let after = turned(reach, key, to);
        for a in accounts.iter().filter(|a| scope_of(a).provider() == scope_of(key).provider() && !named(reach, a)) {
            if on(&after, a) != on(reach, a) {
                next = change_reach(&next, &scope_of(a), Some(on(reach, a)));
            }
        }
    }
    shortest(tidy(turned(&next, key, to)), accounts)
}

/// A reach without the names that change nothing: each goes by the wider
/// choice as well. An account Luna does not know keeps its name, for no later
/// click could write it back.
fn shortest(mut reach: Vec<String>, accounts: &[String]) -> Vec<String> {
    for key in accounts.iter().cloned().chain(Provider::ALL.map(|p| p.key().to_owned())) {
        let without = change_reach(&reach, &scope_of(&key), None);
        if on(&without, &key) == on(&reach, &key) {
            reach = without;
        }
    }
    reach
}

/// The reach that has exactly `boxes` on, of all the boxes there are.
pub(super) fn reach_of(boxes: &Boxes, accounts: &[String]) -> Vec<String> {
    if Provider::ALL.iter().all(|p| boxes.contains(p.key())) && accounts.iter().all(|a| boxes.contains(a)) {
        return vec![ALL.into()];
    }
    let mut reach: Vec<String> = Provider::ALL.iter().map(|p| p.key().to_owned()).filter(|k| boxes.contains(k)).collect();
    for a in accounts {
        reach = turned(&reach, a, boxes.contains(a));
    }
    tidy(reach)
}

fn meets(a: RunsOn, b: RunsOn) -> bool {
    a == RunsOn::Both || b == RunsOn::Both || a == b
}

/// What the core does with `Write::Choose` (library/reach.rs
/// `choose_instructions`), to see what a click still has to answer. The core
/// is built on this crate, so its own function cannot be called here.
fn choose(o: &mut Overview, file: &AccountFile, scope: &Scope, chosen: bool) {
    let key = scope.key();
    let runs_on = file.runs_on(o);
    let mut files: Vec<_> = o.instructions.iter_mut().chain(&mut o.missing_instructions).filter(|i| !i.per_session).collect();
    let mine = |name: &str| file.name() == Some(name);
    let elsewhere = files.iter().any(|i| chosen && !mine(&i.name) && i.accounts.contains(&key) && !meets(i.runs_on, runs_on));
    let takes = |from: RunsOn| runs_on == RunsOn::Both || from == runs_on || from == RunsOn::Both && elsewhere;
    for i in &mut files {
        if mine(&i.name) || chosen && takes(i.runs_on) {
            i.accounts.retain(|r| *r != key);
        }
        if mine(&i.name) && chosen {
            i.accounts.push(key.clone());
        }
    }
    if file.name().is_none() || chosen && takes(RunsOn::Both) {
        o.no_instructions.retain(|r| *r != key);
    }
    if file.name().is_none() && chosen {
        o.no_instructions.push(key);
    }
}

/// What a scope goes by: the file read in each place, and the files whose box
/// is on for it, which another may keep from being read.
#[derive(Clone, Debug, PartialEq)]
struct Stand {
    reads: [Option<String>; 2],
    boxes: BTreeSet<String>,
}

/// The writes of one click on a main file, each tried on a copy first.
#[derive(Clone)]
struct Trial {
    o: Overview,
    writes: Vec<Write>,
}

impl Trial {
    /// Of the overview only what a choice of main files goes by.
    fn new(o: &Overview) -> Trial {
        let o = Overview {
            instructions: o.instructions.iter().filter(|i| !i.per_session).cloned().collect(),
            missing_instructions: o.missing_instructions.clone(),
            no_instructions: o.no_instructions.clone(),
            ..Default::default()
        };
        Trial { o, writes: Vec::new() }
    }

    fn choose(&mut self, file: AccountFile, scope: &Scope, chosen: bool) {
        choose(&mut self.o, &file, scope, chosen);
        self.writes.push(Write::Choose { file, scope: scope.clone(), chosen });
    }

    fn run(&mut self, writes: &[Write]) {
        for write in writes {
            if let Write::Choose { file, scope, chosen } = write {
                self.choose(file.clone(), scope, *chosen);
            }
        }
    }

    /// The choice of `scope` in each place.
    fn standing(&self, scope: &Scope) -> [Option<AccountFile>; 2] {
        RunPlace::ALL.map(|p| file_from(&self.o, scope, p).map(|(_, f)| f))
    }

    fn stand(&self, scope: &Scope) -> Stand {
        let boxes = self.o.instructions.iter().map(|i| &i.name).filter(|n| RunPlace::ALL.into_iter().any(|p| self.chosen(n, scope, p)));
        Stand { reads: self.standing(scope).map(|f| f?.name().map(str::to_owned)), boxes: boxes.cloned().collect() }
    }

    /// Chosen for `scope` at `place`, even where another goes first.
    fn chosen(&self, name: &str, scope: &Scope, place: RunPlace) -> bool {
        let is = |f: &AccountFile| f.name() == Some(name);
        closest_files(&self.o, scope, place).iter().any(is) || file_from(&self.o, scope, place).is_some_and(|(_, f)| is(&f))
    }

    /// Writes into `scope` by name what it is to read. Where that is nothing it
    /// is None: no choice at all would let a wider one through.
    fn pin(&mut self, scope: &Scope, reads: &[Option<String>; 2]) {
        // One for both places first: it takes back the other place, which
        // the one for a single place then has again.
        let mut files: Vec<AccountFile> = Vec::new();
        if reads.iter().any(Option::is_none) {
            files.push(AccountFile::None);
        }
        for f in reads.iter().flatten().cloned().map(AccountFile::File) {
            if !files.contains(&f) {
                files.push(f);
            }
        }
        files.sort_by_key(|f| f.runs_on(&self.o) != RunsOn::Both);
        for f in files {
            self.choose(f, scope, true);
        }
    }

    /// Makes `scope` go by `want` once `then`, the writes of another scope, are
    /// made: as it is, by name, or by any choice of its own that does. No
    /// choice says that a file for both places is read in one of them alone,
    /// which only a missing file brings about, or keeps one for both beside
    /// a file for each place. Then what is read goes before the boxes, and
    /// `beside` tells the rest. `gone` is to lose its box in any case.
    fn settle(&mut self, scope: &Scope, want: &Stand, then: &[Write], gone: Option<&str>) {
        let end = |t: &Trial| {
            let mut t = t.clone();
            t.run(then);
            t.stand(scope)
        };
        let mut by_name = self.clone();
        by_name.pin(scope, &want.reads);
        let mut files: Vec<_> = want.reads.iter().flatten().chain(&want.boxes).cloned().map(AccountFile::File).collect();
        // A missing file holds its place against one for both.
        files.extend(scope.ancestors().flat_map(|s| account_files(&self.o, &s)).filter(|f| f.missing(&self.o)));
        files.push(AccountFile::None);
        let mut tried: Vec<Vec<AccountFile>> = Vec::new();
        let mut left = VecDeque::from([self.clone(), by_name.clone()]);
        let mut near = None;
        while let Some(t) = left.pop_front() {
            let own = account_files(&t.o, scope);
            if tried.contains(&own) {
                continue;
            }
            tried.push(own);
            let stand = end(&t);
            if stand == *want {
                *self = t;
                return;
            }
            if near.is_none() && stand.reads == want.reads && !gone.is_some_and(|g| stand.boxes.contains(g)) {
                near = Some(t.clone());
            }
            for (file, chosen) in files.iter().flat_map(|f| [(f, true), (f, false)]) {
                let mut next = t.clone();
                next.choose(file.clone(), scope, chosen);
                left.push_back(next);
            }
        }
        *self = near.unwrap_or(by_name);
    }

    /// `file` chosen for `scope`: by giving up what is chosen for it alone
    /// where the wider choice is that file, so that it follows that one again,
    /// and else by name.
    fn take(&mut self, file: AccountFile, scope: &Scope) {
        let own = account_files(&self.o, scope);
        let mut by_name = Trial { o: self.o.clone(), writes: Vec::new() };
        by_name.choose(file.clone(), scope, true);
        let mut wider = Trial { o: self.o.clone(), writes: Vec::new() };
        for f in own {
            wider.choose(f, scope, false);
        }
        let chosen = |t: &Trial, name: &str| RunPlace::ALL.into_iter().any(|p| t.chosen(name, scope, p));
        // No other file may gain the box on the way.
        let gains =
            |i: &super::Instructions| file.name() != Some(&i.name) && !i.per_session && chosen(&wider, &i.name) && !chosen(self, &i.name);
        let same = !wider.writes.is_empty() && wider.standing(scope) == by_name.standing(scope);
        let after = if same && !self.o.instructions.iter().any(gains) { wider } else { by_name };
        self.o = after.o;
        self.writes.extend(after.writes);
    }

    /// `name` no longer chosen for `scope`, and no other file's box changed.
    fn give_up(&mut self, name: &str, scope: &Scope) {
        let file = AccountFile::File(name.to_owned());
        let mut want = self.stand(scope);
        want.boxes.remove(name);
        for (read, place) in want.reads.iter_mut().zip(RunPlace::ALL).filter(|(read, _)| read.as_deref() == Some(name)) {
            // A file for both places chosen beside it takes its place.
            let here = closest_files(&self.o, scope, place);
            let beside = here.contains(&file).then(|| here.iter().find(|f| **f != file && f.runs_on(&self.o) == RunsOn::Both)).flatten();
            *read = beside.and_then(AccountFile::name).map(str::to_owned);
        }
        if account_files(&self.o, scope).contains(&file) {
            self.choose(file, scope, false);
        }
        self.settle(scope, &want, &[], Some(name));
    }
}

/// The writes of a click on a box of `item`.
pub(super) fn click(w: &World, item: &Item, click: &Click) -> Vec<Write> {
    let accounts: Vec<String> = w.known.iter().map(|k| k.key()).collect();
    if item.kind != Kind::Main {
        return vec![Write::Reach(item.entry(), reach_after(&item.reach, &accounts, click))];
    }
    let file = AccountFile::File(item.name.clone());
    let mut t = Trial::new(&w.pc);
    let chosen = |t: &Trial, scope: &Scope| item.places().any(|p| t.chosen(&item.name, scope, p));
    match click {
        Click::One(key) => {
            let scope = scope_of(key);
            let to = !chosen(&t, &scope);
            let mut after = t.clone();
            if to {
                after.take(file, &scope);
            } else {
                after.give_up(&item.name, &scope);
            }
            if matches!(scope, Scope::Provider(_)) {
                for a in accounts.iter().map(|a| scope_of(a)).filter(|a| a.provider() == scope.provider()) {
                    let now = t.stand(&a);
                    t.settle(&a, &now, &after.writes, None);
                }
            }
            t.run(&after.writes);
        }
        Click::All => {
            t.choose(file.clone(), &Scope::All, true);
            for scope in Provider::ALL.map(Scope::Provider).into_iter().chain(accounts.iter().map(|a| scope_of(a))) {
                if !item.places().all(|p| file_from(&t.o, &scope, p).is_some_and(|(_, f)| f == file)) {
                    t.choose(file.clone(), &scope, true);
                }
            }
        }
        Click::None => {
            // Wider first, so that no closer one has to answer for it. An
            // account named that Luna no longer knows is given up too.
            let mut scopes: Vec<_> = item.reach.iter().map(|r| scope_of(r)).collect();
            scopes.extend(Provider::ALL.map(Scope::Provider));
            scopes.extend(accounts.iter().map(|a| scope_of(a)));
            scopes.sort_by_key(|s| s.ancestors().count());
            for scope in scopes {
                if chosen(&t, &scope) {
                    t.give_up(&item.name, &scope);
                }
            }
        }
    }
    t.writes
}

/// The writes that give a new item to exactly `boxes`.
pub(super) fn give(w: &World, item: &Item, boxes: &Boxes) -> Vec<Write> {
    let accounts: Vec<String> = w.known.iter().map(|k| k.key()).collect();
    if item.kind != Kind::Main {
        let reach = reach_of(boxes, &accounts);
        return if reach == item.reach { Vec::new() } else { vec![Write::Reach(item.entry(), reach)] };
    }
    let clis = Provider::ALL.map(|p| p.key().to_owned());
    if clis.iter().chain(&accounts).all(|k| boxes.contains(k)) {
        return click(w, item, &Click::All);
    }
    // A CLI's before its accounts', which it keeps as they were.
    let (mut now, mut writes) = (w.clone(), Vec::new());
    for key in clis.iter().chain(&accounts).filter(|k| boxes.contains(*k)) {
        let Some(item) = now.item(&item.entry()) else { break };
        if !item.places().any(|p| now.chosen(&item, key, p)) {
            let more = click(&now, &item, &Click::One(key.clone()));
            now = after(&now, &more);
            writes.extend(more);
        }
    }
    writes
}

/// The library once `writes` are made.
pub(super) fn after(w: &World, writes: &[Write]) -> World {
    let mut w = w.clone();
    let o = &mut w.pc;
    for write in writes {
        match write {
            Write::Choose { file, scope, chosen } => choose(o, file, scope, *chosen),
            Write::Reach(Entry::Skill(n), reach) => {
                o.skills.iter_mut().filter(|s| s.name == *n).for_each(|s| s.accounts.clone_from(reach));
            }
            Write::Reach(entry, reach) => {
                o.instructions.iter_mut().filter(|i| i.name == entry.name()).for_each(|i| i.accounts.clone_from(reach));
            }
        }
    }
    w
}

/// What `writes` change for the accounts `named` leaves out, in words: what
/// no choice of theirs could keep (`Trial::settle`).
pub(super) fn beside(w: &World, writes: &[Write], named: &Boxes) -> Vec<String> {
    let files = || w.pc.instructions.iter().filter(|i| !i.per_session);
    if writes.is_empty() || w.pc.missing_instructions.is_empty() && files().all(|i| i.runs_on == RunsOn::Both) {
        return Vec::new();
    }
    let was = Trial::new(&w.pc);
    let mut now = was.clone();
    now.run(writes);
    // Each change with the accounts it is the same for.
    let mut said: Vec<(String, Vec<String>)> = Vec::new();
    for k in w.known.iter().filter(|k| !named.contains(&k.key())) {
        let (key, scope) = (k.key(), Scope::Account(k.account.clone()));
        let (before, after) = (was.stand(&scope), now.stand(&scope));
        let mut say = |text: String| match said.iter_mut().find(|(t, _)| *t == text) {
            Some((_, keys)) => keys.push(key.clone()),
            None => said.push((text, vec![key.clone()])),
        };
        let mut told = BTreeSet::new();
        for (i, place) in RunPlace::ALL.into_iter().enumerate().filter(|(_, p)| w.exists(k, *p)) {
            let at = if place == RunPlace::ThisPc { "on This PC" } else { "in environments" };
            let (from, to) = (&before.reads[i], &after.reads[i]);
            if from == to {
                continue;
            }
            let name = |f: &Option<String>| f.as_deref().map_or_else(|| "no library file".to_owned(), visible);
            say(format!("would read {} {at} instead of {}", name(to), name(from)));
            told.extend([from, to].into_iter().flatten());
        }
        for (a, b, how) in [(&before, &after, "no longer"), (&after, &before, "also")] {
            let names: Vec<_> = a.boxes.difference(&b.boxes).filter(|n| !told.contains(n)).map(|n| visible(n)).collect();
            if !names.is_empty() {
                say(format!("would {how} have {} chosen", list(&names)));
            }
        }
    }
    said.into_iter().map(|(text, keys)| format!("{} {text}", list(&keys))).collect()
}

/// The same of a click on a CLI's new accounts, before it is made.
pub(super) fn beside_new(w: &World, item: &Item, p: Provider) -> Option<String> {
    let key = p.key().to_owned();
    if item.kind != Kind::Main {
        return None;
    }
    let said = beside(w, &click(w, item, &Click::One(key.clone())), &Boxes::from([key]));
    (!said.is_empty()).then(|| format!("“new accounts” of {} cannot change alone here: {}.", p.label(), said.join("; ")))
}

/// The main files that lose a box to `writes`, for the line that says so.
pub(super) fn replaced(w: &World, item: &Item, writes: &[Write]) -> Vec<String> {
    if item.kind != Kind::Main {
        return Vec::new();
    }
    let after = after(w, writes);
    let boxes = |w: &World, name: &str| {
        let item = w.pc.instructions.iter().find(|i| i.name == name).map(Item::from);
        item.map(|i| w.picked(&i)).unwrap_or_default()
    };
    let others = w.pc.instructions.iter().filter(|i| !i.per_session && i.name != item.name);
    others.filter(|i| boxes(w, &i.name).iter().any(|k| !boxes(&after, &i.name).contains(k))).map(|i| i.name.clone()).collect()
}

impl Library {
    /// Runs `writes` one after another, stopping at one that fails.
    pub(super) fn write(&mut self, writes: Vec<Write>, cx: &mut Context<Self>) -> Task<bool> {
        if self.busy() {
            return Task::ready(false);
        }
        cx.spawn(async move |this, cx| {
            for write in writes {
                let task = this.update(cx, |l, cx| match write {
                    Write::Reach(entry, reach) => l.set_reach(&entry, reach, cx),
                    Write::Choose { file, scope, chosen } => l.choose_account_file(&file, &scope, chosen, cx),
                });
                let Ok(task) = task else { return false };
                if !task.await {
                    return false;
                }
            }
            true
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::gets::Tick;
    use crate::library::placement::missing_at;
    use crate::library::{AccountRef, Instructions, Skill};

    fn account(key: &str) -> AccountRef {
        let Scope::Account(a) = scope_of(key) else { panic!("{key}") };
        a
    }

    const KNOWN: [&str; 4] = ["claude/work", "claude/home", "codex/main", "codex/spare"];

    fn world(mut o: Overview) -> World {
        o.accounts = KNOWN.map(account).to_vec();
        World::new(o, Vec::new(), Vec::new())
    }

    fn keys() -> Vec<String> {
        ["claude", "codex"].into_iter().chain(KNOWN).map(str::to_owned).collect()
    }

    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) as usize % n
        }
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// What `key` reads in each place, and every file's box for it.
    fn has(w: &World, key: &str) -> ([Option<String>; 2], Vec<Tick>) {
        let read = |p| file_from(&w.pc, &scope_of(key), p)?.1.name().map(str::to_owned);
        (RunPlace::ALL.map(read), w.pc.instructions.iter().map(|i| w.tick(&Item::from(i), key)).collect())
    }

    /// Whether any choice of `key`'s own, as the core can write one, gives it
    /// `want` with the choices of the others as they are in `w`.
    fn can_have(w: &World, key: &str, want: &([Option<String>; 2], Vec<Tick>)) -> bool {
        let scope = scope_of(key);
        let named = w.pc.instructions.iter().chain(&w.pc.missing_instructions).map(|i| AccountFile::File(i.name.clone()));
        let files: Vec<_> = named.chain([AccountFile::None]).collect();
        let (mut left, mut seen) = (vec![w.clone()], Vec::new());
        while let Some(w) = left.pop() {
            let own = account_files(&w.pc, &scope);
            if seen.contains(&own) {
                continue;
            }
            seen.push(own);
            if has(&w, key) == *want {
                return true;
            }
            for (file, chosen) in files.iter().flat_map(|f| [(f, true), (f, false)]) {
                let mut next = w.clone();
                choose(&mut next.pc, file, &scope, chosen);
                left.push(next);
            }
        }
        false
    }

    /// The accounts that a click on `key` changes beside its own: none that a
    /// choice of theirs could have kept as it was, and each is told before.
    fn told_beside(w: &World, next: &World, writes: &[Write], key: &str, what: &dyn Fn() -> String) -> usize {
        let said = beside(w, writes, &Boxes::from([key.to_owned()]));
        let mut n = 0;
        for k in keys().iter().filter(|k| *k != key) {
            let (was, now) = (has(w, k), has(next, k));
            assert_eq!(was != now, said.iter().any(|s| s.contains(k.as_str())), "{k}: {said:?}\n{}", what());
            if was != now {
                assert!(!can_have(next, k, &was), "{k} could stay {was:?}, not {now:?}\n{}", what());
                n += 1;
            }
        }
        n
    }

    #[test]
    fn a_click_writes_a_name_or_an_exclusion_and_no_more() {
        let known = strings(&KNOWN);
        let after = |reach: &[&str], key: &str| reach_after(&strings(reach), &known, &Click::One(key.into()));
        assert_eq!(after(&["all"], "claude/home"), ["all", "!claude/home"]);
        assert_eq!(after(&["all", "!claude/home"], "claude/home"), ["all"]);
        assert_eq!(after(&[], "claude/home"), ["claude/home"]);
        assert_eq!(after(&["claude/home"], "claude/home"), [""; 0]);
        // New accounts: those there are keep what they have.
        assert_eq!(after(&["claude"], "claude"), ["claude/work", "claude/home"]);
        assert_eq!(after(&["claude/work"], "claude"), ["!claude/home", "claude"]);
        // Back again, no name is left that says what goes without saying.
        assert_eq!(after(&["!claude/home", "claude"], "claude"), ["claude/work"]);
        assert_eq!(after(&["claude/work", "!claude/home"], "codex/main"), ["claude/work", "codex/main"]);
        assert_eq!(after(&["all"], "codex"), ["all", "codex/main", "codex/spare", "!codex"]);
        // An account Luna does not know keeps its choice.
        assert_eq!(after(&["claude/gone"], "claude/work"), ["claude/gone", "claude/work"]);
        assert_eq!(reach_after(&strings(&["claude/gone"]), &known, &Click::All), ["all"]);
    }

    #[test]
    fn boxes_come_back_from_the_reach_made_of_them() {
        let known = strings(&KNOWN);
        for bits in 0..64usize {
            let boxes: Boxes = keys().into_iter().enumerate().filter(|(i, _)| bits >> i & 1 == 1).map(|(_, k)| k).collect();
            let reach = reach_of(&boxes, &known);
            assert_eq!(keys().into_iter().filter(|k| on(&reach, k)).collect::<Boxes>(), boxes, "{reach:?}");
        }
    }

    #[test]
    fn a_click_on_a_skill_changes_its_own_box_alone() {
        let mut dice = Dice(7);
        let mut w = world(Overview { skills: vec![Skill { name: "s".into(), ..Default::default() }], ..Default::default() });
        for step in 0..4000 {
            let key = keys()[dice.roll(6)].clone();
            let item = Item::from(&w.pc.skills[0]);
            let before = w.picked(&item);
            let writes = click(&w, &item, &Click::One(key.clone()));
            let [Write::Reach(_, reach)] = writes.as_slice() else { panic!("{writes:?}") };
            w.pc.skills[0].accounts = reach.clone();
            let mut want = before.clone();
            if !want.remove(&key) {
                want.insert(key.clone());
            }
            assert_eq!(w.picked(&Item::from(&w.pc.skills[0])), want, "step {step}: {:?} + {key} = {reach:?}", item.reach);
            if dice.roll(40) == 0 {
                w.pc.skills[0].accounts = strings(&["all"]);
            }
        }
    }

    /// Main files take an account from each other, one for each place; no
    /// click changes a box of another account, or one it does not need to,
    /// but for what no choice can keep, which is told before.
    #[test]
    fn a_click_on_a_main_file_changes_no_other_account() {
        let mut dice = Dice(11);
        let places = [RunsOn::Both, RunsOn::Both, RunsOn::ThisPc, RunsOn::ThisPc, RunsOn::Environments];
        let files = places.iter().enumerate().map(|(i, on)| Instructions { name: format!("f{i}"), runs_on: *on, ..Default::default() });
        let mut w = world(Overview { instructions: files.collect(), ..Default::default() });
        let ticks = |w: &World| -> Vec<Vec<Tick>> {
            w.pc.instructions.iter().map(|i| keys().iter().map(|k| w.tick(&Item::from(i), k)).collect()).collect()
        };
        let (mut most, mut told) = (0, 0);
        for step in 0..6000 {
            let (file, at) = (dice.roll(5), dice.roll(6));
            let key = keys()[at].clone();
            let item = Item::from(&w.pc.instructions[file]);
            let before = ticks(&w);
            let clicked = match dice.roll(60) {
                0 => Click::All,
                1 => Click::None,
                _ => Click::One(key.clone()),
            };
            let writes = click(&w, &item, &clicked);
            most = most.max(writes.len());
            let saved = w.pc.clone();
            for write in &writes {
                let Write::Choose { file, scope, chosen } = write else { panic!() };
                choose(&mut w.pc, file, scope, *chosen);
            }
            let after = ticks(&w);
            let what =
                || format!("step {step}: f{file} {clicked:?}: {writes:?}\nfrom {:?} none {:?}", saved.instructions, saved.no_instructions);
            match clicked {
                Click::All => {
                    assert!(after[file].iter().all(|t| *t == Tick::On), "{}", what());
                    continue;
                }
                Click::None => {
                    assert!(after[file].iter().all(|t| *t == Tick::Off), "{}", what());
                    for f in (0..5).filter(|f| *f != file) {
                        for k in 0..6 {
                            assert_eq!(before[f][k] == Tick::Off, after[f][k] == Tick::Off, "f{f} {}\n{}", keys()[k], what());
                        }
                    }
                    continue;
                }
                Click::One(_) => {}
            }
            let next = w.clone();
            let from = World { pc: saved.clone(), ..w.clone() };
            told += told_beside(&from, &next, &writes, &key, &what);
            for f in 0..5 {
                let (was, now) = (before[f][at], after[f][at]);
                if f == file {
                    assert_ne!(was == Tick::Off, now == Tick::Off, "{}", what());
                } else if before[file][at] == Tick::Off {
                    assert!(was != Tick::Off || now == Tick::Off, "f{f} came\n{}", what());
                } else if (was == Tick::Off) != (now == Tick::Off) {
                    let mut want = has(&from, &key);
                    want.1[file] = Tick::Off;
                    want.0 = has(&next, &key).0;
                    assert!(!can_have(&next, &key, &want), "f{f} came or went\n{}", what());
                }
            }
        }
        assert!(told < 60, "{told} accounts told of in 6000 clicks");
        assert!(most <= 20, "{most} writes for a click");
    }

    /// The same with a chosen file that the library no longer has: it keeps
    /// its place from another as in the core, and no click changes who reads
    /// what elsewhere, but for what no choice can say, which is told before.
    #[test]
    fn a_click_beside_a_missing_file_changes_no_other_account() {
        let mut dice = Dice(23);
        let file = |name: &str, on| Instructions { name: name.into(), runs_on: on, ..Default::default() };
        let mut w = world(Overview {
            instructions: vec![file("f0", RunsOn::Both), file("f1", RunsOn::Both), file("f2", RunsOn::ThisPc)],
            missing_instructions: vec![file("gone", RunsOn::ThisPc)],
            ..Default::default()
        });
        let (mut held, mut told) = (0, 0);
        for step in 0..4000 {
            if dice.roll(12) == 0 {
                let key = if dice.roll(3) == 0 { "all".into() } else { keys()[dice.roll(6)].clone() };
                w.pc.missing_instructions[0].accounts = vec![key];
            }
            held += usize::from(keys().iter().any(|k| missing_at(&w.pc, &scope_of(k), RunPlace::ThisPc).is_some()));
            let (item, at) = (Item::from(&w.pc.instructions[dice.roll(3)]), dice.roll(6));
            let was = w.tick(&item, &keys()[at]);
            let writes = click(&w, &item, &Click::One(keys()[at].clone()));
            let next = after(&w, &writes);
            let what = || {
                format!(
                    "step {step}: {} {}: {writes:?}\nfrom {:?} {:?}",
                    item.name,
                    keys()[at],
                    w.pc.instructions,
                    w.pc.missing_instructions
                )
            };
            told += told_beside(&w, &next, &writes, &keys()[at], &what);
            assert_ne!(was == Tick::Off, next.tick(&item, &keys()[at]) == Tick::Off, "{}", what());
            w = next;
        }
        assert!(held > 100 && told > 0, "{held} with a missing file in the way, {told} told of");
    }

    /// `gone` deleted by hand leaves an account that reads `f0` in
    /// environments and nothing on This PC. While a wider choice still holds
    /// that place it stays so; with one for both places it cannot, and the
    /// row says it before the click.
    #[test]
    fn a_new_accounts_box_says_whom_else_it_changes() {
        let file = |name: &str, on, accounts: &[&str]| Instructions {
            name: name.into(),
            runs_on: on,
            accounts: strings(accounts),
            ..Default::default()
        };
        let world = |on| {
            world(Overview {
                instructions: vec![file("f0", RunsOn::Both, &["all"]), file("f1", on, &[])],
                missing_instructions: vec![file("gone", RunsOn::ThisPc, &["all"])],
                ..Default::default()
            })
        };
        let home = |w: &World| has(w, "claude/home").0;
        let split = [None, Some("f0".to_owned())];
        let of = |w: &World| {
            let item = Item::from(&w.pc.instructions[1]);
            let next = after(w, &click(w, &item, &Click::One("claude".into())));
            (home(&next), beside_new(w, &item, Provider::Claude))
        };
        let w = world(RunsOn::Both);
        assert_eq!(home(&w), split);
        let (now, said) = of(&w);
        assert_eq!(now, [Some("f0".to_owned()), split[1].clone()]);
        let said = said.unwrap();
        let who = "claude/work and claude/home would read f0 on This PC instead of no library file.";
        assert_eq!(said, format!("“new accounts” of {} cannot change alone here: {who}", Provider::Claude.label()));
        // In environments alone the place of `gone` is still held.
        assert_eq!(of(&world(RunsOn::Environments)), (split, None));
    }

    /// Out and in again, an account follows the wider choice as before, so
    /// that it goes along when that changes: a choice by name would not.
    #[test]
    fn a_box_ticked_again_follows_the_wider_choice() {
        let file = |name: &str, accounts: &[&str]| Instructions { name: name.into(), accounts: strings(accounts), ..Default::default() };
        let start = world(Overview { instructions: vec![file("main", &["all"]), file("terse", &[])], ..Default::default() });
        for key in ["claude/home", "claude"] {
            let mut w = start.clone();
            for _ in 0..2 {
                let item = Item::from(&w.pc.instructions[0]);
                w = after(&w, &click(&w, &item, &Click::One(key.into())));
            }
            assert!(!w.pc.no_instructions.contains(&key.to_owned()), "{:?}", w.pc.no_instructions);
            assert_eq!(w.pc.instructions[0].accounts.iter().filter(|a| *a == key).count(), 0, "{:?}", w.pc.instructions);
        }
        // From another file too.
        let mut w = start.clone();
        for name in [1, 0] {
            let item = Item::from(&w.pc.instructions[name]);
            w = after(&w, &click(&w, &item, &Click::One("claude/home".into())));
        }
        assert_eq!((w.pc.instructions[0].accounts.clone(), w.pc.instructions[1].accounts.len()), (strings(&["all"]), 0));
    }

    #[test]
    fn a_main_file_out_of_a_wider_choice_becomes_none_for_the_account() {
        let file = |name: &str, on, accounts: &[&str]| Instructions {
            name: name.into(),
            runs_on: on,
            accounts: strings(accounts),
            ..Default::default()
        };
        let w = world(Overview { instructions: vec![file("main", RunsOn::Both, &["all"])], ..Default::default() });
        let item = Item::from(&w.pc.instructions[0]);
        let writes = click(&w, &item, &Click::One("claude/home".into()));
        assert_eq!(writes, [Write::Choose { file: AccountFile::None, scope: scope_of("claude/home"), chosen: true }]);
        // The file for the other place stays.
        let w = world(Overview {
            instructions: vec![file("env", RunsOn::Environments, &["all"]), file("pc", RunsOn::ThisPc, &["all"])],
            ..Default::default()
        });
        let writes = click(&w, &Item::from(&w.pc.instructions[1]), &Click::One("claude/home".into()));
        let named = |name: Option<&str>| Write::Choose {
            file: name.map_or(AccountFile::None, |n| AccountFile::File(n.into())),
            scope: scope_of("claude/home"),
            chosen: true,
        };
        assert_eq!(writes, [named(None), named(Some("env"))]);
        // One that takes it from another says so.
        let w = world(Overview {
            instructions: vec![file("main", RunsOn::Both, &["all"]), file("terse", RunsOn::Both, &[])],
            ..Default::default()
        });
        let terse = Item::from(&w.pc.instructions[1]);
        let writes = click(&w, &terse, &Click::One("claude/work".into()));
        assert_eq!(replaced(&w, &terse, &writes), ["main"]);
    }
}
