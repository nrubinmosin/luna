//! The window's library commands: settings changed and laid out, an account's
//! own instructions taken in, and the library's own files read, written, made
//! and deleted.

use super::*;

/// What the library holds and where each copy stands, without writing.
pub fn library_overview() -> Result<Overview, String> {
    overview(false)
}

/// Reads placement on the receiving environment's core.
pub fn library_folder_overview() -> Result<Overview, String> {
    if crate::core_volume::root().is_none() {
        return Err("Environment folder placement requires a guest core.".into());
    }
    let mut found = library_overview()?;
    exchange::expect(&mut found);
    Ok(found)
}

/// A name already changed by the operator. Carry only the guest's own
/// folder rules. Never rename a source file or shared reach here.
pub fn library_move_folder_rules(provider: Option<Provider>, from: String, to: String) -> Result<(), String> {
    if crate::core_volume::root().is_none() {
        return Err("Environment folder rules require a guest core.".into());
    }
    if provider.is_some() {
        return Err("An account rename only moves rules on its own target.".into());
    }
    check_skill_name(&from)?;
    check_skill_name(&to)?;
    let _guard = lock()?;
    crate::settings::update_checked(|s| move_folder_skill_rules(&mut s.library, &from, &to))
}

fn move_folder_skill_rules(lib: &mut LibrarySettings, from: &str, to: &str) -> Result<(), String> {
    if from == to {
        return Ok(());
    }
    if lib.folders.iter().any(|f| f.skills.contains_key(from) && f.skills.contains_key(to)) {
        return Err(format!("A folder sets both {from} and {to}. Its old rules need review."));
    }
    rename_folder_skill(lib, from, to);
    Ok(())
}

pub(crate) fn rename_folder_account(lib: &mut LibrarySettings, from: &str, to: &str) {
    if from == to {
        return;
    }
    let from_off = format!("!{from}");
    let to_off = format!("!{to}");
    for reach in lib.folders.iter_mut().flat_map(|f| f.skills.values_mut()) {
        let target_set = reach.iter().any(|s| s == to || s == &to_off);
        if target_set {
            reach.retain(|s| s != from && s != &from_off);
        } else {
            for selector in reach {
                if selector == from {
                    *selector = to.into();
                } else if selector == &from_off {
                    *selector = to_off.clone();
                }
            }
        }
    }
}

/// Lays the library out: everything that needs no asking.
pub fn library_sync(confirmation: Option<String>) -> Result<Overview, String> {
    // Before the lock: the hooks take the accounts' first.
    hooks_everywhere();
    let _guard = lock_to_lay_out()?;
    if confirmation.is_some() && crate::core_volume::root().is_some() {
        return Err("Confirm guest inventory on This PC.".into());
    }
    overview_confirming(true, confirmation.as_deref().map(Confirmation::Token))
}

/// A pass as Sync makes one, for a caller that only needs it done. A file
/// changed in the library by another program — a model improving a skill
/// there — is seen by no window, and the accounts would keep the old copy
/// until a click in it.
fn laid_out(when: &str) -> Option<Overview> {
    match overview(true) {
        Err(e) => {
            crate::log::warn("library", &format!("laying the library out {when}: {e}"));
            None
        }
        // No window sees what a start's pass could not do (a backup that
        // would not write, so a changed copy not written over): the log says
        // each place once a run, as long as it stays so.
        Ok(o) => {
            if let Some(problem) = &o.source_problem {
                if failure_is_news(&o.root, problem) {
                    crate::log::warn("library", &format!("laying the library out {when}: {problem}"));
                }
                return None;
            }
            if let Some(pending) = &o.removal_confirmation {
                if failure_is_news(&o.root, &pending.message) {
                    crate::log::warn("library", &format!("laying the library out {when}: {}", pending.first_line()));
                }
                return None;
            }
            for place in o.places.iter().filter(|p| p.status == Status::Failed) {
                let problem = place.problem.as_deref().unwrap_or("no reason given");
                if failure_is_news(&place.dest, problem) {
                    crate::log::warn("library", &format!("laying the library out {when}: {} not laid out: {problem}", place.dest));
                }
            }
            Some(o)
        }
    }
}

/// A current copy has been verified, adopted, or written by this pass. Its
/// source is the entry selected by that pass, including identical copies.
pub(super) fn account_instructions(overview: &Overview, account_path: &str) -> Option<crate::applied::Applied> {
    use luna_window::dto::LibraryReceiptKind;
    let account = ident(Path::new(account_path));
    let place = overview.places.iter().find(|place| {
        place.status == Status::Current
            && place.instructions.is_some()
            && Path::new(&place.dest).parent().is_some_and(|parent| ident(parent) == account)
    })?;
    let name = place.instructions.clone()?;
    let overridden = match &place.target {
        Target::Account { provider: Provider::Codex, name } => overview.overridden.contains(name),
        _ => false,
    };
    Some(crate::applied::Item::LibraryAccount.with("Account instructions placed").with_receipt(vec![receipt(
        LibraryReceiptKind::Account,
        name,
        overridden.then_some("Codex reads AGENTS.override.md instead.".into()),
    )]))
}

/// Whether this place's failure, with this reason, is not what the log said
/// of it last in this run.
fn failure_is_news(dest: &str, problem: &str) -> bool {
    static SAID: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    said.insert(dest.to_string(), problem.to_string()).as_deref() != Some(problem)
}

/// A layout pass before a session starts on `account_path`, the account counted
/// as in use from before the pass waits for the lock until its process is
/// counted itself: a rename of the account that would go first waits for
/// the same lock and, finding it in use, refuses (accounts.rs). One that
/// went first, before it was counted, has moved the folder by the time the
/// pass is done: the start is refused then, not made on a folder that is
/// gone, which the CLI would make anew as an account signed in to nothing.
/// So is one whose folder went before the pass began: a start is never made
/// on an account folder that is not there.
pub fn lay_out_for(when: &str, account_path: &str) -> Result<(crate::account_use::Running, Option<crate::applied::Applied>), String> {
    let reserved = crate::account_use::running_on(account_path);
    #[cfg(test)]
    let made_up = !Path::new(account_path).is_dir() && !STRICT.with(|s| s.get());
    let instructions = laid_out(when).and_then(|overview| account_instructions(&overview, account_path));
    #[cfg(test)]
    if made_up {
        return Ok((reserved, instructions));
    }
    if !Path::new(account_path).is_dir() {
        return Err(format!("{account_path} is not there any more: the account was renamed or deleted as this session started"));
    }
    Ok((reserved, instructions))
}

#[cfg(test)]
thread_local! {
    /// The launch tests start sessions on account paths made up for them
    /// (`/golden/acc-claude`), never made on disk: in a test build, and only
    /// there, a start on a folder missing from the first goes on unless the
    /// test asks for the check as it is made outside tests.
    static STRICT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Points the library at another folder; empty = back to `<data>/library`.
/// Nothing is moved.
pub fn library_set_source(path: String) -> Result<Overview, String> {
    let path = path.trim().to_string();
    let volume = crate::core_volume::root();
    crate::core_volume::reject_override(volume, &path, &crate::paths::data_dir(), "library")?;
    if volume.is_some() {
        return library_overview();
    }
    if !path.is_empty() && !Path::new(&path).is_absolute() {
        return Err("The library's folder must be an absolute path".into());
    }
    let _guard = lock()?;
    let configured = (!path.is_empty()).then_some(path);
    let dirs = Dirs::for_source(configured.as_deref());
    let source = select_source(&dirs, || crate::settings::update(|s| s.library.source = configured))?;
    crate::log::info("library", &format!("library folder: {}", dirs.root.display()));
    overview_confirming(true, Some(Confirmation::SourceChanged(&source)))
}

/// Makes instructions, or none, one scope's choice for its accounts' own
/// file, or gives the choice up. The command names the scope, never a whole
/// reach: every other scope stays as it is.
pub fn library_choose_instructions(choice: InstructionsChoice) -> Result<Overview, String> {
    if let Some(n) = &choice.name {
        check_name(n)?;
    }
    let _guard = lock()?;
    crate::settings::update_checked(|s| choose_instructions(&mut s.library, &choice))?;
    overview_locked(true)
}

/// The accounts whose sessions get instructions for some roles; empty = none.
pub fn library_set_instructions(name: String, accounts: Vec<String>) -> Result<Overview, String> {
    check_name(&name)?;
    let _guard = lock()?;
    crate::settings::update_checked(|s| set_role_reach(&mut s.library, &name, accounts))?;
    overview_locked(true)
}

/// The accounts a skill goes into; empty = none.
pub fn library_set_accounts(skill: String, accounts: Vec<String>) -> Result<Overview, String> {
    check_skill_name(&skill)?;
    let reach = tidy_reach(accounts)?;
    change(|l| set_skill_reach(l, &skill, reach))
}

pub(crate) fn set_skill_reach(lib: &mut LibrarySettings, skill: &str, reach: Reach) {
    if reach.is_empty() {
        lib.skills.remove(skill);
    } else {
        lib.skills.insert(skill.into(), reach);
    }
}

/// For a chat, the file of Luna's that keeps the Library from being read. Its
/// name alone: the parser's words can quote it.
pub(crate) fn unread_file() -> Option<String> {
    let file = match crate::settings::get_checked() {
        Err(_) => "settings.json",
        Ok(s) => Ledger::read(&Dirs::for_source(s.library.source.as_deref())).err().map(|_| LEDGER_FILE)?,
    };
    Some(format!("{file} cannot be read, so no account is gone through. The user sees why in Library"))
}

/// `f` on the settings, for a chat that changes who gets `skills`, `saved`
/// once they are saved, and the pass after it: with what `f` answers, why the
/// accounts' copies of them are not all as the settings now say. The settings
/// are saved all the same.
pub(crate) fn change_reaches<T>(
    skills: &[&str],
    f: impl FnOnce(&mut crate::settings::Settings) -> Result<T, String>,
    saved: impl FnOnce(&T),
) -> Result<(T, Option<String>), String> {
    let (done, layout) = change_saying(f, saved)?;
    if let Some(why) = unread_file() {
        return Ok((done, Some(why)));
    }
    let left = match layout {
        Err(e) => Some(e),
        Ok(o) => {
            let failed = o.places.iter().filter(|p| p.status == Status::Failed && p.skill.as_deref().is_some_and(|s| skills.contains(&s)));
            o.source_problem
                .or_else(|| failed.into_iter().find_map(|p| p.problem.clone()))
                .or_else(|| o.removal_confirmation.map(|p| format!("It waits for the user, in Library: {}", p.first_line())))
                .or_else(|| o.not_removed.into_iter().next())
        }
    };
    Ok((done, left))
}

/// Lists a folder, saying nothing of any skill yet, or takes it off the list
/// with all it says.
pub fn library_set_folder(path: String, listed: bool) -> Result<Overview, String> {
    if !Path::new(&path).is_absolute() {
        return Err("A folder must be an absolute path".into());
    }
    if listed {
        check_placement_path(&path)?;
    }
    let on_disk = slugs_on_disk();
    let (selected_folder, layout) = change_with(|s| {
        let l = &mut s.library;
        // Kept before any goes, so that none passes to another.
        settle_slugs(l);
        let at = folder_at(&l.folders, &path);
        match (at, listed) {
            (Some(i), false) => {
                l.folders.remove(i);
                Ok(None)
            }
            (None, true) => {
                let mut taken: BTreeSet<String> = l.folders.iter().map(|f| f.slug.clone()).collect();
                taken.extend(on_disk);
                let slug = fresh_slug(&path, &taken);
                l.folders.push(LibraryFolder { path: path.clone(), slug, ..Default::default() });
                Ok(Some(path))
            }
            (Some(i), true) => Ok(Some(l.folders[i].path.clone())),
            (None, false) => Ok(None),
        }
    })?;
    let mut overview = layout?;
    overview.selected_folder = selected_folder;
    Ok(overview)
}

fn folder_at(folders: &[LibraryFolder], path: &str) -> Option<usize> {
    folders.iter().position(|f| f.path == path).or_else(|| folders.iter().position(|f| same_scope(Path::new(&f.path), Path::new(path))))
}

fn check_placement_path(path: &str) -> Result<(), String> {
    if let Some(home) = crate::core_volume::root() {
        check_guest_project(path, &home.join("projects"))?;
    }
    Ok(())
}

fn check_guest_project(path: &str, projects: &Path) -> Result<(), String> {
    let path = crate::boundary::absolute(path)?;
    let projects_real = std::fs::canonicalize(projects).map_err(|e| format!("Could not open ~/projects: {e}"))?;
    if !path.starts_with(projects) || !std::fs::canonicalize(&path).is_ok_and(|real| real.starts_with(&projects_real) && real.is_dir()) {
        return Err("Choose an existing folder in ~/projects.".into());
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Widened {
    pub selected_path: String,
    pub overview: Option<Overview>,
    pub layout_error: Option<String>,
}

impl Widened {
    pub(crate) fn discover_folders(&mut self) {
        if let Some(o) = &mut self.overview {
            o.discover_folders();
        }
    }
}

/// Stage this move's Codex destinations under the pass lock. Until they
/// are ready, the old folder settings and its working copies stay active.
pub fn library_widen_folder(path: String) -> Result<Widened, String> {
    let snapshot = crate::settings::get_checked()?;
    let folders = &snapshot.library.folders;
    let child = &folders[folder_at(folders, &path).ok_or_else(|| format!("{path} is not one of the library's folders"))?];
    let parent = folder_scope::parent_for(child.path.clone(), folder_scope::ScopeRoots::for_settings(&snapshot))?;
    check_placement_path(&parent)?;
    let on_disk = slugs_on_disk();
    let _guard = lock()?;
    let current = crate::settings::get_checked()?;
    if current.accounts_root != snapshot.accounts_root
        || serde_json::to_value(&current.library).ok() != serde_json::to_value(&snapshot.library).ok()
    {
        return Err("The Library or accounts changed. Try again.".into());
    }
    let mut next = current.library.clone();
    let selected_path = widen_folder(&mut next, &child.path, parent.clone(), on_disk)?;
    let dest = &next.folders[folder_at(&next.folders, &parent).expect("widen lists the parent")].path;
    let remaining = next.folders.iter().find(|f| f.path == child.path);
    let moved: BTreeSet<_> = child.skills.keys().filter(|n| !remaining.is_some_and(|f| f.skills.contains_key(*n))).cloned().collect();
    if !moved.is_empty() {
        let dirs = Dirs::for_source(next.source.as_deref());
        let prepared = crate::accounts::list_accounts().and_then(|accounts| prepare_widen(&dirs, next.clone(), accounts, dest, &moved));
        let layout_error = match prepared {
            Ok(o) => widen_layout_error(&o, dest),
            Err(e) => Some(e),
        };
        if layout_error.is_some() {
            return Ok(Widened { selected_path: child.path.clone(), overview: overview_locked(true).ok(), layout_error });
        }
    }
    let dest = dest.clone();
    if let Err(e) = crate::settings::update_checked(|s| {
        if s.accounts_root != current.accounts_root || serde_json::to_value(&s.library).ok() != serde_json::to_value(&current.library).ok()
        {
            return Err("The Library or accounts changed. Try again.".into());
        }
        s.library = next;
        Ok(())
    }) {
        return Ok(Widened { selected_path: child.path.clone(), overview: overview_locked(true).ok(), layout_error: Some(e) });
    }
    let layout = overview_locked(true);
    let (overview, layout_error) = match layout {
        Ok(o) => {
            let error = widen_layout_error(&o, &dest);
            (Some(o), error)
        }
        Err(e) => (overview_locked(false).ok(), Some(e)),
    };
    Ok(Widened { selected_path, overview, layout_error })
}

/// Why the parent's copies are not all in place. A copy that failed says so
/// itself: the question whether to remove the last copies of a kind, asked
/// when none could be laid out, only follows from it.
pub(super) fn widen_layout_error(o: &Overview, parent: &str) -> Option<String> {
    let missing =
        || o.places.iter().filter(|p| matches!(&p.target, Target::Folder { path, .. } if path == parent) && p.status != Status::Current);
    o.source_problem
        .clone()
        .or_else(|| missing().find(|p| p.status == Status::Failed).and_then(|p| p.problem.clone()))
        .or_else(|| o.removal_confirmation.as_ref().map(|p| p.first_line().to_owned()))
        .or_else(|| {
            let place = missing().next()?;
            Some(place.problem.clone().unwrap_or_else(|| format!("{} could not be laid out ({:?})", place.dest, place.status)))
        })
        .or_else(|| o.not_removed.first().cloned())
}

fn widen_folder(lib: &mut LibrarySettings, child: &str, parent: String, mut taken: BTreeSet<String>) -> Result<String, String> {
    let at = folder_at(&lib.folders, child).ok_or_else(|| format!("{child} is not one of the library's folders"))?;
    let parent_at = folder_at(&lib.folders, &parent);
    let conflicts: BTreeSet<_> = lib
        .folders
        .iter()
        .enumerate()
        .filter(|(i, f)| *i != at && [parent.as_str(), child].iter().any(|p| same_scope(Path::new(&f.path), Path::new(p))))
        .flat_map(|(_, f)| f.skills.keys().cloned())
        .collect();
    if !lib.folders[at].skills.is_empty() && lib.folders[at].skills.keys().all(|name| conflicts.contains(name)) {
        return Err("All of this folder's settings are also set on the parent. They stay here.".into());
    }
    settle_slugs(lib);
    taken.extend(lib.folders.iter().map(|f| f.slug.clone()));
    let mut child = lib.folders.remove(at);
    let outer = if let Some(i) = parent_at {
        &mut lib.folders[i - usize::from(i > at)]
    } else {
        let slug = fresh_slug(&parent, &taken);
        lib.folders.push(LibraryFolder { path: parent, slug, ..Default::default() });
        lib.folders.last_mut().expect("the parent just added")
    };
    child.skills.retain(|name, reach| {
        if conflicts.contains(name) {
            true
        } else {
            outer.skills.insert(name.clone(), std::mem::take(reach));
            false
        }
    });
    if child.skills.is_empty() {
        Ok(outer.path.clone())
    } else {
        let selected = child.path.clone();
        lib.folders.insert(at, child);
        Ok(selected)
    }
}

/// The accounts whose sessions in a listed folder get a skill (empty: none
/// of them), or — None — the folder saying nothing of it, so that they go by
/// what it is meant for and by the folders it lies in.
pub fn library_set_folder_skill(path: String, skill: String, accounts: Option<Vec<String>>) -> Result<Overview, String> {
    check_skill_name(&skill)?;
    if accounts.is_some() {
        check_placement_path(&path)?;
    }
    let reach = accounts.map(tidy_reach).transpose()?;
    change_with(|s| {
        let folders = &mut s.library.folders;
        let at = folder_at(folders, &path).ok_or_else(|| format!("{path} is not one of the library's folders"))?;
        let f = &mut folders[at];
        match reach {
            Some(reach) => f.skills.insert(skill, reach),
            None => f.skills.remove(&skill),
        };
        Ok(())
    })?
    .1
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFile {
    pub path: String,
    pub text: String,
    pub exists: bool,
    /// The library's folder it was read from, by its path and by its
    /// identity on its drive (`held::Dir::id`; empty: no folder there yet),
    /// and the sha256 of the bytes read (None: no file there): what a save
    /// bound to them (`library_write_checked`) holds the file to.
    pub root: String,
    pub root_id: String,
    pub revision: Option<String>,
}

/// The file the editor has open: `{"skill": name}`, `{"instructions": name}`
/// or `{"system": name}`, a system skill's override (system.rs).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Entry {
    Skill(String),
    Instructions(String),
    System(String),
}

/// `path`, a path under the library's root, as `inside` walks it down.
fn in_library_dir(dirs: &Dirs, path: &Path) -> Result<PathBuf, String> {
    let rel = path.strip_prefix(&dirs.root).map_err(|_| format!("{} lies outside the library", path.display()))?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    inside(&dirs.root, &parts.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Instructions, a skill's SKILL.md or a system skill's override, for the
/// editor: where there is no override yet, Luna's own text to start one from.
/// Opened as itself, relative to the held root (`read_held`): a link at it is
/// refused, not followed, and a FIFO there holds nothing up.
pub fn library_read(entry: Entry) -> Result<LibraryFile, String> {
    if let Entry::System(name) = &entry {
        luna_text(name)?;
    }
    read_bound(&Dirs::current(), &entry)
}

/// `entry`'s file with the identity of the library's folder it was read
/// from: the root opened once and held, its identity taken from that handle,
/// and the folders down to the file and the file opened relative to it (as
/// the save walks them, no link or junction among them), so the text and the
/// identity are of the same folder whatever a link at the root's path does
/// meanwhile, even back to where it led.
fn read_bound(dirs: &Dirs, entry: &Entry) -> Result<LibraryFile, String> {
    read_held(dirs, entry, || {})
}

/// `read_bound`, with `held` called once the root is held and before anything
/// is read through it: where a test moves the path from under the read.
fn read_held(dirs: &Dirs, entry: &Entry, held: impl FnOnce()) -> Result<LibraryFile, String> {
    use std::io::Read;
    let (folders, name) = place(entry, "")?;
    let system = matches!(entry, Entry::System(_));
    let mut path = dirs.root.clone();
    path.extend(&folders);
    path.push(&name);
    let (shown, root) = (path.to_string_lossy().into_owned(), dirs.root.to_string_lossy().into_owned());
    // Nothing there yet: an override starts from Luna's own text.
    let start = |root_id: String| -> Result<LibraryFile, String> {
        let text = match entry {
            Entry::System(name) => luna_text(name)?.to_string(),
            _ => String::new(),
        };
        Ok(LibraryFile { path: shown.clone(), text, exists: false, root: root.clone(), root_id, revision: None })
    };
    let at = |e: std::io::Error| format!("{}: {e}", dirs.root.display());
    // The root as it leads (it may be a link of the person's choosing); none
    // there is none read, the id empty.
    let mut dir = match dirs.open_root() {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return start(String::new()),
        Err(e) => return Err(at(e)),
    };
    let root_id = dir.id().map_err(at)?;
    held();
    let mut at_folder = dirs.root.clone();
    for folder in &folders {
        at_folder.push(folder);
        match dir.child_dir(folder, false).map_err(|e| format!("{}: {e}", at_folder.display()))? {
            Some(child) => dir = child,
            None => return start(root_id),
        }
    }
    let Some(file) = dir.open_file(&name).map_err(|e| format!("{shown}: {e}"))? else { return start(root_id) };
    if system {
        // The person's own file (system.rs `read_own_file`).
        match crate::secret::own_file(&file) {
            Ok(Ok(())) => {}
            Ok(Err(why)) => return Err(format!("{shown} is not a file of yours ({why}); the override is your own")),
            Err(e) => return Err(format!("{shown}: {e}")),
        }
    }
    let mut bytes = Vec::new();
    file.take(EDIT_MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("{shown}: {e}"))?;
    if bytes.len() as u64 > EDIT_MAX_BYTES {
        return Err(format!("{shown} is over {} KB, too large to open here", EDIT_MAX_BYTES / 1024));
    }
    let revision = Some(sha256_hex(&bytes));
    let text = String::from_utf8(bytes).map_err(|_| format!("{shown} is not UTF-8 text"))?;
    Ok(LibraryFile { path: shown, text, exists: true, root, root_id, revision })
}

/// What a save bound to its source came to: saved, with the revision now on
/// disk, or refused for `conflict` with nothing written. Once saved, the
/// library is laid out: its overview, or why laying it out failed
/// (`layout_error`), which leaves the save as it is.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Written {
    pub conflict: Option<String>,
    pub revision: Option<String>,
    pub overview: Option<Overview>,
    pub layout_error: Option<String>,
}

impl Written {
    pub(crate) fn discover_folders(&mut self) {
        if let Some(o) = &mut self.overview {
            o.discover_folders();
        }
    }
}

/// Saves the editor's text only into the library it was read from (`root`,
/// its path, and `root_id`, the folder's identity) and over the file as it
/// was read (`revision`, None: none there), under the library's lock
/// (`save_held`): a file changed on disk since, or a library folder changed
/// meanwhile (another path, a link there retargeted, a folder made again),
/// is a `conflict`, nothing written, for the window to keep its text and
/// offer to reload or overwrite. `force` (Overwrite) lets a changed file go,
/// never another library. This is the editor's only save on the core endpoint.
pub fn library_write_checked(
    entry: Entry,
    text: String,
    root: String,
    root_id: String,
    revision: Option<String>,
    force: bool,
) -> Result<Written, String> {
    if let Entry::System(name) = &entry {
        luna_text(name)?;
    }
    let _guard = lock()?;
    let dirs = Dirs::current();
    let revision = match save_held(&dirs, &entry, &text, &root, &root_id, revision.as_deref(), force)? {
        Ok(revision) => revision,
        Err((conflict, revision)) => return Ok(Written { conflict: Some(conflict), revision, overview: None, layout_error: None }),
    };
    if let Entry::System(name) = &entry {
        crate::log::info("library", &format!("system skill {name}: the override in {} saved", dirs.root.display()));
    }
    // Saved, whatever laying it out comes to: said apart.
    let (overview, layout_error) = match overview_locked(!matches!(entry, Entry::System(_))) {
        Ok(o) => (Some(o), None),
        Err(e) => (None, Some(e)),
    };
    Ok(Written { conflict: None, revision: Some(revision), overview, layout_error })
}

/// Where `entry`'s file lies under the library's root: its folders, then its
/// name; a system text's `text` held to the most it may hold.
fn place(entry: &Entry, text: &str) -> Result<(Vec<String>, String), String> {
    match entry {
        Entry::Skill(s) => {
            check_skill_name(s)?;
            Ok((vec!["skills".into(), s.clone()], SKILL_FILE.into()))
        }
        Entry::Instructions(i) => {
            check_name(i)?;
            Ok((vec![INSTRUCTIONS_DIR.into()], format!("{i}.md")))
        }
        Entry::System(name) => system_place(name, text).map(|(dirs, file)| (dirs, file.into())),
    }
}

/// Why nothing was saved, and the revision on disk now.
type Conflict = (String, Option<String>);

/// The save itself, under the library's lock: the library's folder opened
/// and held to `root_id`, the folders down to the file opened or made
/// relative to it (no link or junction among them), the file's revision
/// checked through that handle, the text written to a new temp file beside
/// it, the revision checked again, and the temp renamed onto the file's
/// name relative to the same handle: in place of what is there where a file
/// was read (or `force`), else only where nothing is. The revision on disk
/// now, or why not.
///
/// A program that writes the file without Luna's lock can still change it
/// between the last check and the rename, and lose that change to the save:
/// only Luna's own writers take the lock.
fn save_held(
    dirs: &Dirs,
    entry: &Entry,
    text: &str,
    root: &str,
    root_id: &str,
    revision: Option<&str>,
    force: bool,
) -> Result<Result<String, Conflict>, String> {
    use crate::held::Dir;
    use std::io::Write;
    let now = dirs.root.to_string_lossy();
    if now != root {
        return Ok(Err((format!("The library's folder is {now} now; this text was read from {root}. Nothing was saved."), None)));
    }
    let (folders, name) = place(entry, text)?;
    let (bytes, ledger) = Ledger::read(dirs)?;
    let at = |e: std::io::Error| format!("{}: {e}", dirs.root.display());
    let elsewhere = || -> Result<Result<String, Conflict>, String> {
        Ok(Err((
            format!(
                "{root} is not the folder this text was read from: it was made again, or a link there leads elsewhere now. \
                 Nothing was saved."
            ),
            None,
        )))
    };
    let library = match dirs.open_root() {
        Ok(dir) if !root_id.is_empty() && dir.id().map_err(at)? == root_id => dir,
        Ok(_) => return elsewhere(),
        // None there when it was read, and none now: made here, as itself.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && root_id.is_empty() => {
            if !dirs.is_default || bytes.is_some() {
                return Err(missing_folder(&dirs.root));
            }
            match dirs.make_root() {
                Ok(()) => Dir::open_itself(&dirs.root).map_err(at)?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return elsewhere(),
                Err(e) => return Err(at(e)),
            }
        }
        Err(e) => return Err(at(e)),
    };
    check_edit_source(dirs, &library, &ledger)?;
    let mut dir = library;
    let mut path = dirs.root.clone();
    for (depth, folder) in folders.iter().enumerate() {
        path.push(folder);
        let shown = path.display().to_string();
        let required =
            depth == 0 && ((folder == "skills" && ledger.has_skills()) || (folder == INSTRUCTIONS_DIR && ledger.has_instructions()));
        dir = dir.child_dir(folder, !required).map_err(|e| format!("{shown}: {e}"))?.ok_or_else(|| missing_folder(&path))?;
    }
    path.push(&name);
    let system = matches!(entry, Entry::System(_));
    // The file as it is through the held folder: anything but a plain file
    // refused, Overwrite or not, and for an override one of this user's
    // making (system.rs `read_own_file`).
    let on_disk = |dir: &Dir| -> Result<Option<String>, String> {
        use std::io::Read;
        let Some(file) = dir.open_file(&name).map_err(|e| format!("{}: {e}", path.display()))? else { return Ok(None) };
        if system {
            match crate::secret::own_file(&file) {
                Ok(Ok(())) => {}
                Ok(Err(why)) => return Err(format!("{} is not a file of yours ({why}); the override is your own", path.display())),
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
        let mut bytes = Vec::new();
        file.take(EDIT_MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Some(sha256_hex(&bytes)))
    };
    let changed = |now: Option<String>| -> Conflict {
        let why = match (&now, revision) {
            (None, _) => "The file was deleted on disk since it was opened. Nothing was saved.",
            (Some(_), None) => "A file was made at its name on disk since it was opened. Nothing was saved.",
            (Some(_), Some(_)) => "The file was changed on disk since it was opened. Nothing was saved.",
        };
        (why.into(), now)
    };
    let first = on_disk(&dir)?;
    if !force && first.as_deref() != revision {
        return Ok(Err(changed(first)));
    }
    let tmp = format!("{name}.{}{TMP_SUFFIX}", crate::secret::random_hex(8));
    // Private in the data dir's own `library/`, as `Dirs::write` has it; of
    // the folder's access in a library of the person's choosing.
    let mut file = dir.create_new(&tmp, dirs.root.starts_with(&dirs.data)).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Err(e) = file.write_all(text.as_bytes()).and_then(|()| file.sync_all()) {
        dir.remove_file(&file, &tmp);
        return Err(format!("{}: {e}", path.display()));
    }
    // The last look, right before the file is replaced.
    let last = match on_disk(&dir) {
        Ok(last) => last,
        Err(e) => {
            dir.remove_file(&file, &tmp);
            return Err(e);
        }
    };
    if !force && last.as_deref() != revision {
        dir.remove_file(&file, &tmp);
        return Ok(Err(changed(last)));
    }
    let replace = force || revision.is_some();
    match dir.rename(&dir, &file, &tmp, &name, replace) {
        Ok(()) => Ok(Ok(sha256_hex(text.as_bytes()))),
        Err(e) => {
            dir.remove_file(&file, &tmp);
            if e.kind() == std::io::ErrorKind::AlreadyExists && !replace {
                return Ok(Err(changed(on_disk(&dir).unwrap_or(None))));
            }
            Err(format!("{}: {e}", path.display()))
        }
    }
}

/// Saves what the editor has, then lays it out. A skill whose SKILL.md does
/// not do is still saved — it is the user's draft — and laid out nowhere until
/// it does. A system skill's override is laid out nowhere: it is served.
#[cfg(test)]
pub fn library_write(entry: Entry, text: String) -> Result<Overview, String> {
    if let Entry::System(name) = &entry {
        luna_text(name)?;
        let _guard = lock()?;
        let path = write_system(&Dirs::current(), name, &text)?;
        crate::log::info("library", &format!("system skill {name}: the override at {} saved", path.display()));
        return overview_locked(false);
    }
    let _guard = lock()?;
    write_entry(&Dirs::current(), &entry, &text)?;
    overview_locked(true)
}

/// A test save through the same held directories as the editor.
#[cfg(test)]
pub(super) fn write_entry(dirs: &Dirs, entry: &Entry, text: &str) -> Result<(), String> {
    write_entry_from_disk(dirs, entry, text, true)
}

fn write_entry_from_disk(dirs: &Dirs, entry: &Entry, text: &str, replace: bool) -> Result<(), String> {
    let file = read_bound(dirs, entry)?;
    save_held(dirs, entry, text, &file.root, &file.root_id, None, replace)?.map(|_| ()).map_err(|(problem, _)| problem)
}

fn check_edit_source(dirs: &Dirs, root: &crate::held::Dir, ledger: &Ledger) -> Result<(), String> {
    for (name, required) in [("skills", ledger.has_skills()), (INSTRUCTIONS_DIR, ledger.has_instructions())] {
        if required {
            let path = dirs.root.join(name);
            let child = root.child_dir(name, false).map_err(|e| format!("{}: {e}", path.display()))?;
            if child.is_none() {
                return Err(missing_folder(&path));
            }
        }
    }
    Ok(())
}

/// Why this text would not do as the override of the system text
/// `name`, so that Luna would serve its own in its place; None when it would.
pub fn library_check_system(name: String, text: String) -> Option<String> {
    luna_text(&name).err().or_else(|| check_override(&name, &text).err())
}

/// Luna's own text of a system skill and the library's override of it, to
/// compare.
pub fn library_system_compare(name: String) -> Result<SystemCompare, String> {
    luna_text(&name)?;
    compare_system(&Dirs::current(), &name)
}

/// Back to Luna's own text for a system skill: the override goes to Luna's
/// backups, or stays aside in `system/` where they would not take it whole,
/// which the overview names (`system_aside`).
pub fn library_system_reset(name: String) -> Result<Overview, String> {
    luna_text(&name)?;
    let _guard = lock()?;
    match reset_system(&Dirs::current(), &name)? {
        Some(Moved::Backup(saved)) => {
            crate::log::info("library", &format!("system skill {name}: back to Luna's own, the override kept in {}", saved.display()))
        }
        Some(Moved::Aside(kept)) => crate::log::warn(
            "library",
            &format!("system skill {name}: back to Luna's own, the override set aside at {}, not in the backups", kept.display()),
        ),
        None => {}
    }
    overview_locked(false)
}

pub fn library_new_skill(name: String) -> Result<Overview, String> {
    let name = name.trim().to_string();
    check_name(&name)?;
    let _guard = lock()?;
    let dirs = Dirs::current();
    let dir = in_library_dir(&dirs, &dirs.skills().join(&name))?;
    if std::fs::symlink_metadata(&dir).is_ok() {
        return Err(format!("The library already has a skill named {name}"));
    }
    let text = format!(
        "---\nname: {name}\ndescription: What this skill does and when to use it. The model reads only this line until it decides to.\n---\n\n# {name}\n\nThe steps, rules and examples to follow.\n"
    );
    write_entry_from_disk(&dirs, &Entry::Skill(name.clone()), &text, false)?;
    // A place left by a skill of the name deleted by hand is not the new one's.
    if crate::settings::get().library.runs_on.skills.contains_key(&name) {
        crate::settings::update(|s| {
            s.library.runs_on.skills.remove(&name);
        })?;
    }
    overview_locked(false)
}

/// Takes a skill out of the library — into the backups — and out of every
/// list; Luna's copies of it go too.
pub fn library_delete_skill(name: String) -> Result<Overview, String> {
    check_skill_name(&name)?;
    let _guard = lock()?;
    let dirs = Dirs::current();
    delete_skill_folder(&dirs, &name)?;
    crate::settings::update(|s| forget_skill(&mut s.library, &name))?;
    crate::log::info("library", &format!("skill {name} taken out of the library"));
    overview_locked(true)
}

/// What the settings keep of skill `name` gone: its reach, its audience,
/// where it runs and what each folder says of it.
pub(super) fn forget_skill(lib: &mut LibrarySettings, name: &str) {
    lib.skills.remove(name);
    lib.audience.skills.remove(name);
    lib.runs_on.skills.remove(name);
    for f in &mut lib.folders {
        f.skills.remove(name);
    }
}

/// Skill `from` renamed `to` in the settings: its reach, audience, where it
/// runs, and what each folder says of it.
fn rename_skill(lib: &mut LibrarySettings, from: &str, to: &str) {
    if let Some(reach) = lib.skills.remove(from) {
        lib.skills.insert(to.to_string(), reach);
    }
    if let Some(audience) = lib.audience.skills.remove(from) {
        lib.audience.skills.insert(to.to_string(), audience);
    }
    move_place(&mut lib.runs_on.skills, from, to);
    rename_folder_skill(lib, from, to);
}

fn rename_folder_skill(lib: &mut LibrarySettings, from: &str, to: &str) {
    for f in &mut lib.folders {
        if let Some(reach) = f.skills.remove(from) {
            f.skills.insert(to.to_string(), reach);
        }
    }
}

/// What a skill's rename came to, once it had begun to change anything.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// Folder, SKILL.md and settings renamed.
    Committed,
    /// A step failed and everything done before it was undone: as it was.
    RolledBack,
    /// A step failed and undoing what was done failed too: `why` says what
    /// is left where.
    RollbackFailed,
}

/// A skill's rename as it went, with the overview after it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Renamed {
    pub outcome: Outcome,
    pub why: Option<String>,
    pub overview: Option<Overview>,
}

impl Renamed {
    pub(crate) fn discover_folders(&mut self) {
        if let Some(o) = &mut self.overview {
            o.discover_folders();
        }
    }
}

/// The most of a SKILL.md a rename reads to rewrite its name.
const SKILL_MAX_BYTES: u64 = 1024 * 1024;

/// Renames a skill: its folder, the `name` of its SKILL.md where that named
/// it, and what the settings say of it. Refused, with nothing changed, where
/// the skill's folder or anything in it is a link, a junction or not a plain
/// file or folder (system.rs `inside`, `plain_tree`), where the new name is
/// taken, and where SKILL.md names it and could not be made to name the new
/// one. The folder moves without replacing (files.rs `rename_no_replace`):
/// a folder of the new name made meanwhile fails the move. Then SKILL.md and
/// the settings, each step undone if a later one fails (`RolledBack`); an
/// undo that fails is said as such (`RollbackFailed`), with what is left
/// where. Its copies go by the pass after: those of the old name, still as
/// Luna wrote them, are taken out, and the new name's laid out. The native
/// window's alone (native/panels.rs).
pub fn library_rename_skill(from: String, to: String) -> Result<Renamed, String> {
    let to = to.trim().to_string();
    check_name(&from)?;
    check_name(&to)?;
    let _guard = lock()?;
    if from == to {
        return Ok(Renamed { outcome: Outcome::Committed, why: None, overview: Some(overview_locked(false)?) });
    }
    let (outcome, why) = rename_skill_in(&Dirs::current(), &from, &to, |change| crate::settings::update(|s| change(&mut s.library)))?;
    match outcome {
        Outcome::Committed => crate::log::info("library", &format!("skill {from} renamed {to}")),
        Outcome::RolledBack => crate::log::warn("library", &format!("skill {from} not renamed {to}: {}", why.as_deref().unwrap_or(""))),
        Outcome::RollbackFailed => {
            crate::log::warn("library", &format!("skill {from} renamed {to} only partly: {}", why.as_deref().unwrap_or("")))
        }
    }
    Ok(Renamed { outcome, why, overview: overview_locked(true).ok() })
}

/// The rename's steps under `dirs`, the settings changed by `settings`.
/// Err: refused before anything changed.
fn rename_skill_in(
    dirs: &Dirs,
    from: &str,
    to: &str,
    settings: impl FnOnce(&dyn Fn(&mut LibrarySettings)) -> Result<(), String>,
) -> Result<(Outcome, Option<String>), String> {
    let old = inside(&dirs.root, &["skills", from])?;
    match std::fs::symlink_metadata(&old) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(format!("The library has no skill named {from}")),
        Err(e) => return Err(format!("{}: {e}", old.display())),
        Ok(m) if crate::boundary::is_link(&m) || !m.is_dir() => {
            return Err(format!("{} is a link or not a folder — Luna leaves it alone", old.display()));
        }
        Ok(_) => {}
    }
    plain_tree(&old)?;
    let new = inside(&dirs.root, &["skills", to])?;
    if std::fs::symlink_metadata(&new).is_ok() {
        return Err(format!("The library already has a skill named {to}"));
    }
    // Read as itself, before anything moves: a FIFO put in its place since
    // `plain_tree` is refused, not waited on with the lock held.
    let was = read_plain(&old.join(SKILL_FILE), SKILL_MAX_BYTES + 1)?;
    let rewritten = match was.as_deref() {
        None => None,
        Some(bytes) if bytes.len() as u64 > SKILL_MAX_BYTES => {
            return Err(format!("SKILL.md is over {} KB: nothing was renamed", SKILL_MAX_BYTES / 1024));
        }
        Some(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => renamed(text, from, to)?,
            Err(_) => return Err("SKILL.md is not UTF-8 text: nothing was renamed".into()),
        },
    };
    rename_no_replace(&old, &new).map_err(|e| format!("{} to {}: {e}", old.display(), new.display()))?;
    let file = new.join(SKILL_FILE);
    // Back as it was, as far as it goes: the file's old text, then the folder.
    let undo = |text: bool| -> Result<(), String> {
        if let (true, Some(bytes)) = (text, was.as_deref()) {
            dirs.write(&file, bytes).map_err(|e| format!("SKILL.md is left saying {to}: {e}"))?;
        }
        rename_no_replace(&new, &old).map_err(|e| format!("the folder is left at {}: {e}", new.display()))
    };
    let failed = |e: String, text: bool| match undo(text) {
        Ok(()) => Ok((Outcome::RolledBack, Some(e))),
        Err(left) => Ok((Outcome::RollbackFailed, Some(format!("{e}; and undoing it failed: {left}")))),
    };
    if let Some(text) = &rewritten {
        if let Err(e) = dirs.write(&file, text.as_bytes()) {
            return failed(e, false);
        }
    }
    if let Err(e) = settings(&|lib| rename_skill(lib, from, to)) {
        return failed(e, rewritten.is_some());
    }
    Ok((Outcome::Committed, None))
}

/// The library's folder of skill `name` into the backups and gone, if it is
/// there: refused, nothing touched, where it or the library's `skills` is a
/// link or junction (`deletable`).
fn delete_skill_folder(dirs: &Dirs, name: &str) -> Result<(), String> {
    let dir = dirs.skills().join(name);
    deletable(dirs, &dir)?;
    if std::fs::symlink_metadata(&dir).is_ok() {
        // All of it, a temp-named file of the person's too: the folder goes
        // whole.
        let files = read_dir_files_all(&dir)?;
        back_up(dirs, &dir, &files)?;
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// A library skill's folder fit to delete: neither it nor the library's
/// `skills` a link or junction, through which the deletion would take what
/// it leads to (an account's own skills, say).
fn deletable(dirs: &Dirs, dir: &Path) -> Result<(), String> {
    no_link_between(&dirs.root, dir).map_err(|e| format!("The skill was not deleted: {e}"))?;
    match std::fs::symlink_metadata(dir) {
        Ok(m) if crate::boundary::is_link(&m) => {
            Err(format!("The skill was not deleted: {} is a link or junction — Luna deletes nothing through it", dir.display()))
        }
        Ok(m) if !m.is_dir() => Err(format!("The skill was not deleted: {} is not a folder", dir.display())),
        _ => Ok(()),
    }
}

/// New instructions, blank and going nowhere until written and picked for an
/// account. A reach left in the settings by a file of the name deleted by
/// hand goes: new instructions start from none.
pub fn library_new_instructions(name: String) -> Result<Overview, String> {
    let name = name.trim().to_string();
    check_name(&name)?;
    let _guard = lock()?;
    let dirs = Dirs::current();
    let path = in_library_dir(&dirs, &dirs.instructions_file(&name))?;
    if std::fs::symlink_metadata(&path).is_ok() {
        return Err(format!("The library already has instructions named {name}"));
    }
    write_entry_from_disk(&dirs, &Entry::Instructions(name.clone()), "", false)?;
    crate::settings::update(|s| forget_instructions(&mut s.library, &name))?;
    overview_locked(false)
}

/// What the settings keep of instructions `name` gone: its reach, its
/// audience and where it runs; one made anew under the name inherits none.
pub(super) fn forget_instructions(lib: &mut LibrarySettings, name: &str) {
    lib.instructions.remove(name);
    lib.audience.instructions.remove(name);
    lib.runs_on.instructions.remove(name);
}

/// Instructions `from` renamed `to` in the settings: their reach, audience
/// and place move with them, or the next pass would take for every session's
/// what is given per session, or for every place's what runs in one.
pub(super) fn rename_instructions(lib: &mut LibrarySettings, from: &str, to: &str) {
    if let Some(reach) = lib.instructions.remove(from) {
        lib.instructions.insert(to.to_string(), reach);
    }
    if let Some(audience) = lib.audience.instructions.remove(from) {
        lib.audience.instructions.insert(to.to_string(), audience);
    }
    move_place(&mut lib.runs_on.instructions, from, to);
}

/// Renames instructions, their reach with them. Their copies stay as they
/// are: the ledger knows a copy by where it lies, not by what it came from.
pub fn library_rename_instructions(from: String, to: String) -> Result<Overview, String> {
    let to = to.trim().to_string();
    check_name(&from)?;
    check_name(&to)?;
    let _guard = lock()?;
    let dirs = Dirs::current();
    let (old, new) = (dirs.instructions_file(&from), dirs.instructions_file(&to));
    if from == to {
        return overview_locked(false);
    }
    if std::fs::symlink_metadata(&new).is_ok() {
        return Err(format!("The library already has instructions named {to}"));
    }
    std::fs::rename(&old, &new).map_err(|e| format!("{}: {e}", old.display()))?;
    // The file and its reach move together or not at all: the file renamed
    // without its reach would take every one of its copies out.
    let moved = crate::settings::update(|s| rename_instructions(&mut s.library, &from, &to));
    if let Err(e) = moved {
        let _ = std::fs::rename(&new, &old);
        return Err(e);
    }
    crate::log::info("library", &format!("instructions {from} renamed {to}"));
    overview_locked(true)
}

/// Takes instructions out of the library — into the backups — and out of the
/// settings. The accounts they went to get the next closest instructions, or
/// none; Luna's copies of them are replaced or go.
pub fn library_delete_instructions(name: String) -> Result<Overview, String> {
    check_name(&name)?;
    let _guard = lock()?;
    let dirs = Dirs::current();
    let path = dirs.instructions_file(&name);
    if let Some(files) = read_at(&path, true)? {
        back_up(&dirs, &path, &files)?;
        std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    crate::settings::update(|s| forget_instructions(&mut s.library, &name))?;
    crate::log::info("library", &format!("instructions {name} taken out of the library"));
    overview_locked(true)
}

/// Opens the library's folder, or a skill's, in the file manager — for the
/// files beside SKILL.md, which the editor does not cover.
pub fn library_open(skill: Option<String>) -> Result<(), String> {
    let _guard = lock()?;
    let dirs = Dirs::current();
    let dir = directory_to_open(&dirs, skill)?;
    crate::desktop::open_directory(&dir)
}

fn directory_to_open(dirs: &Dirs, skill: Option<String>) -> Result<PathBuf, String> {
    if skill.is_none() && dirs.is_default && Ledger::read(dirs)?.0.is_none() && open_source(dirs, true)?.is_none() {
        dirs.make_root().map_err(|e| format!("{}: {e}", dirs.root.display()))?;
    }
    let dir = match skill {
        Some(s) => {
            check_skill_name(&s)?;
            dirs.skills().join(s)
        }
        None => dirs.root.clone(),
    };
    list_source(&dir, true)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_folder_is_private_from_the_moment_it_is_made() {
        let dirs = open_data("library");
        let opened = directory_to_open(&dirs, None).unwrap();
        assert!(crate::secret::is_private_for_test(&opened));
        std::fs::remove_dir_all(&opened).unwrap();
        let entry = Entry::Instructions("one".into());
        save_held(&dirs, &entry, "x", &dirs.root.to_string_lossy(), "", None, true).unwrap().unwrap();
        assert!(crate::secret::is_private_for_test(&dirs.root));
        assert_eq!(std::fs::read(dirs.instructions_file("one")).unwrap(), b"x");
        // A folder the person chose keeps the access they gave it.
        let theirs = Dirs { root: dirs.data.join("theirs"), is_default: false, ..dirs.clone() };
        theirs.make_root().unwrap();
        assert!(!crate::secret::is_private_for_test(&theirs.root));
        std::fs::remove_dir_all(&dirs.data).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn library_folder_lookup_keeps_linux_names_with_backslashes_distinct() {
        let folders = [
            LibraryFolder { path: "/home/agent/projects/site/app".into(), ..Default::default() },
            LibraryFolder { path: r"/home/agent/projects/site\app".into(), ..Default::default() },
        ];
        assert_eq!(folder_at(&folders, "/home/agent/projects/site/app"), Some(0));
        assert_eq!(folder_at(&folders, r"/home/agent/projects/site\app"), Some(1));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn guest_placement_paths_cannot_leave_projects_by_spelling_or_link() {
        let f = Fixture::new("guest-placement-path");
        let projects = f.base.join("projects");
        let site = projects.join("site");
        std::fs::create_dir_all(&site).unwrap();
        let outside = f.base.join("projects-other");
        std::fs::create_dir(&outside).unwrap();
        let link = projects.join("escape");
        link_dir(&link, &outside);
        assert!(check_guest_project(site.to_str().unwrap(), &projects).is_ok());
        for path in [&outside, &link, &projects.join("missing"), &site.join("../../projects-other")] {
            assert!(check_guest_project(path.to_str().unwrap(), &projects).is_err(), "{}", path.display());
        }
        unlink_dir(&link);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn widen_folder_honors_real_nested_exclusions_and_parent_alias_conflicts() {
        let f = Fixture::new("widen-real-scope");
        let project = f.base.join("project");
        let child = project.join("app");
        let inner = child.join("private");
        std::fs::create_dir_all(&inner).unwrap();
        let alias = f.base.join("alias");
        link_dir(&alias, &project);
        let folder = |path: &Path, skills| LibraryFolder { path: path.to_string_lossy().into_owned(), skills, ..Default::default() };
        let mut lib = LibrarySettings {
            folders: vec![
                folder(&child, skills(&["review", "audit"])),
                folder(&alias, BTreeMap::from([("audit".into(), Vec::new())])),
                folder(&alias.join("app/private"), BTreeMap::from([("review".into(), Vec::new())])),
            ],
            ..Default::default()
        };
        widen_folder(&mut lib, child.to_str().unwrap(), project.to_string_lossy().into_owned(), BTreeSet::new()).unwrap();
        assert_eq!(lib.folders.len(), 3, "the parent alias is already listed");
        assert_eq!(lib.folders[0].skills, skills(&["audit"]));
        assert_eq!(lib.folders[1].skills["review"], all());
        f.skill("review", "v1");
        f.run(&lib, &mut Ledger::default(), true);
        for a in &f.accounts {
            let result = folder_args(&f.dirs, &lib, a, inner.to_str().unwrap(), Role::Helper);
            assert!(result.receipt.iter().all(|r| r.kind != luna_window::dto::LibraryReceiptKind::Skill || r.name != "review"));
            assert!(result.plugins.is_empty());
            let allowed = folder_args(&f.dirs, &lib, a, child.to_str().unwrap(), Role::Helper);
            match a.provider {
                Provider::Claude => assert!(allowed.plugins.iter().any(|plugin| plugin.skills.contains_key("review"))),
                Provider::Codex => {
                    assert!(allowed.receipt.iter().any(|r| r.kind == luna_window::dto::LibraryReceiptKind::Skill && r.name == "review"));
                    assert!(result.hidden.iter().any(|p| p.contains("/review/SKILL.md")));
                }
            }
        }
        unlink_dir(&alias);
    }

    #[test]
    fn guest_rename_changes_only_folder_rules_and_keeps_destination_rules() {
        let mut lib = LibrarySettings {
            skills: skills(&["review"]),
            folders: vec![LibraryFolder {
                skills: BTreeMap::from([
                    ("review".into(), reach(&["all", "!codex/old"])),
                    ("keep".into(), reach(&["codex/old", "!codex/new"])),
                ]),
                ..Default::default()
            }],
            ..Default::default()
        };
        move_folder_skill_rules(&mut lib, "review", "renamed").unwrap();
        rename_folder_account(&mut lib, "codex/old", "codex/new");
        assert_eq!(lib.skills, skills(&["review"]));
        assert_eq!(lib.folders[0].skills["renamed"], reach(&["all", "!codex/new"]));
        assert_eq!(lib.folders[0].skills["keep"], reach(&["!codex/new"]));
        assert!(move_folder_skill_rules(&mut lib, "renamed", "keep").is_err());
        assert!(lib.folders[0].skills.contains_key("renamed"));
    }

    #[test]
    fn widen_folder_replaces_the_repository_and_cleans_up_its_codex_plugin() {
        let f = Fixture::new("scope-slug");
        let parent = f.base.join("project");
        let child = parent.join("app");
        std::fs::create_dir_all(child.join(".git")).unwrap();
        f.skill("review", "Review it.");
        let mut lib = LibrarySettings {
            folders: vec![LibraryFolder { path: child.to_str().unwrap().into(), skills: skills(&["review"]), slug: "app".into() }],
            ..Default::default()
        };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        let old = codex_plugin_dir(&f.accounts[1], "app");
        assert!(old.join("skills/review/SKILL.md").is_file());
        assert!(old.join(".codex-plugin/plugin.json").is_file());

        let selected =
            widen_folder(&mut lib, child.to_str().unwrap(), parent.to_str().unwrap().into(), BTreeSet::from(["project".into()])).unwrap();
        assert_eq!(selected, parent.to_str().unwrap());
        assert_eq!(lib.folders.len(), 1);
        assert_eq!(lib.folders[0].slug, "project-2");
        assert_eq!(lib.folders[0].skills, skills(&["review"]));
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        let widened = codex_plugin_dir(&f.accounts[1], "project-2");
        assert!(widened.join("skills/review/SKILL.md").is_file());
        assert!(widened.join(".codex-plugin/plugin.json").is_file());
        assert!(!old.join("skills/review/SKILL.md").exists());
        assert!(!old.join(".codex-plugin/plugin.json").exists());

        let later = parent.join("new-repository");
        std::fs::create_dir_all(later.join(".git")).unwrap();
        let start = |account| folder_args(&f.dirs, &lib, account, later.to_str().unwrap(), Role::Chat);
        assert!(start(&f.accounts[1]).args.iter().any(|arg| arg == "plugins.project-2@rm-luna.enabled=true"));
        assert_eq!(start(&f.accounts[0]).plugins.len(), 1);
    }

    /// The command works on Luna's own settings, so it runs from a second name
    /// of this executable, in a folder that is then its data folder. A macOS
    /// build keeps its data elsewhere.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn library_widen_folder_keeps_the_repository_until_its_parent_is_saved() {
        const CHILD: &str = "LUNA_WIDEN_TEST";
        let exe = std::env::current_exe().unwrap();
        if std::env::var_os(CHILD).is_none() {
            let home = exe.parent().unwrap().join(format!("luna-widen-{}", std::process::id()));
            std::fs::create_dir_all(&home).unwrap();
            let own = home.join(exe.file_name().unwrap());
            if std::fs::hard_link(&exe, &own).is_err() {
                std::fs::copy(&exe, &own).unwrap();
            }
            let name = "library::commands::tests::library_widen_folder_keeps_the_repository_until_its_parent_is_saved";
            let output = std::process::Command::new(&own).args(["--exact", name]).env(CHILD, "1").output().unwrap();
            let _ = std::fs::remove_dir_all(&home);
            assert!(output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"), "{output:?}");
            return;
        }

        let data = crate::paths::data_dir();
        assert_eq!(data, exe.parent().unwrap());
        let f = Fixture::new("widen-command");
        f.skill("review", "v1");
        let project = f.base.join("project");
        let app = project.join("app");
        for repo in ["app", "landing"] {
            std::fs::create_dir_all(project.join(repo).join(".git")).unwrap();
        }
        let app_path = app.to_string_lossy().into_owned();
        let listed = LibraryFolder { path: app_path.clone(), slug: "app".into(), skills: skills(&["review"]) };
        crate::settings::update(|s| {
            s.accounts_root = Some(f.base.join("accounts").to_string_lossy().into_owned());
            s.library.source = Some(f.dirs.root.to_string_lossy().into_owned());
            s.library.folders = vec![listed];
        })
        .unwrap();
        let copy = |slug: &str| codex_plugin_dir(&f.accounts[1], slug).join("skills/review/SKILL.md").is_file();
        overview(true).unwrap();
        assert!(copy("app"));
        let paths = || crate::settings::get_checked().unwrap().library.folders.into_iter().map(|f| f.path).collect::<Vec<_>>();
        let refused = |why: &[&str]| {
            let widened = library_widen_folder(app_path.clone()).unwrap();
            let error = widened.layout_error.unwrap();
            assert!(why.iter().all(|part| error.contains(part)), "{error}");
            assert_eq!(widened.selected_path, app_path);
            assert!(widened.overview.is_some());
            assert_eq!(paths(), [app_path.as_str()]);
            assert!(copy("app") && !copy("project"));
        };

        // The parent answers too late.
        let held = folder_scope::hold::path(&project);
        refused(&["could not be checked", "Try again"]);
        drop(held);

        // The settings will not write: what stands where their lock goes is no file.
        let lock = data.join("settings.json.lock");
        std::fs::remove_file(&lock).unwrap();
        std::fs::create_dir(&lock).unwrap();
        refused(&["settings lock"]);
        std::fs::remove_dir(&lock).unwrap();

        let widened = library_widen_folder(app_path.clone()).unwrap();
        assert_eq!(widened.layout_error, None);
        assert_eq!(widened.selected_path, project.to_string_lossy());
        assert_eq!(paths(), [project.to_string_lossy()]);
        assert!(copy("project") && !copy("app"));
    }

    #[test]
    fn widen_folder_keeps_shared_keys_at_each_level_and_moves_only_unique_keys() {
        let mut child_skills = skills(&["review", "release"]);
        child_skills.insert("hidden".into(), vec![]);
        let mut lib = LibrarySettings {
            folders: vec![
                LibraryFolder { path: "/project/app".into(), skills: child_skills, slug: "app".into() },
                LibraryFolder {
                    path: "/project".into(),
                    skills: BTreeMap::from([("review".into(), reach(&["codex"]))]),
                    slug: "project".into(),
                },
            ],
            ..Default::default()
        };
        let selected = widen_folder(&mut lib, "/project/app", "/project".into(), BTreeSet::new()).unwrap();
        assert_eq!(selected, "/project/app");
        assert_eq!(lib.folders[0].skills, skills(&["review"]));
        assert_eq!(lib.folders[1].skills["review"], reach(&["codex"]));
        assert_eq!(lib.folders[1].skills["release"], all());
        assert_eq!(lib.folders[1].skills["hidden"], Vec::<String>::new());
        assert_eq!(lib.folders[0].slug, "app");
        assert_eq!(lib.folders[1].slug, "project");
        let before = serde_json::to_value(&lib).unwrap();
        assert!(widen_folder(&mut lib, "/project/app", "/project".into(), BTreeSet::new()).is_err());
        assert!(widen_folder(&mut lib, "/gone", "/project".into(), BTreeSet::new()).is_err());
        assert_eq!(serde_json::to_value(&lib).unwrap(), before);
    }

    /// `skills/` or a skill's folder planted as a link to an account's: the
    /// editor's read and save are refused, and nothing is written there.
    #[test]
    fn the_editor_reads_and_writes_nothing_through_a_link() {
        let f = Fixture::new("editor-links");
        f.skill("review", "v1");
        let elsewhere = f.account(0).join("skills");
        std::fs::create_dir_all(elsewhere.join("taken")).unwrap();
        std::fs::write(elsewhere.join("taken").join(SKILL_FILE), "theirs").unwrap();
        // A skill's folder that is a link.
        link_dir(&f.dirs.skills().join("taken"), &elsewhere.join("taken"));
        let entry = Entry::Skill("taken".into());
        assert!(read_bound(&f.dirs, &entry).err().unwrap().contains("link"));
        assert!(write_entry(&f.dirs, &entry, "mine").unwrap_err().contains("link"));
        assert_eq!(std::fs::read_to_string(elsewhere.join("taken").join(SKILL_FILE)).unwrap(), "theirs");
        // A plain one beside it still reads and saves.
        let review = Entry::Skill("review".into());
        assert!(read_bound(&f.dirs, &review).unwrap().text.contains("v1"));
        write_entry(&f.dirs, &review, "v2").unwrap();
        // SKILL.md itself a link to a file: neither read nor replaced.
        #[cfg(unix)]
        {
            let md = f.dirs.skills().join("review").join(SKILL_FILE);
            std::fs::remove_file(&md).unwrap();
            std::os::unix::fs::symlink(elsewhere.join("taken").join(SKILL_FILE), &md).unwrap();
            assert!(read_bound(&f.dirs, &review).err().unwrap().contains("link"));
            assert!(write_entry(&f.dirs, &review, "mine").unwrap_err().contains("link"));
            assert_eq!(std::fs::read_to_string(elsewhere.join("taken").join(SKILL_FILE)).unwrap(), "theirs");
        }
        let _ = std::fs::remove_dir(f.dirs.skills().join("taken")).or_else(|_| std::fs::remove_file(f.dirs.skills().join("taken")));
    }

    #[test]
    fn properties_can_read_the_exact_imported_skill_name() {
        let f = Fixture::new("editor-imported-name");
        f.skill("Code Review", "read the change");
        let read = read_bound(&f.dirs, &Entry::Skill("Code Review".into())).unwrap();
        assert!(read.exists && read.text.contains("read the change"));
        assert!(read_bound(&f.dirs, &Entry::Skill("../Code Review".into())).is_err());
    }

    /// A save is bound to the file as it was read and to the library it was
    /// read from: changed, made or deleted on disk since, or another library,
    /// it is refused and nothing is written; Overwrite lets a changed file
    /// go, never another library.
    #[test]
    fn a_save_holds_to_the_file_and_the_library_it_was_read_from() {
        let f = Fixture::new("editor-revision");
        f.skill("review", "v1");
        let entry = Entry::Skill("review".into());
        let read = read_bound(&f.dirs, &entry).unwrap();
        let (root, id) = (read.root.clone(), read.root_id.clone());
        assert_eq!(root, f.dirs.root.to_string_lossy());
        assert!(!id.is_empty());
        let file = f.dirs.skills().join("review").join(SKILL_FILE);
        let save = |entry: &Entry, text: &str, revision: Option<&str>, force: bool| {
            save_held(&f.dirs, entry, text, &root, &id, revision, force).unwrap()
        };
        // Changed by another program meanwhile.
        f.skill("review", "edited elsewhere");
        let theirs = std::fs::read_to_string(&file).unwrap();
        let refused = save(&entry, "mine", read.revision.as_deref(), false).unwrap_err();
        assert!(refused.0.contains("changed on disk"), "{}", refused.0);
        assert_eq!(refused.1, read_bound(&f.dirs, &entry).unwrap().revision);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
        let saved = save(&entry, "mine", read.revision.as_deref(), true).expect("Overwrite");
        assert_eq!(
            (std::fs::read_to_string(&file).unwrap().as_str(), Some(saved)),
            ("mine", read_bound(&f.dirs, &entry).unwrap().revision)
        );
        // Another library, Overwrite or not.
        assert!(save_held(&f.dirs, &entry, "x", "/elsewhere", &id, None, true).unwrap().is_err());
        // A new file is saved only while none is there.
        let new = Entry::Instructions("fresh".into());
        assert_eq!(read_bound(&f.dirs, &new).unwrap().revision, None);
        f.instructions("fresh", "made meanwhile");
        assert!(save(&new, "mine", None, false).unwrap_err().0.contains("made at its name"));
        assert_eq!(std::fs::read_to_string(f.dirs.instructions_file("fresh")).unwrap(), "made meanwhile");
        // Deleted on disk.
        std::fs::remove_file(f.dirs.instructions_file("fresh")).unwrap();
        let rev = Some(sha256_hex(b"made meanwhile"));
        assert!(save(&new, "mine", rev.as_deref(), false).unwrap_err().0.contains("deleted"));
        save(&new, "mine", None, false).unwrap();
        assert_eq!(std::fs::read_to_string(f.dirs.instructions_file("fresh")).unwrap(), "mine");
        // No temp file is left beside either.
        let left = |dir: &Path| std::fs::read_dir(dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(TMP_SUFFIX));
        assert!(!left(&f.dirs.instructions()) && !left(&f.dirs.skills().join("review")));
    }

    /// The library a link of the person's choosing, retargeted between the
    /// read and the save to another library holding the same file (the same
    /// revision), or its folder made again at the same path: the save is
    /// refused, Overwrite or not, and neither folder is written into.
    #[test]
    fn a_save_goes_into_no_folder_but_the_one_read_from() {
        let f = Fixture::new("editor-retarget");
        let (one, two, link) = (f.base.join("one"), f.base.join("two"), f.base.join("lib"));
        for lib in [&one, &two] {
            std::fs::create_dir_all(lib.join("skills").join("review")).unwrap();
            std::fs::write(lib.join("skills").join("review").join(SKILL_FILE), "v1").unwrap();
        }
        link_dir(&link, &one);
        let dirs = Dirs { root: link.clone(), data: f.dirs.data.clone(), is_default: false };
        let entry = Entry::Skill("review".into());
        let read = read_bound(&dirs, &entry).unwrap();
        let _ = std::fs::remove_dir(&link).or_else(|_| std::fs::remove_file(&link));
        link_dir(&link, &two);
        for force in [false, true] {
            let refused = save_held(&dirs, &entry, "mine", &read.root, &read.root_id, read.revision.as_deref(), force).unwrap();
            assert!(refused.unwrap_err().0.contains("not the folder"), "force {force}");
        }
        // The file's absence is bound too: a new one goes nowhere else either.
        let fresh = Entry::Instructions("fresh".into());
        let _ = std::fs::remove_dir(&link).or_else(|_| std::fs::remove_file(&link));
        link_dir(&link, &one);
        let none = read_bound(&dirs, &fresh).unwrap();
        let _ = std::fs::remove_dir(&link).or_else(|_| std::fs::remove_file(&link));
        link_dir(&link, &two);
        assert!(save_held(&dirs, &fresh, "mine", &none.root, &none.root_id, None, false).unwrap().is_err());
        for lib in [&one, &two] {
            assert_eq!(std::fs::read_to_string(lib.join("skills").join("review").join(SKILL_FILE)).unwrap(), "v1");
            assert!(!lib.join(INSTRUCTIONS_DIR).exists());
        }
        let _ = std::fs::remove_dir(&link).or_else(|_| std::fs::remove_file(&link));
        // Made again at the same path, with the same file in it.
        let dirs = Dirs { root: one.clone(), data: f.dirs.data.clone(), is_default: false };
        let read = read_bound(&dirs, &entry).unwrap();
        std::fs::rename(&one, f.base.join("aside")).unwrap();
        std::fs::create_dir_all(one.join("skills").join("review")).unwrap();
        std::fs::write(one.join("skills").join("review").join(SKILL_FILE), "v1").unwrap();
        let refused = save_held(&dirs, &entry, "mine", &read.root, &read.root_id, read.revision.as_deref(), false).unwrap();
        assert!(refused.unwrap_err().0.contains("not the folder"));
        assert_eq!(std::fs::read_to_string(one.join("skills").join("review").join(SKILL_FILE)).unwrap(), "v1");
        // The folder read from, though, takes it.
        let dirs = Dirs { root: f.base.join("aside"), data: f.dirs.data.clone(), is_default: false };
        let root = dirs.root.to_string_lossy().into_owned();
        save_held(&dirs, &entry, "mine", &root, &read.root_id, read.revision.as_deref(), false).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(dirs.skills().join("review").join(SKILL_FILE)).unwrap(), "mine");
    }

    /// The library a link of the person's choosing, retargeted to another
    /// library once the read holds the root (and, as a second case, back
    /// again): the text and the identity are of the folder held, never of the
    /// one the path leads to meanwhile.
    #[test]
    fn a_read_is_of_the_folder_held_whatever_the_path_does_meanwhile() {
        use crate::held::Dir;
        let f = Fixture::new("editor-read-retarget");
        let (one, two, link) = (f.base.join("one"), f.base.join("two"), f.base.join("lib"));
        for (lib, text) in [(&one, "from one"), (&two, "from two")] {
            std::fs::create_dir_all(lib.join("skills").join("review")).unwrap();
            std::fs::write(lib.join("skills").join("review").join(SKILL_FILE), text).unwrap();
        }
        let id_of = |p: &Path| Dir::open_followed(p).unwrap().id().unwrap();
        let relink = |to: &Path| {
            let _ = std::fs::remove_dir(&link).or_else(|_| std::fs::remove_file(&link));
            link_dir(&link, to);
        };
        link_dir(&link, &one);
        let dirs = Dirs { root: link.clone(), data: f.dirs.data.clone(), is_default: false };
        let entry = Entry::Skill("review".into());
        let read = read_held(&dirs, &entry, || relink(&two)).unwrap();
        assert_eq!((read.text.as_str(), read.root_id.as_str()), ("from one", id_of(&one).as_str()));
        assert_eq!(read.revision, Some(sha256_hex(b"from one")));
        // Away and back during the read: the same.
        relink(&one);
        let read = read_held(&dirs, &entry, || {
            relink(&two);
            relink(&one);
        })
        .unwrap();
        assert_eq!((read.text.as_str(), read.root_id.as_str()), ("from one", id_of(&one).as_str()));
        relink(&two);
        let read = read_held(&dirs, &entry, || relink(&one)).unwrap();
        assert_eq!((read.text.as_str(), read.root_id.as_str()), ("from two", id_of(&two).as_str()));
        let _ = std::fs::remove_dir(&link).or_else(|_| std::fs::remove_file(&link));
    }

    /// A save into a library that was not there when the file was read makes
    /// it; one made meanwhile by something else is not written into.
    #[test]
    fn a_library_not_there_when_read_is_made_by_the_save_alone() {
        let f = Fixture::new("editor-made");
        let dirs = Dirs { root: f.dirs.data.join("library"), data: f.dirs.data.clone(), is_default: true };
        let entry = Entry::Instructions("main".into());
        let read = read_bound(&dirs, &entry).unwrap();
        assert!(read.root_id.is_empty() && !read.exists);
        std::fs::create_dir_all(&dirs.root).unwrap();
        assert!(save_held(&dirs, &entry, "mine", &read.root, &read.root_id, None, true).unwrap().is_err());
        std::fs::remove_dir(&dirs.root).unwrap();
        save_held(&dirs, &entry, "mine", &read.root, &read.root_id, None, false).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(dirs.instructions_file("main")).unwrap(), "mine");
    }

    #[test]
    fn save_new_and_open_do_not_recreate_a_missing_source() {
        let f = Fixture::new("editor-missing-source");
        let entry = Entry::Skill("new".into());
        std::fs::create_dir_all(&f.dirs.data).unwrap();
        f.skill("review", "Review it.");
        let mut ledger = Ledger::default();
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        f.run(&lib, &mut ledger, true);
        ledger.save(&f.dirs).unwrap();

        for folder in [&f.dirs.root, &f.dirs.skills()] {
            let moved = f.base.join("original");
            std::fs::rename(folder, &moved).unwrap();
            let read = read_bound(&f.dirs, &entry).unwrap();
            let problem = missing_folder(folder);
            assert_eq!(save_held(&f.dirs, &entry, "x", &read.root, &read.root_id, None, true).unwrap_err(), problem);
            assert_eq!(write_entry_from_disk(&f.dirs, &entry, "x", false).unwrap_err(), problem);
            assert!(directory_to_open(&f.dirs, Some("review".into())).is_err());
            if folder == &f.dirs.root {
                assert_eq!(directory_to_open(&f.dirs, None).unwrap_err(), problem);
            } else {
                let default = Dirs { root: f.dirs.root.clone(), data: f.dirs.data.clone(), is_default: true };
                assert_eq!(directory_to_open(&default, None).unwrap(), f.dirs.root);
            }
            assert!(!folder.exists());
            assert!(f.read(1, "skills/review/SKILL.md").contains("Review it."));
            std::fs::rename(moved, folder).unwrap();
        }
    }

    /// A rename moves the folder and the whole `name` of SKILL.md, folded
    /// value and all, and its left-out places; refused with nothing changed
    /// where the new name is taken, a link is in the skill, or the name
    /// cannot be rewritten; undone where the settings fail.
    #[test]
    fn a_skill_is_renamed_whole_or_put_back() {
        let f = Fixture::new("rename-skill");
        let skill = |name: &str, text: &str| write_file(&f.dirs.skills().join(name).join(SKILL_FILE), text.as_bytes()).unwrap();
        skill("review", "---\nname: >-\n  review\ndescription: Reviews.\n---\nBody\n");
        let mut lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        let ok = |lib: &mut LibrarySettings| {
            let mut held = std::mem::take(lib);
            let out = rename_skill_in(&f.dirs, "review", "check", |change| {
                change(&mut held);
                Ok(())
            });
            *lib = held;
            out
        };
        assert_eq!(ok(&mut lib).unwrap(), (Outcome::Committed, None));
        let text = std::fs::read_to_string(f.dirs.skills().join("check").join(SKILL_FILE)).unwrap();
        assert_eq!(front_matter(&text).unwrap().0.as_deref(), Some("check"), "{text}");
        assert!(!text.contains("  review"), "the folded value's lines go: {text}");
        assert!(!f.dirs.skills().join("review").exists());
        assert!(lib.skills.contains_key("check"));

        // The settings fail: the file and the folder are put back.
        let before = std::fs::read(f.dirs.skills().join("check").join(SKILL_FILE)).unwrap();
        let out = rename_skill_in(&f.dirs, "check", "audit", |_| Err("no settings".into())).unwrap();
        assert_eq!(out.0, Outcome::RolledBack);
        assert_eq!(std::fs::read(f.dirs.skills().join("check").join(SKILL_FILE)).unwrap(), before);
        assert!(!f.dirs.skills().join("audit").exists());

        // Taken: refused, nothing moves.
        skill("audit", "---\nname: audit\ndescription: Audits.\n---\n");
        assert!(rename_skill_in(&f.dirs, "check", "audit", |_| Ok(())).unwrap_err().contains("already"));
        // Two names in the front matter are rewritten together.
        skill("twice", "---\nname: twice\ndescription: x\nname: twice\n---\n");
        assert_eq!(rename_skill_in(&f.dirs, "twice", "once", |_| Ok(())).unwrap().0, Outcome::Committed);
        let text = std::fs::read_to_string(f.dirs.skills().join("once").join(SKILL_FILE)).unwrap();
        assert_eq!(front_matter(&text).unwrap().0.as_deref(), Some("once"), "{text}");
        // A link inside the skill: refused before anything moves.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(f.account(0), f.dirs.skills().join("audit").join("out")).unwrap();
            assert!(rename_skill_in(&f.dirs, "audit", "other", |_| Ok(())).unwrap_err().contains("link"));
            assert!(f.dirs.skills().join("audit").is_dir());
        }
    }

    /// The no-replace move fails on a name taken, file or folder, and leaves
    /// both as they were.
    #[test]
    fn a_move_never_replaces_what_is_there() {
        let f = Fixture::new("rename-no-replace");
        let (a, b) = (f.base.join("a"), f.base.join("b"));
        std::fs::create_dir_all(a.join("x")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        assert!(rename_no_replace(&a, &b).is_err(), "an empty folder of the name is not replaced");
        assert!(a.join("x").is_dir());
        std::fs::remove_dir(&b).unwrap();
        std::fs::write(&b, "file").unwrap();
        assert!(rename_no_replace(&a, &b).is_err());
        std::fs::remove_file(&b).unwrap();
        rename_no_replace(&a, &b).unwrap();
        assert!(b.join("x").is_dir() && !a.exists());
    }

    /// A FIFO at an instructions file's name holds neither the read nor a
    /// save up, with the library's lock held around them.
    #[cfg(unix)]
    #[test]
    fn a_fifo_in_the_editor_s_place_holds_nothing_up() {
        let f = Fixture::new("editor-fifo");
        f.instructions("main", "Be brief.\n");
        let path = f.dirs.instructions_file("main");
        std::fs::remove_file(&path).unwrap();
        let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let dirs = Dirs { root: f.dirs.root.clone(), data: f.dirs.data.clone(), is_default: false };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let entry = Entry::Instructions("main".into());
            let _ = tx.send((read_bound(&dirs, &entry).err(), write_entry(&dirs, &entry, "x").err()));
        });
        let (read, write) = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("answered without waiting on a FIFO");
        assert!(read.is_some_and(|e| e.contains("not a plain entry")));
        assert!(write.is_some_and(|e| e.contains("not a plain entry")));
    }

    /// A start's pass says a place it could not lay out once, and again
    /// only when the reason changes.
    #[test]
    fn a_failure_at_a_start_is_logged_once_a_reason() {
        let dest = "E:/acc/test-failure-news/CLAUDE.md";
        assert!(failure_is_news(dest, "its backup would not write"));
        assert!(!failure_is_news(dest, "its backup would not write"));
        assert!(failure_is_news(dest, "a file held open"));
    }

    /// Deleting a skill from the library backs up all of its folder, a
    /// temp-named file in it too. Where the library's `skills`, or the
    /// skill's folder, is a link or junction (to an account's skills, say),
    /// nothing is deleted or backed up and the error says why.
    #[test]
    fn a_skill_is_deleted_only_from_the_librarys_own_folder() {
        let f = Fixture::new("delete-skill");
        f.skill("review", "v1");
        std::fs::write(f.dirs.skills().join("review").join("draft.luna-tmp"), "the person's").unwrap();
        delete_skill_folder(&f.dirs, "review").unwrap();
        assert!(!f.dirs.skills().join("review").exists());
        let backed = backed_up(&f.dirs);
        assert!(backed.iter().any(|b| b == "the person's") && backed.iter().any(|b| b.contains("v1")), "{backed:?}");

        // The library's `skills` a link to an account's own.
        let theirs = f.account(0).join("skills");
        write_file(&theirs.join("notes").join(SKILL_FILE), b"the account's own").unwrap();
        std::fs::remove_dir_all(f.dirs.skills()).unwrap();
        link_dir(&f.dirs.skills(), &theirs);
        let why = delete_skill_folder(&f.dirs, "notes").unwrap_err();
        assert!(why.contains("link or junction"), "{why}");
        assert!(theirs.join("notes").join(SKILL_FILE).is_file());
        unlink_dir(&f.dirs.skills());

        // The skill's own folder a link to it.
        std::fs::create_dir_all(f.dirs.skills()).unwrap();
        link_dir(&f.dirs.skills().join("notes"), &theirs.join("notes"));
        let why = delete_skill_folder(&f.dirs, "notes").unwrap_err();
        assert!(why.contains("link or junction"), "{why}");
        assert!(theirs.join("notes").join(SKILL_FILE).is_file());
        assert_eq!(backed_up(&f.dirs).len(), backed.len(), "nothing more backed up");
        unlink_dir(&f.dirs.skills().join("notes"));
    }

    /// The person's chats' instructions renamed keep their audience: still
    /// given per session, never laid into an account under the new name, in
    /// a Claude Code and a Codex account alike; deleted, a new entry of the
    /// name inherits none of it.
    #[test]
    fn chats_instructions_keep_their_audience_through_a_rename() {
        let f = Fixture::new("chats-rename");
        f.instructions("main", "Speak Russian to me.\n");
        let mut lib = LibrarySettings { instructions: first(all()), ..Default::default() };
        lib.audience.instructions.insert("main".into(), Audience::CHATS);
        let mut ledger = Ledger::default();
        std::fs::rename(f.dirs.instructions_file("main"), f.dirs.instructions_file("russian")).unwrap();
        rename_instructions(&mut lib, "main", "russian");
        assert_eq!(lib.audience.instructions, BTreeMap::from([("russian".to_string(), Audience::CHATS)]));
        let p = f.run(&lib, &mut ledger, true);
        assert!(p.places.is_empty(), "{:?}", p.places);
        assert!(!f.account(0).join("CLAUDE.md").exists() && !f.account(1).join("AGENTS.md").exists());

        forget_instructions(&mut lib, "russian");
        assert!(lib.audience.instructions.is_empty() && lib.instructions.is_empty(), "nothing left for a new entry of the name to inherit");
    }

    /// A skill renamed keeps what the settings say of it under its new name,
    /// in the library and in each folder, and touches no other skill's.
    #[test]
    fn a_renamed_skill_keeps_its_reach_audience_and_folders() {
        let mut lib = LibrarySettings::default();
        lib.skills.insert("review".into(), vec![ALL.into()]);
        lib.skills.insert("other".into(), vec!["claude".into()]);
        lib.audience.skills.insert("review".into(), Audience::CHATS);
        let mut folder = LibraryFolder { path: "/work".into(), slug: "work".into(), ..Default::default() };
        folder.skills.insert("review".into(), vec![]);
        lib.folders.push(folder);
        rename_skill(&mut lib, "review", "audit");
        assert_eq!(lib.skills.get("audit"), Some(&vec![ALL.to_string()]));
        assert!(!lib.skills.contains_key("review"));
        assert_eq!(lib.skills.get("other"), Some(&vec!["claude".to_string()]));
        assert_eq!(lib.audience.skills.get("audit"), Some(&Audience::CHATS));
        assert_eq!(lib.folders[0].skills.get("audit"), Some(&vec![]));
        assert!(!lib.folders[0].skills.contains_key("review"));
        // Names the library refuses are refused before anything is touched.
        assert!(library_rename_skill("review".into(), "Bad Name".into()).is_err());
        assert!(library_rename_skill("../x".into(), "audit".into()).is_err());
    }

    /// With no lock to be had — a folder where the lock file goes, which opens
    /// on neither Windows nor Unix — every change is refused with nothing
    /// written, the overview still reads, and a session's start goes on
    /// without its pass, said in the log.
    #[test]
    fn without_the_lock_nothing_is_laid_out_but_the_overview_reads() {
        let d = std::env::temp_dir().join(format!("luna-library-no-lock-{}", std::process::id()));
        std::fs::create_dir_all(d.join("inside")).unwrap();
        LOCK_AT.with(|l| *l.borrow_mut() = Some(d.clone()));
        // Its own ledger and settings: another test would otherwise write the
        // ones compared below.
        DATA_AT.with(|p| *p.borrow_mut() = Some(d.join("data")));
        let dirs = Dirs::current();
        let ledger = std::fs::read(dirs.ledger()).ok();
        let settings = std::fs::read(dirs.data.join("settings.json")).ok();

        let why = library_sync(None).err().expect("a sync is refused");
        assert!(why.starts_with("Nothing laid out: no lock on"), "{why}");
        assert!(why.contains("lock files"), "says why it matters: {why}");
        assert!(library_set_accounts("review".into(), vec![ALL.into()]).is_err());
        assert!(library_new_skill("no-lock-skill".into()).is_err());
        assert!(!dirs.skills().join("no-lock-skill").exists());
        assert_eq!(std::fs::read(dirs.ledger()).ok(), ledger, "the ledger is as it was");
        assert_eq!(std::fs::read(dirs.data.join("settings.json")).ok(), settings, "and the settings");

        assert!(library_overview().is_ok(), "the overview still reads");
        let when = format!("in the no-lock test {}", std::process::id());
        assert!(laid_out(&when).is_none());
        let log = std::fs::read_to_string(crate::log::path()).unwrap_or_default();
        assert!(log.contains(&format!("laying the library out {when}: Nothing laid out")), "said in the log");

        LOCK_AT.with(|l| *l.borrow_mut() = None);
        DATA_AT.with(|p| *p.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Settings that do not read are nobody's choice of nothing: a core that
    /// never read them shows no library, one that did shows what it read last,
    /// and no answer to a removal, right or made up, takes a copy out.
    #[test]
    fn settings_that_do_not_read_take_no_copy_out() {
        let f = Fixture::new("settings-unread");
        f.skill("review", "v1");
        let (data, base) = (f.dirs.data.clone(), f.base.clone());
        LOCK_AT.with(|l| *l.borrow_mut() = Some(data.join("lock")));
        DATA_AT.with(|p| *p.borrow_mut() = Some(data.clone()));
        let settings = data.join("settings.json");
        let good = serde_json::json!({
            "accountsRoot": base.join("accounts"),
            "library": { "source": f.dirs.root, "skills": { "review": ["all"] } }
        });
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(&settings, good.to_string()).unwrap();
        let o = library_sync(None).unwrap();
        let copies: Vec<_> = o.places.iter().map(|p| PathBuf::from(&p.dest)).collect();
        assert!(!copies.is_empty() && copies.iter().all(|c| c.exists()), "{copies:?}");

        // The answer the defaults would ask for, had they been taken as a choice.
        let dirs = Dirs::for_source(f.dirs.root.to_str());
        let made_up = overview_for(&dirs, LibrarySettings::default(), crate::accounts::list_accounts().unwrap(), false, None).unwrap();
        let broken = &good.to_string()[..28];
        std::fs::write(&settings, broken).unwrap();
        let o = library_overview().unwrap();
        assert!(o.settings_unread && o.removal_confirmation.is_none());
        assert_eq!(o.skills[0].accounts, ["all"], "what was read last");
        assert!(o.source_problem.unwrap().contains("settings.json"));

        crate::settings::forget_for_test();
        let why = library_overview().err().expect("nothing is shown for a choice");
        assert!(why.starts_with("Luna's settings cannot be read") && why.contains("settings.json"), "{why}");
        for token in [None, made_up.removal_confirmation.map(|p| p.token), Some("made-up".into())] {
            assert!(library_sync(token).is_err());
        }
        assert!(library_set_accounts("review".into(), vec![]).is_err());
        assert!(copies.iter().all(|c| c.exists()), "every copy stays");
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), broken, "and the file is as it was");

        std::fs::write(&settings, good.to_string()).unwrap();
        assert!(!library_overview().unwrap().settings_unread);
        LOCK_AT.with(|l| *l.borrow_mut() = None);
        DATA_AT.with(|p| *p.borrow_mut() = None);
        crate::settings::forget_for_test();
    }

    /// A start on either kind of account, waiting for the lock a rename holds:
    /// its account counts as in use while it waits, which a rename asking
    /// under the lock refuses for; and a rename that asked before it came
    /// and moved the folder has the start refused, not made on the old path.
    #[test]
    fn a_start_waiting_for_the_lock_holds_its_account_and_sees_it_moved() {
        for vendor in ["anthropic", "openai"] {
            let base = std::env::temp_dir().join(format!("luna-start-race-{vendor}-{}", std::process::id()));
            let account = base.join(vendor).join("work");
            std::fs::create_dir_all(&account).unwrap();
            let path = account.to_string_lossy().into_owned();
            let held = lock().unwrap();
            let start = {
                let path = path.clone();
                std::thread::spawn(move || lay_out_for("in the start race test", &path).map(drop))
            };
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !crate::account_use::running(&path) {
                assert!(std::time::Instant::now() < deadline, "{vendor}: the start counts its account while it waits");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            std::fs::rename(&account, account.with_file_name("office")).unwrap();
            drop(held);
            let why = start.join().unwrap().unwrap_err();
            assert!(why.contains("renamed or deleted"), "{vendor}: {why}");
            assert!(!crate::account_use::running(&path), "{vendor}: and lets it go");
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// A rename done before the start's pass began (the start paused in its
    /// worktree fetch, say): the folder is gone before `lay_out_for` looks,
    /// and the start is refused all the same, on either kind of account.
    #[test]
    fn a_start_whose_account_went_before_its_pass_is_refused() {
        STRICT.with(|s| s.set(true));
        for vendor in ["anthropic", "openai"] {
            let base = std::env::temp_dir().join(format!("luna-start-gone-{vendor}-{}", std::process::id()));
            let account = base.join(vendor).join("work");
            std::fs::create_dir_all(&account).unwrap();
            std::fs::rename(&account, account.with_file_name("office")).unwrap();
            let path = account.to_string_lossy().into_owned();
            let why = lay_out_for("in the gone-before test", &path).map(drop).unwrap_err();
            assert!(why.contains("renamed or deleted"), "{vendor}: {why}");
            assert!(!crate::account_use::running(&path), "{vendor}: nothing held");
            assert!(!account.exists(), "{vendor}: nothing made at the old path");
            let _ = std::fs::remove_dir_all(&base);
        }
        STRICT.with(|s| s.set(false));
    }
}
