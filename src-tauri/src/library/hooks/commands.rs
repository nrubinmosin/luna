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

/// What a yes to `form` as the hook `name` would be given to.
pub fn library_hook_view(name: String, form: Form) -> Result<View, String> {
    here()?;
    Desk::here(true)?.view(&name, form)
}

/// The person's yes to what `library_hook_view` showed: `digest`, run by
/// `program`, in these accounts besides those ticked already. `source`: the
/// script of the accounts' own hook that it takes the place of.
#[allow(clippy::too_many_arguments)]
pub fn library_hook_approve(
    name: String,
    form: Form,
    digest: String,
    program: String,
    accounts: Vec<String>,
    source: Option<String>,
    new: bool,
) -> Result<Listing, String> {
    here()?;
    let _editing = crate::account_settings::editing()?;
    Desk::here(false)?.approve(&name, form, &digest, &program, accounts, source, new)
}

/// The accounts whose tick the person set or cleared, and no others: a window
/// that shows an older state changes nothing that was not clicked in it.
pub fn library_hook_accounts(name: String, tick: Vec<String>, untick: Vec<String>) -> Result<Listing, String> {
    here()?;
    let _editing = crate::account_settings::editing()?;
    Desk::here(false)?.tick(&name, &tick, &untick)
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
    Desk::here(false)?.rename(&name, &to)
}

/// Takes the hook out of every account and into the backups.
pub fn library_hook_delete(name: String) -> Result<Listing, String> {
    here()?;
    let _editing = crate::account_settings::editing()?;
    Desk::here(false)?.delete(&name)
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

fn no_hook(name: &str) -> String {
    format!("There is no approved hook {name} any more.")
}

fn picked(path: &str) -> Result<Picked, String> {
    let text = script_text(read_script(path, MAX_SCRIPT)?)?;
    let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or_default();
    Ok(Picked { script: fit_script_name(name), text })
}

impl Desk {
    pub(super) fn view(&self, name: &str, form: Form) -> Result<View, String> {
        check_name(name)?;
        let version = Version::new(form)?;
        let digest = version.digest();
        let interpreter = version.form.interpreter;
        let program = self.machine.find(interpreter);
        let command = |provider| match &program {
            Some(program) => self.machine.command(provider, &version, program, &self.store.script(&digest, &version.form.script)),
            None => Command { words: Vec::new(), problem: Some(format!("no {} found on this PC", interpreter.name())) },
        };
        let (claude, codex) = (command(Provider::Claude), command(Provider::Codex));
        let index = self.store.index()?;
        index.free(&digest, name)?;
        let approved = index.hooks.get(name).and_then(|item| self.store.version(&item.digest).ok()).map(|v| v.form.text);
        Ok(View { digest, claude, codex, notes: notes(&version.form, cfg!(windows)), approved, program })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn approve(
        self,
        name: &str,
        form: Form,
        digest: &str,
        program: &str,
        accounts: Vec<String>,
        source: Option<String>,
        new: bool,
    ) -> Result<Listing, String> {
        check_name(name)?;
        check_skill_name(name)?;
        let mut index = self.store.index()?;
        if new && (index.hooks.contains_key(name) || kept_names(&self.dirs)?.iter().any(|kept| kept == name)) {
            return Err(format!("There is already a hook called {name}."));
        }
        let version = Version::new(form)?;
        if version.digest() != digest || self.machine.find(version.form.interpreter).as_deref() != Some(program) {
            return Err("This is no longer what you were shown. Look at the hook again.".into());
        }
        index.free(digest, name)?;
        let was = index.hooks.get(name).cloned();
        accounts.iter().try_for_each(|key| self.account(key).map(drop))?;
        let ticked = was.iter().flat_map(|item| item.accounts.clone());
        let accounts = ticked.chain(accounts).collect();
        let before = was.as_ref().and_then(|item| self.store.version(&item.digest).ok());
        self.store.put(&version)?;
        write_folder(&self.dirs, name, &version.form, before.as_ref().map(|v| &v.form))?;
        let source = source.or(was.and_then(|item| item.source));
        index.hooks.insert(name.into(), Item { digest: digest.into(), program: program.into(), accounts, source });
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
                for entry in [index.laid(key, name).now, index.laid(key, name).next].into_iter().flatten() {
                    index.used(&entry.digest, key, self.now);
                }
                index.set_laid(key, name, Laid::default());
                index.untick(name, key);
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
        let moved = rename_folder(&self.dirs, name, to)?;
        index.rename(name, to);
        if let Err(e) = self.store.save(&index) {
            let back = if moved { rename_folder(&self.dirs, to, name).map(drop) } else { Ok(()) };
            return Err(back.map_or_else(|left| format!("{e}. The folder is called {to} now: {left}"), |()| e.clone()));
        }
        crate::log::info("library", &format!("the hook {name} is called {to} now"));
        Ok(self.listing(index, "", BTreeMap::new()))
    }

    pub(super) fn delete(self, name: &str) -> Result<Listing, String> {
        check_name(name)?;
        let mut index = self.store.index()?;
        index.hooks.remove(name);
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
        let form =
            Form { event: at.event.clone(), matcher, timeout: script.timeout, interpreter: script.interpreter, script: script_name, text };
        let form = Version::new(form)?.form;
        let (mut equal, mut other) = (Vec::new(), Vec::new());
        for account in &self.accounts {
            let key = account_key(account.provider, &account.name);
            let own = match read(account) {
                Ok(files) => files.running(&form.event, &form.matcher, &script.path),
                Err(why) => {
                    other.push(OtherOwn { account: key, why });
                    continue;
                }
            };
            let why = own.iter().find_map(|(_, _, own)| match own {
                Err(why) => Some(why.clone()),
                Ok(own) => differs(&form, own.interpreter, own.timeout),
            });
            match why {
                Some(why) => other.push(OtherOwn { account: key, why }),
                None if !own.is_empty() => equal.push(key),
                None => {}
            }
        }
        Ok(Shared { form, source: script.path, equal, other })
    }

    /// Every hook as it stands. `said`: what became of `of` just now on the
    /// accounts, which another look would not tell.
    pub(super) fn listing(self, mut index: Index, of: &str, mut said: BTreeMap<String, Standing>) -> Listing {
        let desk = Desk { look: true, ..self };
        let (kept, problem) = match kept_names(&desk.dirs) {
            Ok(kept) => (kept, None),
            Err(why) => (Vec::new(), Some(why)),
        };
        let mut names: BTreeSet<_> = index.hooks.keys().cloned().chain(kept).collect();
        for account in &desk.accounts {
            names.extend(index.names_on(&account_key(account.provider, &account.name)));
        }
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
                let in_use = crate::account_use::running(&account.path);
                accounts.extend(standing.map(|standing| On { account: key, ticked, standing, in_use }));
            }
            let folder = approved.as_ref().filter(|_| problem.is_none()).map(|approved| match read_folder(&desk.dirs, &name) {
                Ok(None) => Folder::Gone,
                Ok(Some(form)) if Some(&form) == approved.form.as_ref() => Folder::Same,
                _ => Folder::Changed,
            });
            let deleted = approved.is_none() && !accounts.is_empty();
            hooks.push(SharedHook { name, approved, deleted, folder, accounts });
        }
        Listing { hooks, problem }
    }

    fn approved(&self, item: &Item) -> Approved {
        // By its own files: what lies beside them is a matter for each account.
        let version = self.store.read(&item.digest, false);
        let interpreter = version.as_ref().ok().map(|v| v.form.interpreter);
        let stands = match runs(Path::new(&item.program)) {
            true => Program::There,
            false => Program::Gone { found: interpreter.and_then(|i| self.machine.find(i)) },
        };
        Approved {
            digest: item.digest.clone(),
            program: item.program.clone(),
            stands,
            outdated: version.as_ref().is_ok_and(Version::outdated),
            broken: version.as_ref().err().filter(|bad| matches!(bad, Bad::Wrong(_))).cloned().map(String::from),
            form: version.ok().map(|v| v.form),
        }
    }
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
