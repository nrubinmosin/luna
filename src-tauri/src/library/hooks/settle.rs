//! One hook on one account: what is to be in the account's file against what
//! Luna wrote there and what is there now.

use super::*;
use crate::account_settings::hook_files::{HookFiles, Own, Rewritten, Step};
use luna_window::account_hooks::{Effects, HookFile, Place};

/// How often the files are read again: after a step of Luna's own, and where a
/// CLI writes at the same moment.
const TRIES: usize = 5;

/// All a pass goes by besides the index.
pub(super) struct Desk {
    pub dirs: Dirs,
    pub store: Store,
    pub accounts_root: PathBuf,
    pub accounts: Vec<AccountInfo>,
    pub machine: Machine,
    /// `trustCodexHooks`.
    pub trusts: bool,
    pub now: u64,
    /// Nothing is written: only where each hook stands.
    pub look: bool,
    /// In an environment, where nobody can be asked about an account's own hook
    /// with the same script.
    pub guest: bool,
    /// Whether an account, by its folder, must be left alone for now.
    pub blocked: Box<dyn Fn(&str) -> bool>,
    /// The environments, for This PC's page.
    pub environments: Box<dyn Fn() -> Vec<Environment>>,
    /// A version that is no approved one yet, under its digest, for a look at
    /// what a yes to it would do.
    pub offered: Option<(String, Version)>,
}

/// What a caller may do and what the person said.
#[derive(Clone, Copy, Default)]
pub(super) struct How<'a> {
    /// Entries may be added and changed: the person clicked, or no CLI runs on
    /// the account. Taking out never waits.
    pub adds: bool,
    /// What the person was told that a removal does to other hooks.
    pub told: Option<&'a Effects>,
    /// Luna's entry is to be there again, without these.
    pub put_back: Option<(&'a [Place], Option<&'a str>)>,
}

/// An entry that is to be in a file: by which yes, and as what.
struct Wanted {
    digest: String,
    program: String,
    own: Own,
}

impl Wanted {
    fn into_entry(self, file: HookFile) -> LaidEntry {
        LaidEntry { file, digest: self.digest, program: self.program, own: self.own }
    }
}

/// What is to be on the account.
enum Wish {
    /// Not ticked there, or deleted.
    Nothing,
    Entry(Wanted),
    /// Ticked, and proven to be nothing that may run there.
    Never(String),
    /// It cannot be told now. What is there stays.
    Unknown(String),
}

/// Handlers that name a script of the Library's and are no entry of Luna's.
type Strays = Vec<(HookFile, Named, Vec<String>)>;

/// A hook on an account.
struct Spot<'a> {
    key: String,
    provider: Provider,
    name: &'a str,
}

/// What becomes of an account's own hook that the shared one was made from.
enum GivesWay {
    /// There is none.
    Nothing,
    /// These steps put Luna's in its place.
    To(HookFile, Vec<Step>),
    /// Why it stays, and Luna's is not written.
    Stays(String),
}

const MOVED_OTHERS: &str = "Codex would change what it does with the account's other hooks";

/// What came of one write.
enum Wrote {
    Done,
    Again,
    Moves(Effects),
}

impl Desk {
    pub fn here(look: bool) -> Result<Self, String> {
        let settings = crate::settings::get_checked()?;
        let dirs = Dirs::current();
        Ok(Self {
            store: Store::of(&dirs),
            dirs,
            accounts_root: crate::accounts::accounts_root()?,
            accounts: crate::accounts::list_accounts()?,
            machine: Machine::here(),
            trusts: settings.trust_codex_hooks,
            now: now(),
            look,
            guest: crate::core_volume::root().is_some(),
            // As for a sync and the editor: a helper that may not have ended
            // may still be at the account's files.
            #[cfg(target_os = "linux")]
            blocked: Box::new(|path| crate::core_volume::root().is_some() && crate::background::blocks_guest_account(path)),
            #[cfg(not(target_os = "linux"))]
            blocked: Box::new(|_| false),
            environments: Box::new(crate::environments::monitor::hook_environments),
            offered: None,
        })
    }

    pub fn account(&self, key: &str) -> Result<&AccountInfo, String> {
        self.accounts.iter().find(|a| account_key(a.provider, &a.name) == key).ok_or_else(|| format!("There is no account {key} any more."))
    }

    /// The approved version, its files put right where they were changed: from
    /// themselves where something was only added, else from the Library folder
    /// if that still has them. What was added and does not go proves nothing
    /// against the script.
    pub fn version(&self, name: &str, digest: &str) -> Result<Version, Bad> {
        if let Some((_, version)) = self.offered.as_ref().filter(|(offered, _)| offered == digest) {
            return Ok(version.clone());
        }
        self.store.version(digest).or_else(|bad| {
            let Bad::Wrong(why) = &bad else { return Err(bad) };
            let whole = self.store.read(digest, false).ok();
            let failed = if whole.is_some() { Bad::Unread } else { Bad::Wrong };
            if self.look {
                return Err(failed(why.clone()));
            }
            let kept = || Version::new(read_folder(&self.dirs, name).ok()??).ok().filter(|v| v.digest() == digest);
            let Some(version) = whole.or_else(kept) else { return Err(bad) };
            self.store.put(&version).map_err(|e| failed(format!("{why}. It could not be put right: {e}")))?;
            crate::log::warn("library", &format!("the hook {name} was put right: {why}"));
            Ok(version)
        })
    }

    pub fn own(&self, provider: Provider, version: &Version, digest: &str, program: &str) -> Result<Own, String> {
        self.machine.own(provider, version, program, &self.store.script(digest, &version.form.script))
    }

    fn wish(&self, provider: Provider, name: &str, item: Option<&Item>) -> Wish {
        let Some(item) = item else { return Wish::Nothing };
        let version = match self.version(name, &item.digest) {
            Ok(version) => version,
            Err(Bad::Wrong(why)) => return Wish::Never(why),
            Err(Bad::Unread(why)) => return Wish::Unknown(why),
        };
        let own = self.machine.too_old(provider).map_or_else(|| self.own(provider, &version, &item.digest, &item.program), Err);
        match own {
            Ok(own) => Wish::Entry(Wanted { digest: item.digest.clone(), program: item.program.clone(), own }),
            Err(why) => Wish::Never(why),
        }
    }

    /// Why nothing new is written now, though it may be again.
    fn hindered(&self, provider: Provider, program: &str) -> Option<String> {
        let gone = || (!runs(Path::new(program))).then(|| format!("{program} is no longer there"));
        self.machine.missing(provider).or_else(gone)
    }

    /// Brings one hook on one account to what the index says, as far as `how`
    /// lets it. None: nothing of it is there or meant to be.
    pub fn settle(&self, index: &mut Index, account: &AccountInfo, name: &str, mut how: How<'_>) -> Result<Option<Standing>, String> {
        for _ in 0..TRIES {
            if let Some(settled) = self.settle_once(index, account, name, &mut how)? {
                return Ok(settled);
            }
        }
        Err(format!("the settings of {} are being changed by another program; try again", account.name))
    }

    /// None: to be looked at again, after a write or a save by a CLI in between.
    fn settle_once(
        &self,
        index: &mut Index,
        account: &AccountInfo,
        name: &str,
        how: &mut How<'_>,
    ) -> Result<Option<Option<Standing>>, String> {
        let on = Spot { key: account_key(account.provider, &account.name), provider: account.provider, name };
        let laid = index.laid(&on.key, name);
        let item = index.hooks.get(name).filter(|item| item.accounts.contains(&on.key)).cloned();
        if item.is_none() && laid == Laid::default() {
            return Ok(Some(None));
        }
        let done = |standing| Ok(Some(standing));
        let wish = self.wish(account.provider, name, item.as_ref());
        if let Wish::Unknown(why) = wish {
            return done(Some(Standing::Failed { why }));
        }
        let files = HookFiles::read(&self.accounts_root, account.provider, &account.name)?;
        if let Some(why) = files.trouble() {
            return done(Some(Standing::Failed { why }));
        }
        // After a crash between a write and its note, whichever is there.
        let there = |entry: &LaidEntry| match files.find(&entry.own).len() {
            0 => false,
            copies => copies == 1 || self.guest,
        };
        let now = match laid.next {
            Some(next) if there(&next) => Some(next),
            Some(_) if laid.now.is_none() => None,
            _ => laid.now,
        };
        let Some(entry) = now else {
            return match (wish, item) {
                (Wish::Entry(wanted), Some(item)) => self.add(index, &on, &files, wanted, &item, how),
                (Wish::Never(why), _) => done(Some(Standing::Never { why, now: Now::Nothing })),
                _ => {
                    index.set_laid(&on.key, name, Laid::default());
                    done(None)
                }
            };
        };
        if let Some(settled) = self.down_to_one(index, &on, &files, &entry, how)? {
            return Ok(settled);
        }
        if let Wish::Entry(wanted) = &wish {
            if wanted.own == entry.own {
                let stands = files.find(&entry.own);
                let [(file, at)] = stands.as_slice() else { return self.changed(index, &on, &files, Some(entry), wish, how) };
                // Claude Code runs what is there, whatever Luna has on record.
                let standing = match self.machine.missing(on.provider).filter(|_| on.provider == Provider::Codex) {
                    Some(why) => Standing::Never { why, now: Now::Nothing },
                    None => self.standing(&files, *file, &entry.own, at),
                };
                // Wherever in the account's files the person moved it.
                index.set_laid(&on.key, name, Laid { now: Some(LaidEntry { file: *file, ..entry }), next: None });
                return done(Some(standing));
            }
        }
        let stands = files.find(&entry.own);
        let [(file, at)] = stands.as_slice() else { return self.changed(index, &on, &files, Some(entry), wish, how) };
        let now = self.now_there(&files, *file, &entry, at);
        let (file, entry) = (*file, LaidEntry { file: *file, ..entry });
        match wish {
            Wish::Entry(wanted) => {
                if let Some(why) = self.hindered(on.provider, &wanted.program) {
                    return done(Some(Standing::Never { why, now }));
                }
                let steps = [Step::Set(at.clone(), wanted.own.clone())];
                if self.look || !how.adds {
                    let effects = files.effects(file, &steps)?;
                    return done(Some(match effects == Effects::default() {
                        true => Standing::Waits { now, out: None },
                        false => Standing::Moves { effects, update: true, now },
                    }));
                }
                match self.write(
                    index,
                    &on,
                    &files,
                    (file, &steps),
                    (Some(entry), Some(wanted.into_entry(file))),
                    how.told,
                    "another version is approved",
                )? {
                    Wrote::Done | Wrote::Again => Ok(None),
                    Wrote::Moves(effects) => done(Some(Standing::Moves { effects, update: true, now })),
                }
            }
            gone => {
                let never = match gone {
                    Wish::Never(why) => Some(why),
                    _ => None,
                };
                let steps = [Step::Take(at.clone())];
                if self.look {
                    // Still there: only a removal that is asked about leaves it so.
                    let effects = files.effects(file, &steps)?;
                    return done(Some(match effects == Effects::default() {
                        true => Standing::Waits { now, out: never },
                        false => Standing::Moves { effects, update: false, now },
                    }));
                }
                let why = never.as_deref().unwrap_or("it is not ticked there any more");
                match self.write(index, &on, &files, (file, &steps), (Some(entry), None), how.told, why)? {
                    Wrote::Again => Ok(None),
                    Wrote::Moves(effects) => done(Some(Standing::Moves { effects, update: false, now })),
                    Wrote::Done => done(never.map(|why| Standing::Never { why, now: Now::Nothing })),
                }
            }
        }
    }

    /// In an environment nobody can be asked which copy of an entry is the one
    /// too many, and a CLI runs each: all but the first go, whatever left them.
    /// None: there is no more than one.
    fn down_to_one(
        &self,
        index: &mut Index,
        on: &Spot<'_>,
        files: &HookFiles,
        entry: &LaidEntry,
        how: &How<'_>,
    ) -> Result<Option<Option<Option<Standing>>>, String> {
        let copies = files.find(&entry.own);
        let [(first, at), rest @ ..] = copies.as_slice() else { return Ok(None) };
        let Some((file, _)) = rest.last().filter(|_| self.guest) else { return Ok(None) };
        let mut places: Vec<_> = rest.iter().filter(|(f, _)| f == file).map(|(_, at)| at.clone()).collect();
        places.sort_by_key(|at| std::cmp::Reverse((at.group, at.handler)));
        let steps: Vec<_> = places.into_iter().map(Step::Take).collect();
        let now = self.now_there(files, *first, entry, at);
        let moves = |effects| Ok(Some(Some(Some(Standing::Moves { effects, update: false, now }))));
        if self.look {
            return match files.effects(*file, &steps)? {
                effects if effects == Effects::default() => Ok(Some(Some(Some(Standing::Waits { now, out: None })))),
                effects => moves(effects),
            };
        }
        let kept = || Some(LaidEntry { file: *first, ..entry.clone() });
        match self.write(index, on, files, (*file, &steps), (kept(), kept()), how.told, "it was there more than once")? {
            Wrote::Done | Wrote::Again => Ok(Some(None)),
            Wrote::Moves(effects) => moves(effects),
        }
    }

    fn add(
        &self,
        index: &mut Index,
        on: &Spot<'_>,
        files: &HookFiles,
        wanted: Wanted,
        item: &Item,
        how: &mut How<'_>,
    ) -> Result<Option<Option<Standing>>, String> {
        let done = |standing| Ok(Some(Some(standing)));
        let own_hook = |why: String| done(Standing::Own { why });
        let stands = files.find(&wanted.own);
        // In an environment any number is: `down_to_one` sees to the rest.
        let ours = matches!(stands.as_slice(), [_]) || self.guest && !stands.is_empty();
        // Kept as the account's own once, left by an index that is lost, or put
        // there by hand: beside it, Luna's would run a script twice.
        let strays = self.strays(index, on, files, None, Some(&wanted));
        if strays.iter().any(|(file, named, _)| !ours || !stands.iter().any(|(f, at)| f == file && *at == named.at)) {
            return self.changed(index, on, files, None, Wish::Entry(wanted), how);
        }
        // Luna's to the letter, and no note of it.
        if let Some((file, _)) = stands.first().filter(|_| ours) {
            index.set_laid(&on.key, on.name, Laid { now: Some(wanted.into_entry(*file)), next: None });
            return Ok(None);
        }
        if let Some(file) = self.guest.then(|| self.twin(files, &wanted.digest)).flatten() {
            return own_hook(format!("{} runs the same script already", file.name()));
        }
        let (file, steps, swaps) = match self.gives_way(files, item.replaces.as_ref(), &wanted.own)? {
            GivesWay::Nothing => (files.for_new(), vec![Step::Add(wanted.own.clone())], false),
            GivesWay::To(file, steps) => (file, steps, true),
            GivesWay::Stays(why) => return own_hook(why),
        };
        if let Some(why) = self.hindered(on.provider, &item.program) {
            return done(Standing::Never { why, now: Now::Nothing });
        }
        if self.look || !how.adds {
            return done(Standing::Waits { now: Now::Nothing, out: None });
        }
        let next = wanted.into_entry(file);
        match self.write(index, on, files, (file, &steps), (None, Some(next)), None, "the shared one takes its place")? {
            Wrote::Done | Wrote::Again => Ok(None),
            Wrote::Moves(_) if swaps => own_hook(MOVED_OTHERS.into()),
            Wrote::Moves(effects) => done(Standing::Moves { effects, update: true, now: Now::Nothing }),
        }
    }

    /// The file with a hook of the account's own that runs a script of the same
    /// text on the same event: beside Luna's it would run twice. This PC knows
    /// such a one by the script's path, which means nothing here.
    pub(super) fn twin(&self, files: &HookFiles, digest: &str) -> Option<HookFile> {
        let form = self.store.read(digest, false).ok()?.form;
        files.same_script(&form.event, &form.matcher, &form.text)
    }

    /// What becomes of the account's own hook that the shared one was made
    /// from: both would run, so it gives way or Luna's is not written. It is
    /// told by what it was then, never by what the form says now.
    fn gives_way(&self, files: &HookFiles, replaces: Option<&Replaced>, own: &Own) -> Result<GivesWay, String> {
        let Some(replaces) = replaces else { return Ok(GivesWay::Nothing) };
        let mut found = files.running(&replaces.source);
        found.retain(|run| run.named.at.event == replaces.event && run.matcher == replaces.matcher);
        let Some(file) = found.first().map(|run| run.file) else { return Ok(GivesWay::Nothing) };
        let mut places = Vec::new();
        for run in found {
            let why = match run.script {
                Err(why) => Some(why),
                Ok(script) => differs(replaces, script.interpreter, script.timeout),
            };
            if let Some(why) = why {
                return Ok(GivesWay::Stays(why));
            }
            if run.file != file {
                return Ok(GivesWay::Stays("it is in both config.toml and hooks.json".into()));
            }
            places.push(run.named.at);
        }
        let first = places.remove(0);
        let steps: Vec<_> = places.into_iter().rev().map(Step::Take).chain([Step::Set(first, own.clone())]).collect();
        Ok(match files.effects(file, &steps)? == Effects::default() {
            true => GivesWay::To(file, steps),
            false => GivesWay::Stays(MOVED_OTHERS.into()),
        })
    }

    /// What the item, as it stands in `index`, comes to on each of `accounts`.
    /// Nothing is written, neither there nor to the index.
    pub fn covers(&mut self, index: &Index, name: &str, accounts: BTreeSet<String>) -> Vec<Covered> {
        let look = std::mem::replace(&mut self.look, true);
        let mut index = index.clone();
        let covers = accounts.into_iter().map(|key| self.cover(&mut index, name, key)).collect();
        self.look = look;
        covers
    }

    fn cover(&self, index: &mut Index, name: &str, key: String) -> Covered {
        let away = Standing::Away { there: index.laid(&key, name) != Laid::default() };
        let Ok(account) = self.account(&key) else {
            return Covered {
                account: key,
                running: false,
                standing: Some(away),
                replaces: false,
                beside: Vec::new(),
                environment: None,
                stays: None,
            };
        };
        let had = index.laid(&key, name) != Laid::default();
        let settled = self.settle(index, account, name, How::default());
        let mut standing = settled.unwrap_or_else(|why| Some(Standing::Failed { why }));
        let files = HookFiles::read(&self.accounts_root, account.provider, &account.name).ok();
        let to_write = matches!(standing, Some(Standing::Waits { out: None, .. }));
        let (mut replaces, mut beside) = (false, Vec::new());
        let from = index.hooks.get(name).filter(|item| item.accounts.contains(&key)).and_then(|item| item.replaces.as_ref());
        if let Some((from, files)) = from.zip(files.as_ref()) {
            for run in files.running(&from.source) {
                if run.named.at.event == from.event && run.matcher == from.matcher {
                    replaces |= to_write && !had;
                } else {
                    beside.push(run.named);
                }
            }
        }
        if to_write && files.is_some_and(|files| files.off()) {
            standing = Some(Standing::AllOff);
        }
        let running = crate::account_use::running(&account.path);
        Covered { account: key, running, standing, replaces, beside, environment: None, stays: None }
    }

    /// Whether an entry of Luna's that is to go or to change is one that runs.
    fn now_there(&self, files: &HookFiles, file: HookFile, entry: &LaidEntry, at: &Place) -> Now {
        let whole = self.store.read(&entry.digest, false).is_ok() && runs(Path::new(&entry.program));
        match whole && self.standing(files, file, &entry.own, at) == Standing::Runs {
            true => Now::Runs,
            false => Now::Entry,
        }
    }

    /// What names a script of the Library's on the account and is not told by
    /// the index to be another hook's: neither that one's entry nor, once
    /// changed by hand, its version.
    fn strays(&self, index: &Index, on: &Spot<'_>, files: &HookFiles, entry: Option<&LaidEntry>, wanted: Option<&Wanted>) -> Strays {
        let mine = |digest: &String| entry.is_some_and(|e| e.digest == *digest) || wanted.is_some_and(|w| w.digest == *digest);
        let others: Vec<_> = index.others(&on.key, on.name).collect();
        let theirs: Vec<_> = others.iter().flat_map(|e| files.find(&e.own)).collect();
        let mut found = files.of_library();
        found.retain(|(file, named, digests)| {
            let of_another = |digest: &String| !mine(digest) && others.iter().any(|e| e.digest == *digest);
            !theirs.iter().any(|(f, at)| f == file && *at == named.at) && !digests.iter().all(of_another)
        });
        found
    }

    /// The entry is not there once, just as it was written, or something else
    /// runs a script of the Library's: the person's to say, unless nothing of
    /// it is left and nothing is meant to be.
    fn changed(
        &self,
        index: &mut Index,
        on: &Spot<'_>,
        files: &HookFiles,
        entry: Option<LaidEntry>,
        wish: Wish,
        how: &mut How<'_>,
    ) -> Result<Option<Option<Standing>>, String> {
        let (wanted, never) = match wish {
            Wish::Entry(wanted) => (Some(wanted), None),
            Wish::Never(why) => (None, Some(Standing::Never { why, now: Now::Nothing })),
            _ => (None, None),
        };
        let mut strays = self.strays(index, on, files, entry.as_ref(), wanted.as_ref());
        if wanted.is_none() {
            strays.retain(|(_, _, digests)| entry.as_ref().is_some_and(|e| digests.contains(&e.digest)));
        }
        if strays.is_empty() && wanted.is_none() {
            if !self.look {
                entry.iter().for_each(|entry| index.used(&entry.digest, &on.key, self.now));
                index.set_laid(&on.key, on.name, Laid::default());
            }
            return Ok(Some(never));
        }
        // Taken out by hand in an environment, where nobody can be asked: the
        // tick stands on This PC, so it is written again.
        if self.guest && strays.is_empty() {
            entry.iter().for_each(|entry| index.used(&entry.digest, &on.key, self.now));
            index.set_laid(&on.key, on.name, Laid::default());
            return Ok(None);
        }
        // One file at a time: that of the first, and of the entry with none.
        let file = strays.first().map(|(file, ..)| *file).or(entry.as_ref().map(|e| e.file)).unwrap_or_else(|| files.for_new());
        let (here, elsewhere): (Strays, Strays) = strays.into_iter().partition(|(f, ..)| *f == file);
        let revision = files.revision(file);
        let ask = |here: Strays| {
            let named = here.into_iter().map(|(_, named, _)| named).collect();
            Ok(Some(Some(Standing::Changed { file, revision: revision.clone(), named })))
        };
        let Some((remove, seen)) = how.put_back else { return ask(here) };
        if seen != revision.as_deref() {
            return Err("The file changed on disk. Look at the hook again.".into());
        }
        if let Some(why) = wanted.as_ref().and_then(|w| self.hindered(on.provider, &w.program)) {
            return Err(format!("The hook was not put back: {why}."));
        }
        let mut remove = remove.to_vec();
        remove.sort_by_key(|at| std::cmp::Reverse((at.group, at.handler)));
        remove.dedup();
        for at in &remove {
            let Some((_, _, digests)) = here.iter().find(|(_, named, _)| named.at == *at) else {
                return Err(format!("The hook {}.{} runs no script of the Library's.", at.event, at.group + 1));
            };
            digests.iter().for_each(|digest| index.used(digest, &on.key, self.now));
        }
        let mut steps: Vec<_> = remove.iter().cloned().map(Step::Take).collect();
        let left = |own: &Own| match files.find(own).into_iter().filter(|(f, at)| *f != file || !remove.contains(at)).count() {
            n @ 2.. if !remove.is_empty() || elsewhere.is_empty() => Err(format!("The entry is there {n} times. Choose which to remove.")),
            left => Ok(left),
        };
        // One left as it was written is gone on with as ever, and those of the
        // other file are asked about before anything is added.
        let written = entry.as_ref().map_or(Ok(0), |entry| left(&entry.own))? > 0;
        let more = !remove.is_empty() && (written || !elsewhere.is_empty());
        let mut next = None;
        if let Some(wanted) = wanted.filter(|_| !more) {
            if left(&wanted.own)? == 0 {
                steps.push(Step::Add(wanted.own.clone()));
            }
            next = Some(wanted.into_entry(file));
        }
        if steps.is_empty() {
            // Nothing to write: the entry is there, and the rest may stay.
            if next.is_none() {
                return ask(here);
            }
            index.set_laid(&on.key, on.name, Laid { now: next, next: None });
            how.put_back = None;
            return Ok(None);
        }
        let after = if more { entry.clone() } else { next };
        match self.write(index, on, files, (file, &steps), (entry, after), how.told, "the person removed it")? {
            Wrote::Again => Ok(None),
            Wrote::Moves(effects) => Ok(Some(Some(Standing::Moves { effects, update: true, now: Now::Entry }))),
            Wrote::Done => {
                how.put_back = None;
                Ok(None)
            }
        }
    }

    /// One write, with the entry it leaves in the index before and after it.
    /// `why`: what the log says of one that comes out.
    #[allow(clippy::too_many_arguments)]
    fn write(
        &self,
        index: &mut Index,
        on: &Spot<'_>,
        files: &HookFiles,
        (file, steps): (HookFile, &[Step]),
        (now, next): (Option<LaidEntry>, Option<LaidEntry>),
        told: Option<&Effects>,
        why: &str,
    ) -> Result<Wrote, String> {
        let effects = files.effects(file, steps)?;
        if effects != Effects::default() && told != Some(&effects) {
            return Ok(Wrote::Moves(effects));
        }
        for entry in [&now, &next].into_iter().flatten() {
            index.used(&entry.digest, &on.key, self.now);
        }
        index.roots.insert(self.accounts_root.clone());
        index.set_laid(&on.key, on.name, Laid { now: now.clone(), next: next.clone() });
        self.store.save(index)?;
        // On an error the file may have been replaced all the same: both stay
        // noted.
        let (after, wrote) = match files.rewrite(file, steps, told)? {
            Rewritten::Saved => (next, Wrote::Done),
            Rewritten::Conflict => (now, Wrote::Again),
            Rewritten::Moves(effects) => (now, Wrote::Moves(effects)),
        };
        if matches!(wrote, Wrote::Done) {
            let out = steps.iter().filter(|step| !matches!(step, Step::Add(_))).count();
            if out > 0 {
                crate::log::info("library", &format!("the hook {} on {}: {out} came out of {}: {why}", on.name, on.key, file.name()));
            }
        }
        index.set_laid(&on.key, on.name, Laid { now: after, next: None });
        self.store.save(index)?;
        Ok(wrote)
    }

    /// An entry that is there as written: whether the CLI runs it.
    fn standing(&self, files: &HookFiles, file: HookFile, own: &Own, at: &Place) -> Standing {
        if files.off() {
            return Standing::AllOff;
        }
        if file == HookFile::Settings {
            return Standing::Runs;
        }
        if let Some(why) = files.not_loaded(file) {
            return Standing::NotLoaded { why };
        }
        match files.state(file, at) {
            Err(why) => Standing::Asks { why },
            Ok((true, _)) => Standing::Off,
            Ok((false, trusted)) if self.trusts || trusted.as_ref().is_some_and(|hash| trust_hash(own).as_ref() == Some(hash)) => {
                Standing::Runs
            }
            Ok(_) => Standing::Asks { why: "Luna is set not to approve hooks for Codex".into() },
        }
    }
}

/// The hash Codex knows the entry by.
pub(super) fn trust_hash(own: &Own) -> Option<String> {
    let matcher = (!own.matcher.is_empty()).then_some(own.matcher.as_str());
    crate::codex::project_hooks::trust_identity(&own.event, matcher, &own.handler())?
}

/// What an account's own hook has otherwise than the one that was shared, of
/// what the form can say.
pub(super) fn differs(from: &Replaced, interpreter: Interpreter, timeout: Option<u32>) -> Option<String> {
    if interpreter != from.interpreter {
        return Some(format!("it runs the script with {}", interpreter.name()));
    }
    (timeout != from.timeout).then(|| match timeout {
        Some(timeout) => format!("its timeout is {timeout} s"),
        None => "it has no timeout".into(),
    })
}
