//! What the window asks of the Library's hooks. Only it does: no session can,
//! and an environment refuses each of these.

use super::*;
use crate::account_settings::hook_files::{library_digests, read_script, HookFiles};
use luna_window::account_hooks::{HookFile, Place};

fn here() -> Result<(), String> {
    match crate::core_volume::root() {
        Some(_) => Err("The Library's hooks belong to This PC.".into()),
        None => Ok(()),
    }
}

/// How the hooks stand. Writes nothing.
pub fn library_hooks() -> Result<Listing, String> {
    here()?;
    let desk = Desk::here(true)?;
    let index = desk.store.index()?;
    Ok(desk.listing(index, "", BTreeMap::new()))
}

/// What a yes to `form` as the hook `name` would be given to, with a tick for
/// `accounts` besides those that have one. `replaces`: the account's own hook
/// that it is made from.
pub fn library_hook_view(name: String, form: Form, accounts: Vec<String>, replaces: Option<Replaced>) -> Result<View, String> {
    here()?;
    Desk::here(true)?.view(&name, form, accounts, replaces)
}

/// The person's yes to what `library_hook_view` showed: `digest`, run by
/// `program`, with what `covers` says it does in each account.
#[allow(clippy::too_many_arguments)]
pub fn library_hook_approve(
    name: String,
    form: Form,
    digest: String,
    program: String,
    accounts: Vec<String>,
    replaces: Option<Replaced>,
    new: bool,
    covers: Vec<Covered>,
) -> Result<Listing, String> {
    here()?;
    let _editing = crate::account_settings::editing()?;
    sent(Desk::here(false)?.approve(&name, form, &digest, &program, accounts, replaces, new, &covers))
}

/// The accounts whose tick the person set or cleared, and no others: a window
/// that shows an older state changes nothing that was not clicked in it.
/// `environment`: the id of the one that they are in; None: This PC.
pub fn library_hook_accounts(name: String, tick: Vec<String>, untick: Vec<String>, environment: Option<String>) -> Result<Listing, String> {
    here()?;
    let _editing = crate::account_settings::editing()?;
    let desk = Desk::here(false)?;
    match environment {
        Some(id) => sent(desk.tick_away(&name, &id, &tick, &untick)),
        None => desk.tick(&name, &tick, &untick),
    }
}

/// What the environments are to have is sent at once to those that answer.
fn sent(done: Result<Listing, String>) -> Result<Listing, String> {
    if done.is_ok() {
        crate::environments::monitor::hooks_changed();
    }
    done
}

/// What the person made of a hook that waits for them on one account.
pub fn library_hook_settle(name: String, account: String, choice: Choice) -> Result<Listing, String> {
    here()?;
    let _editing = crate::account_settings::editing()?;
    Desk::here(false)?.choose(&name, &account, choice)
}

/// The hook as the Library's folder has it now.
pub fn library_hook_look(name: String) -> Result<Form, String> {
    here()?;
    read_folder(&Dirs::current(), &name)?.ok_or_else(|| format!("The Library's folder has no hook {name} any more."))
}

/// The Library's folder gets the approved version back.
pub fn library_hook_put_back(name: String) -> Result<Listing, String> {
    here()?;
    let _editing = crate::account_settings::editing()?;
    let desk = Desk::here(false)?;
    let index = desk.store.index()?;
    let item = index.hooks.get(&name).ok_or_else(|| no_hook(&name))?;
    write_folder(&desk.dirs, &name, &desk.store.version(&item.digest)?.form, None)?;
    Ok(desk.listing(index, "", BTreeMap::new()))
}

/// The hook under another name. Nothing changes in the accounts, whose entries
/// do not hold it, so it takes no new yes.
pub fn library_hook_rename(name: String, to: String) -> Result<Listing, String> {
    here()?;
    let _editing = crate::account_settings::editing()?;
    sent(Desk::here(false)?.rename(&name, &to))
}

/// What deleting the hook would do in each account that has it. Writes nothing.
pub fn library_hook_reach(name: String) -> Result<Vec<Covered>, String> {
    here()?;
    let mut desk = Desk::here(true)?;
    let index = desk.store.index()?;
    Ok(desk.without(&index, &name).1)
}

/// Takes the hook out of every account and into the backups. `covers`: what
/// the person was told of it.
pub fn library_hook_delete(name: String, covers: Vec<Covered>) -> Result<Listing, String> {
    here()?;
    let _editing = crate::account_settings::editing()?;
    sent(Desk::here(false)?.delete(&name, &covers))
}

/// A script that the person picked by its path.
pub fn library_hook_script(path: String) -> Result<Picked, String> {
    here()?;
    picked(&path)
}

/// One of an account's own hooks as a hook of the Library's would have it.
/// Writes nothing.
pub fn library_hook_share(provider: Provider, name: String, account_id: String, file: HookFile, at: Place) -> Result<Shared, String> {
    here()?;
    Desk::here(true)?.share(provider, &name, &account_id, file, &at)
}

pub(super) fn no_hook(name: &str) -> String {
    format!("There is no approved hook {name} any more.")
}

fn picked(path: &str) -> Result<Picked, String> {
    let text = script_text(read_script(path, MAX_SCRIPT)?)?;
    let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or_default();
    Ok(Picked { script: fit_script_name(name), text })
}

impl Desk {
    pub(super) fn view(&mut self, name: &str, form: Form, accounts: Vec<String>, replaces: Option<Replaced>) -> Result<View, String> {
        check_name(name)?;
        check_skill_name(name)?;
        let version = Version::new(form)?;
        let digest = version.digest();
        let interpreter = version.form.interpreter;
        let program = self.machine.find(interpreter);
        let command = |provider| match &program {
            Some(program) => self.command(provider, &version, &digest, program),
            None => Command { words: Vec::new(), problem: Some(format!("no {} found on this PC", interpreter.name())) },
        };
        let (claude, codex) = (command(Provider::Claude), command(Provider::Codex));
        let mut index = self.store.index()?;
        self.free(&index, &digest, name)?;
        let approved = index.hooks.get(name).map(|item| {
            let Approved { digest, form, program, stands, claude, codex, .. } = self.approved(item);
            Was { digest, form, program, there: stands == Program::There, claude, codex }
        });
        let notes = notes(&version.form, cfg!(windows));
        let covers = self.offer(&mut index, name, (version, &digest, program.as_deref()), accounts, replaces);
        Ok(View { digest, claude, codex, notes, codex_asks: !self.trusts, approved, covers, program })
    }

    /// The index with a yes to this version in it, and what that comes to.
    fn offer(
        &mut self,
        index: &mut Index,
        name: &str,
        (version, digest, program): (Version, &str, Option<&str>),
        accounts: Vec<String>,
        replaces: Option<Replaced>,
    ) -> Vec<Covered> {
        let was = index.hooks.remove(name);
        let id = was.as_ref().map_or_else(|| crate::secret::random_hex(16), |item| item.id.clone());
        let accounts: BTreeSet<_> = was.iter().flat_map(|item| item.accounts.clone()).chain(accounts).collect();
        let (before, environments) = was.map(|item| (item.replaces, item.environments)).unwrap_or_default();
        let (replaces, program_) = (replaces.or(before), program.unwrap_or_default().into());
        let item = Item { id, digest: digest.into(), program: program_, accounts: accounts.clone(), replaces, environments };
        // One that is not ticked gets nothing by a yes.
        index.hooks.insert(name.into(), item.clone());
        let away = self.places().covered(index, name, Some(&item), true);
        self.offered = Some((digest.into(), version));
        let mut covers = self.covers(index, name, accounts);
        self.offered = None;
        if program.is_none() {
            // No yes can be given, so nothing comes of it anywhere.
            covers.iter_mut().filter(|c| !matches!(c.standing, Some(Standing::Away { .. }))).for_each(|c| c.standing = None);
        } else {
            covers.extend(away);
        }
        covers
    }

    /// The index without the hook, and what that comes to.
    pub(super) fn without(&mut self, index: &Index, name: &str) -> (Index, Vec<Covered>) {
        let accounts = index.accounts_of(name);
        let mut index = index.clone();
        let item = index.hooks.remove(name);
        let mut covers = self.covers(&index, name, accounts);
        covers.extend(self.places().covered(&index, name, item.as_ref(), false));
        (index, covers)
    }

    fn command(&self, provider: Provider, version: &Version, digest: &str, program: &str) -> Command {
        self.machine.command(provider, version, program, &self.store.script(digest, &version.form.script))
    }

    fn free(&self, index: &Index, digest: &str, name: &str) -> Result<(), String> {
        index.free(digest, name, |key| self.account(key).is_ok())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn approve(
        mut self,
        name: &str,
        form: Form,
        digest: &str,
        program: &str,
        accounts: Vec<String>,
        replaces: Option<Replaced>,
        new: bool,
        covers: &[Covered],
    ) -> Result<Listing, String> {
        check_name(name)?;
        check_skill_name(name)?;
        let mut index = self.store.index()?;
        let there = index.hooks.contains_key(name) || kept_names(&self.dirs)?.iter().any(|kept| kept == name);
        if new && there {
            return Err(format!("There is already a hook called {name}."));
        }
        let version = Version::new(form)?;
        if version.digest() != digest || self.machine.find(version.form.interpreter).as_deref() != Some(program) {
            return Err("This is no longer what you were shown. Look at the hook again.".into());
        }
        self.free(&index, digest, name)?;
        // Under its old name in a window that did not hear of a rename, it
        // would be a second hook beside the renamed one.
        if !new && !there {
            return Err(format!("There is no hook called {name} any more. It may have been renamed: close this and look at the list."));
        }
        accounts.iter().try_for_each(|key| self.account(key).map(drop))?;
        let before = index.hooks.get(name).and_then(|item| self.store.version(&item.digest).ok());
        // An account ticked in another window, or the hook that was to give
        // way changed since: the yes was to something else.
        same(&self.offer(&mut index, name, (version.clone(), digest, Some(program)), accounts, replaces), covers)?;
        self.store.put(&version)?;
        write_folder(&self.dirs, name, &version.form, before.as_ref().map(|v| &v.form))?;
        self.store.save(&index)?;
        self.settled(index, name)
    }

    pub(super) fn tick(self, name: &str, tick: &[String], untick: &[String]) -> Result<Listing, String> {
        tick.iter().try_for_each(|key| self.account(key).map(drop))?;
        let mut index = self.store.index()?;
        let item = index.hooks.get_mut(name).ok_or_else(|| no_hook(name))?;
        item.accounts.extend(tick.iter().cloned());
        item.accounts.retain(|key| !untick.contains(key));
        self.store.save(&index)?;
        self.settled(index, name)
    }

    /// What the person clicked, written at once wherever it concerns.
    fn settled(self, mut index: Index, name: &str) -> Result<Listing, String> {
        let mut said = BTreeMap::new();
        for account in &self.accounts {
            let settled = self.settle(&mut index, account, name, How { adds: true, ..How::default() });
            said.extend(outcome(account, settled));
        }
        self.store.save(&index)?;
        Ok(self.listing(index, name, said))
    }

    pub(super) fn choose(self, name: &str, key: &str, choice: Choice) -> Result<Listing, String> {
        let mut index = self.store.index()?;
        let here = self.account(key).is_ok();
        if !here && choice == Choice::Keep && index.laid(key, name) != Laid::default() {
            // Nothing there can be looked at, and its record would wait for good.
            self.let_go(&mut index, name, key);
            self.store.save(&index)?;
            return Ok(self.listing(index, name, BTreeMap::new()));
        }
        let account = self.account(key)?;
        let settled = match &choice {
            Choice::PutBack { remove, revision, effects } => {
                let put_back = Some((remove.as_slice(), revision.as_deref()));
                self.settle(&mut index, account, name, How { adds: true, told: effects.as_ref(), put_back })?
            }
            Choice::Keep => {
                let stands = self.settle(&mut index, account, name, How::default())?;
                if !matches!(stands, Some(Standing::Changed { .. })) {
                    return Err("The account has the hook as Luna wrote it. Look at it again.".into());
                }
                self.let_go(&mut index, name, key);
                None
            }
            Choice::TakeOut { effects } => {
                index.untick(name, key);
                self.store.save(&index)?;
                self.settle(&mut index, account, name, How { told: Some(effects), ..How::default() })?
            }
            Choice::Update { effects } => {
                if !index.hooks.get(name).is_some_and(|item| item.accounts.contains(key)) {
                    return Err(format!("{name} is no longer ticked for {}.", account.name));
                }
                self.settle(&mut index, account, name, How { adds: true, told: Some(effects), ..How::default() })?
            }
        };
        let said = outcome(account, Ok(settled)).into_iter().collect();
        self.store.save(&index)?;
        Ok(self.listing(index, name, said))
    }

    /// What the account has is its own from now on. It may run the script all
    /// the same, so the version has its days from now.
    fn let_go(&self, index: &mut Index, name: &str, key: &str) {
        let Laid { now, next } = index.laid(key, name);
        for entry in [now, next].into_iter().flatten() {
            index.used(&entry.digest, key, self.now);
        }
        index.set_laid(key, name, Laid::default());
        index.untick(name, key);
    }

    pub(super) fn rename(self, name: &str, to: &str) -> Result<Listing, String> {
        check_name(to)?;
        check_skill_name(to)?;
        let mut index = self.store.index()?;
        if !index.hooks.contains_key(name) {
            return Err(no_hook(name));
        }
        if name == to {
            return Ok(self.listing(index, "", BTreeMap::new()));
        }
        if index.knows(to) {
            return Err(format!("There is already a hook called {to}."));
        }
        let moved = !self.moved_before(&index, name, to) && rename_folder(&self.dirs, name, to)?;
        index.rename(name, to);
        if let Err(e) = self.store.save(&index) {
            let back = if moved { rename_folder(&self.dirs, to, name).map(drop) } else { Ok(()) };
            return Err(back.map_or_else(|left| format!("{e}. The folder is called {to} now: {left}"), |()| e.clone()));
        }
        if let Some(item) = index.hooks.get(to) {
            renamed_away(&self, &item.id, to);
        }
        crate::log::info("library", &format!("the hook {name} is called {to} now"));
        Ok(self.listing(index, "", BTreeMap::new()))
    }

    /// The folder went to the new name, and Luna ended before it noted that.
    fn moved_before(&self, index: &Index, name: &str, to: &str) -> bool {
        let approved = || self.store.version(&index.hooks.get(name)?.digest).ok();
        read_folder(&self.dirs, name).is_ok_and(|old| old.is_none())
            && read_folder(&self.dirs, to).is_ok_and(|new| new.is_some() && new == approved().map(|version| version.form))
    }

    pub(super) fn delete(mut self, name: &str, covers: &[Covered]) -> Result<Listing, String> {
        check_name(name)?;
        let index = self.store.index()?;
        let (index, now) = self.without(&index, name);
        same(&now, covers)?;
        self.store.save(&index)?;
        let dirs = self.dirs.clone();
        let listing = self.settled(index, name)?;
        delete_folder(&dirs, name)?;
        // Without the folder, only an entry that is still there is listed.
        let left = |hook: &SharedHook| hook.name != name || hook.deleted;
        Ok(Listing { hooks: listing.hooks.into_iter().filter(left).collect(), ..listing })
    }

    pub(super) fn share(&self, provider: Provider, name: &str, account_id: &str, file: HookFile, at: &Place) -> Result<Shared, String> {
        let read = |account: &AccountInfo| HookFiles::read(&self.accounts_root, account.provider, &account.name);
        let account = self.account(&account_key(provider, name))?;
        let files = read(account)?;
        if files.id() != account_id {
            return Err("This is no longer the account you opened.".into());
        }
        let (matcher, script) = files.script_at(file, at).map_err(|why| format!("The Library cannot take this hook over: {why}."))?;
        if !library_digests(&script.path).is_empty() {
            return Err("This hook runs a script of the Library's already.".into());
        }
        let Picked { script: script_name, text } = picked(&script.path)?;
        let (event, timeout, interpreter) = (at.event.clone(), script.timeout, script.interpreter);
        let replaces = Replaced { event: event.clone(), matcher: matcher.clone(), timeout, interpreter, source: script.path };
        let form = Version::new(Form { event, matcher, timeout, interpreter, script: script_name, text })?.form;
        let (mut equal, mut other) = (Vec::new(), Vec::new());
        for account in &self.accounts {
            let key = account_key(account.provider, &account.name);
            let own = match read(account) {
                Ok(files) => files.running(&replaces.source),
                Err(why) => {
                    other.push(OtherOwn { account: key, why });
                    continue;
                }
            };
            let own: Vec<_> = own.iter().filter(|run| run.named.at.event == replaces.event && run.matcher == replaces.matcher).collect();
            let why = own.iter().find_map(|run| match &run.script {
                Err(why) => Some(why.clone()),
                Ok(own) => differs(&replaces, own.interpreter, own.timeout),
            });
            match why {
                Some(why) => other.push(OtherOwn { account: key, why }),
                None if !own.is_empty() => equal.push(key),
                None => {}
            }
        }
        Ok(Shared { form, replaces, equal, other })
    }

    /// Every hook as it stands. `said`: what became of `of` just now on the
    /// accounts, which another look would not tell.
    pub(super) fn listing(self, mut index: Index, of: &str, mut said: BTreeMap<String, Standing>) -> Listing {
        let desk = Desk { look: true, ..self };
        let (kept, problem) = match kept_names(&desk.dirs) {
            Ok(kept) => (kept, None),
            Err(why) => (Vec::new(), Some(why)),
        };
        let mut names: BTreeSet<_> = index.hooks.keys().chain(&kept).cloned().collect();
        names.extend(index.laid.values().flat_map(BTreeMap::keys).cloned());
        let places = desk.places();
        names.extend(places.names(&index));
        // What does not fit into a Codex process is asked about there.
        let mut refused = BTreeMap::new();
        for account in desk.accounts.iter().filter(|a| a.provider == Provider::Codex) {
            let started = desk.started(&index, account).unwrap_or_default();
            for skipped in started.skipped {
                let why = skipped.detail.unwrap_or_else(|| skipped.reason.into());
                refused.insert((account_key(Provider::Codex, &account.name), skipped.hook.unwrap_or_default()), why);
            }
        }
        let mut hooks = Vec::new();
        for name in names {
            let item = index.hooks.get(&name).cloned();
            let approved = item.as_ref().map(|item| desk.approved(item));
            let there = approved.as_ref().is_some_and(|a| a.stands == Program::There);
            let mut accounts = Vec::new();
            for account in &desk.accounts {
                let key = account_key(account.provider, &account.name);
                let mut standing = outcome(account, desk.settle(&mut index, account, &name, How::default())).map(|(_, standing)| standing);
                if let (Some(Standing::Runs), true, Some(why)) = (&standing, there, refused.remove(&(key.clone(), name.clone()))) {
                    standing = Some(Standing::Asks { why });
                }
                if name == of {
                    standing = said.remove(&key).or(standing);
                }
                let ticked = item.as_ref().is_some_and(|item| item.accounts.contains(&key));
                accounts.extend(standing.map(|standing| On { account: key, ticked, standing }));
            }
            for key in index.accounts_of(&name).into_iter().filter(|key| desk.account(key).is_err()) {
                let ticked = item.as_ref().is_some_and(|item| item.accounts.contains(&key));
                let standing = Standing::Away { there: index.laid(&key, &name) != Laid::default() };
                accounts.push(On { account: key, ticked, standing });
            }
            let folder = approved.as_ref().filter(|_| problem.is_none()).map(|approved| match read_folder(&desk.dirs, &name) {
                Ok(None) => Folder::Gone,
                Ok(Some(form)) if Some(&form) == approved.form.as_ref() => Folder::Same,
                _ => Folder::Changed,
            });
            let away = places.of(&index, &name, item.as_ref());
            let deleted = approved.is_none() && !(accounts.is_empty() && away.is_empty());
            if approved.is_none() && !deleted && !kept.contains(&name) {
                continue;
            }
            hooks.push(SharedHook { name, approved, deleted, folder, accounts, away });
        }
        let running = desk.accounts.iter().filter(|a| crate::account_use::running(&a.path));
        let running = running.map(|a| account_key(a.provider, &a.name)).collect();
        Listing { hooks, problem, running, environments: places.environments() }
    }

    fn approved(&self, item: &Item) -> Approved {
        // By its own files: what lies beside them is a matter for each account.
        let version = self.store.read(&item.digest, false);
        let interpreter = version.as_ref().ok().map(|v| v.form.interpreter);
        let stands = match runs(Path::new(&item.program)) {
            true => Program::There,
            false => Program::Gone { found: interpreter.and_then(|i| self.machine.find(i)) },
        };
        let command = |provider| match &version {
            Ok(version) => self.command(provider, version, &item.digest, &item.program),
            Err(bad) => Command { words: Vec::new(), problem: Some(bad.clone().into()) },
        };
        Approved {
            digest: item.digest.clone(),
            program: item.program.clone(),
            stands,
            claude: command(Provider::Claude),
            codex: command(Provider::Codex),
            outdated: version.as_ref().is_ok_and(Version::outdated),
            broken: version.as_ref().err().filter(|bad| matches!(bad, Bad::Wrong(_))).cloned().map(String::from),
            form: version.ok().map(|v| v.form),
        }
    }
}

/// Whether what is done now is what the person was shown.
fn same(now: &[Covered], shown: &[Covered]) -> Result<(), String> {
    if now.len() == shown.len() && now.iter().zip(shown).all(|(now, shown)| now.agrees(shown)) {
        return Ok(());
    }
    Err("What this does in your accounts is no longer what you were shown. Look at the hook again.".into())
}

fn outcome(account: &AccountInfo, settled: Result<Option<Standing>, String>) -> Option<(String, Standing)> {
    let standing = settled.unwrap_or_else(|why| Some(Standing::Failed { why }))?;
    Some((account_key(account.provider, &account.name), standing))
}

/// What names a script's own folder, in the languages the interpreters read.
const BESIDE: [&str; 10] =
    ["$0", "${0", "BASH_SOURCE", "$PSScriptRoot", "$PSCommandPath", "__file__", "__dirname", "import.meta", "require('./", "require(\"./"];

pub(super) fn notes(form: &Form, windows: bool) -> Vec<Note> {
    let mut notes = BTreeSet::new();
    let mut note = |note, when: bool| when.then(|| notes.insert(note));
    note(Note::GitShell, windows && matches!(form.interpreter, Interpreter::Bash | Interpreter::Sh));
    note(Note::ReadsBesideIt, BESIDE.iter().any(|sign| form.text.contains(sign)));
    let Some(applies) = crate::codex::project_hooks::matcher_applies(&form.event) else { return notes.into_iter().collect() };
    note(Note::CodexNoMatcher, !applies && !form.matcher.is_empty());
    note(Note::CodexShort, matches!(form.event.as_str(), "SessionEnd" | "Interrupt"));
    if matches!(form.event.as_str(), "PreToolUse" | "PostToolUse" | "PermissionRequest") {
        // Names joined by `|` are each a tool's whole name to Codex; anything
        // else is a pattern, of which nothing is said here.
        let exact = form.matcher.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'|'));
        let names: Vec<_> = form.matcher.split('|').collect();
        let any = form.matcher.is_empty() || form.matcher == "*";
        let has = |of: &[&str]| exact && !any && names.iter().any(|name| of.contains(name));
        let edits = ["Edit", "Write", "apply_patch"];
        note(Note::CodexShell, has(&["Bash"]));
        note(Note::CodexEdits, any || has(&edits));
        let claude =
            |name: &&str| name.starts_with(|c: char| c.is_ascii_uppercase()) && !edits.contains(name) && !matches!(*name, "Bash" | "Agent");
        note(Note::CodexNoTool, exact && !any && names.iter().all(claude));
    }
    notes.into_iter().collect()
}
