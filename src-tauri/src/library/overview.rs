//! What the window is shown of the library: its skills, instructions and folders,
//! and where each copy stands, from a pass that lays out or only looks.

use super::*;
use crate::held::Dir;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderInfo {
    pub path: String,
    /// The accounts whose sessions here get a skill, by the skills it says
    /// anything of.
    pub skills: BTreeMap<String, Reach>,
    #[serde(flatten)]
    pub(super) scope: folder_scope::FolderScope,
    /// Outer folders, nearest first, in the same path identity used for layout.
    pub parents: Vec<String>,
}

/// The accounts whose sessions in a folder would get a skill were it to say
/// nothing of it — by what the skill is meant for, or by the deepest folder
/// it lies in that says something.
#[cfg(test)]
pub(super) fn inherited(lib: &LibrarySettings, accounts: &[AccountInfo], f: &LibraryFolder, name: &str) -> Vec<String> {
    let scopes = folder_scope::ScopeIndex::new(&lib.folders, None, None);
    let outer: Vec<_> = lib
        .folders
        .iter()
        .filter(|g| scopes.get(f).zip(scopes.get(g)).is_some_and(|(path, other)| !other.same(path) && other.contains(path)))
        .collect();
    accounts
        .iter()
        .filter(|a| gets_in(&scopes, lib, outer.iter().copied(), name, a))
        .map(|a| format!("{}/{}", a.provider.as_str(), a.name))
        .collect()
}

/// An account's instructions file Luna did not write, where no instructions of
/// the library go: something to start new instructions from.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundFile {
    pub dest: String,
    pub target: Target,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub root: String,
    pub is_default: bool,
    /// Whether the library root can be listed.
    pub found: bool,
    /// Why the library cannot be used for layout.
    pub source_problem: Option<String>,
    /// That is a write to the library cut short, which another pass may finish.
    pub unfinished_write: bool,
    /// The settings file does not read now: this goes by what was read of it
    /// last, and `source_problem` says why.
    pub settings_unread: bool,
    pub settings_problems: Vec<String>,
    pub removal_confirmation: Option<RemovalConfirmation>,
    pub instructions: Vec<InstructionsInfo>,
    pub(super) role_problems: Vec<RoleProblem>,
    pub(super) audience_changes: BTreeMap<String, AudienceChange>,
    /// The accounts that get no instructions however others reach them.
    pub no_instructions: Reach,
    /// The instructions each account gets, by `provider/name`; an account
    /// that gets none is not there.
    pub instructions_for: BTreeMap<String, String>,
    /// Files for one place the settings still name and the library no longer
    /// has: nothing is laid out from them, and they keep their scopes there
    /// from a file for both places (settings.rs `LibrarySettings::at`).
    pub missing_instructions: Vec<InstructionsInfo>,
    /// The `instructions.md` of before there could be several, still in the
    /// library beside `instructions/main.md`: nothing is laid out from it.
    pub old_instructions: Option<String>,
    pub skills: Vec<SkillInfo>,
    /// Every account, to pick a reach from.
    pub accounts: Vec<AccountInfo>,
    pub folders: Vec<FolderInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_folder: Option<String>,
    pub places: Vec<Place>,
    pub pending_removals: bool,
    pub found_instructions: Vec<FoundFile>,
    /// Codex accounts with an `AGENTS.override.md`, which Codex reads instead
    /// of the `AGENTS.md` Luna writes.
    pub overridden: Vec<String>,
    /// The system texts, each as it is served now (system.rs): Luna's own
    /// text, the library's override of it, or one that will not do.
    pub system: Vec<SystemSkillState>,
    /// Folders set aside in `system/`, read by nothing (system.rs
    /// `set_aside`): for the person to move or delete.
    pub system_aside: Vec<String>,
    /// What the pass behind this answer did (pass.rs `Pass`), for the native
    /// window's Sync to say; empty on a look.
    pub written: Vec<String>,
    pub removed: Vec<String>,
    pub not_removed: Vec<String>,
}

impl Overview {
    pub(crate) fn discover_folders(&mut self) {
        folder_scope::discover(&mut self.folders);
    }
}

/// Whether a link `codex_manifests` keeps clear of, or a copy a pass would not
/// take out (a link on the way to it), is yet to be said: once a run, as a
/// pass comes with every session's start.
pub(super) fn link_is_news(link: &Path) -> bool {
    static SAID: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
    SAID.lock().unwrap_or_else(|e| e.into_inner()).insert(link.to_path_buf())
}

pub(super) fn overview(act: bool) -> Result<Overview, String> {
    // Only a pass that lays out needs the lock file (`lock_to_read`).
    let _guard = if act { lock_to_lay_out()? } else { lock_to_read() };
    overview_locked(act)
}

/// `lock` for a pass: one it refuses has failed as a whole, and is kept as that.
pub(super) fn lock_to_lay_out() -> Result<Locked, String> {
    lock().inspect_err(|why| exchange::passed(Err(why)))
}

pub(super) fn overview_locked(act: bool) -> Result<Overview, String> {
    overview_confirming(act, None)
}

#[derive(Clone, Copy)]
pub(super) enum Confirmation<'a> {
    Token(&'a str),
    SourceChanged(&'a SelectedSource),
}

pub(super) struct SelectedSource {
    root: Dir,
    path: String,
    id: String,
}

pub(super) fn select_source(dirs: &Dirs, save: impl FnOnce() -> Result<(), String>) -> Result<SelectedSource, String> {
    let root = open_source(dirs, false)?.expect("a required source");
    let id = root.id().map_err(|error| format!("{}: {error}", dirs.root.display()))?;
    save()?;
    Ok(SelectedSource { root, path: ident(&dirs.root), id })
}

pub(super) fn overview_confirming(act: bool, confirmation: Option<Confirmation<'_>>) -> Result<Overview, String> {
    let seen = look_or_lay_out(act, confirmation);
    if act {
        exchange::passed(seen.as_ref());
    }
    seen
}

fn look_or_lay_out(act: bool, confirmation: Option<Confirmation<'_>>) -> Result<Overview, String> {
    let unread = |e: String| format!("Luna's settings cannot be read, so nothing in the library can be changed or laid out. {e}");
    // A pass goes by settings as the file has them now, or not at all. A look
    // may go by what was read last, and says so.
    let (settings, why) = if act { (crate::settings::get_checked()?, None) } else { crate::settings::get_to_show().map_err(unread)? };
    let mut lib = settings.library;
    let dirs = Dirs::for_source(lib.source.as_deref());
    // Folders listed before they kept their names keep the ones they have
    // gone by, which is what is on disk.
    if act && lib.folders.iter().any(|f| f.slug.is_empty()) {
        crate::settings::update(|s| settle_slugs(&mut s.library))?;
        settle_slugs(&mut lib);
    }
    if act {
        exchange::before_layout(&dirs)?;
    }
    let mut result = overview_for(&dirs, lib, crate::accounts::list_accounts()?, act, confirmation)?;
    if let Some(e) = why {
        result.source_problem = Some(unread(e));
        result.settings_unread = true;
        result.unfinished_write = false;
        result.removal_confirmation = None;
    }
    Ok(result)
}

pub(super) fn open_source(dirs: &Dirs, first_run: bool) -> Result<Option<Dir>, String> {
    use std::io::ErrorKind::NotFound;
    match dirs.open_root() {
        Ok(root) => Ok(Some(root)),
        Err(e) if e.kind() == NotFound => match std::fs::symlink_metadata(&dirs.root) {
            Err(e) if e.kind() == NotFound && first_run => Ok(None),
            Err(e) if e.kind() != NotFound => Err(format!("{}: {e}", dirs.root.display())),
            _ => Err(missing_folder(&dirs.root)),
        },
        Err(e) => Err(format!("{}: {e}", dirs.root.display())),
    }
}

#[cfg(test)]
thread_local! {
    static INVENTORY_HOOK: std::cell::RefCell<Option<InventoryHook>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
type InventoryHook = Box<dyn FnMut(bool)>;

pub(super) fn overview_for(
    dirs: &Dirs,
    lib: LibrarySettings,
    accounts: Vec<AccountInfo>,
    act: bool,
    confirmation: Option<Confirmation<'_>>,
) -> Result<Overview, String> {
    overview_with_stage(dirs, lib, accounts, act, confirmation, None)
}

pub(super) fn prepare_widen(
    dirs: &Dirs,
    lib: LibrarySettings,
    accounts: Vec<AccountInfo>,
    parent: &str,
    moved: &BTreeSet<String>,
) -> Result<Overview, String> {
    overview_with_stage(dirs, lib, accounts, true, None, Some((parent, moved)))
}

fn overview_with_stage(
    dirs: &Dirs,
    lib: LibrarySettings,
    accounts: Vec<AccountInfo>,
    act: bool,
    confirmation: Option<Confirmation<'_>>,
    stage: Option<(&str, &BTreeSet<String>)>,
) -> Result<Overview, String> {
    let (first_run, mut ledger, mut source_problem) = match Ledger::for_layout(dirs, act) {
        Ok((bytes, ledger)) => (dirs.is_default && bytes.is_none(), ledger, None),
        Err(e) => (false, Ledger::default(), Some(e)),
    };
    let ledger_was_read = source_problem.is_none();
    let selected = match confirmation {
        Some(Confirmation::SourceChanged(source)) if source.path == ident(&dirs.root) => Some(source),
        Some(Confirmation::SourceChanged(_)) => return Err("The configured library folder changed during selection".into()),
        _ => None,
    };
    let opened = if selected.is_some() {
        None
    } else {
        match open_source(dirs, first_run) {
            Ok(root) => root,
            Err(e) => {
                source_problem.get_or_insert(e);
                None
            }
        }
    };
    let root = selected.map(|source| &source.root).or(opened.as_ref());
    let mut found = root.is_some();
    let root_id = selected.map(|source| source.id.clone()).or_else(|| {
        root.and_then(|root| match root.id() {
            Ok(id) => Some(id),
            Err(e) => {
                source_problem.get_or_insert_with(|| format!("{}: {e}", dirs.root.display()));
                None
            }
        })
    });
    let token = match confirmation {
        Some(Confirmation::Token(token)) => Some(token),
        _ => None,
    };
    let source_changed = selected.is_some();
    let replaced = root_id.as_deref().and_then(|id| confirm_replacement(dirs, id, &lib, &accounts, &ledger));
    let root_confirmed = replaced.as_ref().is_some_and(|pending| Some(pending.token.as_str()) == token);
    let replacement_pending = replaced.filter(|_| !source_changed && !root_confirmed);
    // An item an interrupted write has set aside is not one that went: nothing
    // is laid out until the write is finished or given up. The source can
    // still be confirmed, which is what lets it be.
    let unfinished = exchange::unfinished(dirs);
    if let Some(root) = root.filter(|_| act && source_problem.is_none() && replacement_pending.is_none() && unfinished.is_none()) {
        if let Err(e) = migrate_instructions(dirs, root, ledger.has_instructions()) {
            source_problem = Some(e);
        }
    }
    #[cfg(test)]
    INVENTORY_HOOK.with(|hook| hook.borrow_mut().iter_mut().for_each(|f| f(true)));
    let skills = root.map_or_else(|| Ok(BTreeMap::new()), |root| read_skills_in(dirs, root, ledger.has_skills()));
    let instructions = root.map_or_else(|| Ok(BTreeMap::new()), |root| read_instructions_in(dirs, root, ledger.has_instructions()));
    #[cfg(test)]
    INVENTORY_HOOK.with(|hook| hook.borrow_mut().iter_mut().for_each(|f| f(false)));
    // What is wrong with the source but for its inventory, which may lack just
    // what the unfinished write set aside.
    let mut beside_inventory = source_problem.clone();
    if let Some(id) = &root_id {
        let inventory_problem = skills.as_ref().err().or_else(|| instructions.as_ref().err()).cloned().or_else(|| {
            let root = root?;
            [("skills", dirs.skills(), ledger.has_skills()), (INSTRUCTIONS_DIR, dirs.instructions(), ledger.has_instructions())]
                .into_iter()
                .filter(|&(_, _, required)| required)
                .find_map(|(name, path, _)| inventory_dir(root, name, &path, true).err())
        });
        if let Err(e) = check_source_identity(dirs, id) {
            found = false;
            source_problem = source_problem.or(Some(e));
        }
        beside_inventory.clone_from(&source_problem);
        source_problem = source_problem.or(inventory_problem);
    }
    // What does not run here takes no part below in what goes where; the
    // window is still shown it with the reach it has saved.
    let effective = lib.at(here());
    let mut units = if found { units(dirs, &lib, &accounts, &skills, &instructions) } else { Vec::new() };
    let ready = root_id.as_deref().filter(|_| if unfinished.is_some() { &beside_inventory } else { &source_problem }.is_none());
    let removal_confirmation = ready.and_then(|id| {
        replacement_pending.or_else(|| {
            confirm_removal(dirs, id, &effective, &accounts, &units, &ledger)
                .filter(|pending| unfinished.is_none() && Some(pending.token.as_str()) != token)
        })
    });
    let lay_out = act && ready.is_some() && removal_confirmation.is_none() && unfinished.is_none();
    if let Some((parent, moved)) = stage {
        units.retain(|u| {
            matches!(&u.target, Target::Folder { path, .. } if path == parent) && u.skill.as_ref().is_some_and(|s| moved.contains(s))
        });
    }
    let mut p = if stage.is_some() && lay_out {
        pass_with_cleanup(dirs, &accounts, &lib.folders, &units, &instructions, &mut ledger, CopyPass::Prepare)
    } else {
        pass(dirs, &accounts, &lib.folders, &units, &instructions, &mut ledger, lay_out)
    };
    if lay_out && stage.is_none() {
        p.not_removed.extend(codex_manifests(dirs, &lib, &accounts, &mut ledger));
        prune_folder_dirs(dirs);
    }
    // Choosing a source binds the directory we opened, even when its
    // inventory is incomplete. A later replacement still needs confirmation.
    let bind = if source_changed && ledger_was_read { root_id.as_deref() } else { ready.filter(|_| lay_out || root_confirmed) };
    if let Some(id) = bind.filter(|_| act) {
        ledger.source = Some(SourceIdentity { path: dirs.root.to_string_lossy().into_owned(), id: id.to_string() });
        ledger.save(dirs)?;
    }
    if lay_out {
        sweep_backups(dirs);
    }
    let unfinished_write = beside_inventory.is_none() && unfinished.is_some();
    let source_problem = beside_inventory.or(unfinished).or(source_problem);
    // Where instructions do go, a file Luna did not write is the place's own
    // business (`taken`), left alone.
    let found_instructions = accounts
        .iter()
        .map(|a| (a, Path::new(&a.path).join(instructions_name(a.provider))))
        .filter(|(_, dest)| source_problem.is_none() && dest.is_file() && !ledger.written.contains_key(&*dest.to_string_lossy()))
        .filter(|(_, dest)| !units.iter().any(|u| ident(&u.dest) == ident(dest)))
        .map(|(a, dest)| FoundFile {
            dest: dest.to_string_lossy().into_owned(),
            target: Target::Account { provider: a.provider, name: a.name.clone() },
        })
        .collect();
    let have = |name: &str| instructions.as_ref().map_or(true, |found| found.contains_key(name));
    let instructions_for = accounts
        .iter()
        .filter_map(|a| Some((format!("{}/{}", a.provider.as_str(), a.name), chosen(&effective, have, a).ok()??.to_string())))
        .collect();
    let audience_changes = lib
        .instructions
        .keys()
        .filter(|name| have(name))
        .map(|name| (name.clone(), audience_change(&lib, name, &accounts, have)))
        .collect();
    let old_instructions = dirs.root.join(OLD_INSTRUCTIONS);
    let skills: Vec<SkillInfo> = skills
        .unwrap_or_default()
        .into_values()
        .map(|(info, _)| SkillInfo {
            accounts: lib.skills.get(&info.name).cloned().unwrap_or_default(),
            audience: skill_audience(&lib, &info.name),
            runs_on: lib.runs_on.skill_on(&info.name),
            ..info
        })
        .collect();
    let folders = lib
        .folders
        .iter()
        .map(|f| {
            let path = Path::new(&f.path);
            let mut parents: Vec<_> = lib
                .folders
                .iter()
                .filter(|p| ident(path) != ident(Path::new(&p.path)) && within(path, Path::new(&p.path)))
                .map(|p| p.path.clone())
                .collect();
            parents.sort_by_cached_key(|p| std::cmp::Reverse(Path::new(p).components().count()));
            FolderInfo { scope: folder_scope::FolderScope::default(), path: f.path.clone(), skills: f.skills.clone(), parents }
        })
        .collect();
    let overridden = accounts
        .iter()
        .filter(|a| a.provider == Provider::Codex && Path::new(&a.path).join("AGENTS.override.md").is_file())
        .map(|a| a.name.clone())
        .collect();
    // An entry given per session that some Codex session could not be given
    // at all, its config's own developer_instructions leaving no room (role.rs).
    let role_problems = if found { codex_overflows(dirs, &effective, &accounts) } else { Vec::new() };
    let info = |name: &String, text| {
        let mut i = instructions_info(name, text, &lib);
        i.problem = i.problem.or_else(|| role_problems.iter().find(|p| &p.entry == name).map(|p| p.message.clone()));
        i
    };
    let missing_instructions = lib
        .instructions
        .keys()
        .filter(|name| source_problem.is_none() && found && !have(name))
        .filter(|name| laid_into_accounts(&lib, name) && lib.runs_on.instructions_on(name) != RunsOn::Both)
        .map(|name| instructions_info(name, &Err("Missing from the library".into()), &lib))
        .collect();
    let settings_problems = lib
        .instructions
        .iter()
        .filter(|(name, _)| laid_into_accounts(&lib, name))
        .filter_map(|(name, reach)| {
            Some(format!(
                "Instructions {name} has an invalid reach. Affected copies are paused. {}",
                account_instruction_reach(reach).err()?
            ))
        })
        .chain(
            account_instruction_reach(&lib.no_instructions)
                .err()
                .map(|e| format!("The no-instructions reach is invalid. Affected copies are paused. {e}")),
        )
        .collect();
    Ok(Overview {
        root: dirs.root.to_string_lossy().into_owned(),
        is_default: dirs.is_default,
        found,
        source_problem,
        unfinished_write,
        settings_unread: false,
        settings_problems,
        removal_confirmation,
        instructions: instructions.as_ref().map(|i| i.iter().map(|(name, text)| info(name, text)).collect()).unwrap_or_default(),
        role_problems,
        audience_changes,
        instructions_for,
        missing_instructions,
        old_instructions: old_instructions.is_file().then(|| old_instructions.to_string_lossy().into_owned()),
        skills,
        no_instructions: account_instruction_reach(&lib.no_instructions).unwrap_or_default().to_vec(),
        accounts,
        folders,
        selected_folder: None,
        places: p.places,
        pending_removals: p.pending_removals,
        written: p.written,
        removed: p.removed,
        not_removed: p.not_removed,
        found_instructions,
        overridden,
        system: SYSTEM_TEXTS.iter().filter_map(|t| resolve_text(dirs, t.name)).map(|r| r.state()).collect(),
        system_aside: set_aside(dirs),
    })
}

pub(super) fn check_source_identity(dirs: &Dirs, id: &str) -> Result<(), String> {
    let current = open_source(dirs, false)?.expect("a required source");
    let current_id = current.id().map_err(|e| format!("{}: {e}", dirs.root.display()))?;
    if current_id != id {
        return Err(format!("The library folder {} changed while it was being read. Layout is paused.", dirs.root.display()));
    }
    Ok(())
}

#[derive(Serialize)]
pub struct RemovalConfirmation {
    pub(super) token: String,
    /// What waits, in a line that stands alone (`first_line`), then a line for
    /// each skill, and for the instructions, with the accounts whose copies
    /// it is about.
    pub(super) message: String,
    pub(super) replacement: bool,
    #[serde(skip)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(super) copies: Vec<String>,
}

impl RemovalConfirmation {
    /// What waits, for a log or an answer of one line.
    pub(super) fn first_line(&self) -> &str {
        self.message.lines().next().unwrap_or_default()
    }
}

/// How many skills and how many places are named before the rest is counted.
const NAMED_COPIES: usize = 20;
const NAMED_PLACES: usize = 6;

/// "a", "a and b", "a, b and 3 more": the first `most` by name.
fn and_more(names: &[String], most: usize) -> String {
    let mut names = names.to_vec();
    if names.len() > most {
        let more = names.split_off(most - 1).len();
        names.push(format!("{more} more"));
    }
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// The account whose folder a copy is in.
fn holder(accounts: &[AccountInfo], copy: &Path) -> Option<String> {
    let holds = accounts.iter().filter(|a| within(copy, Path::new(&a.path))).max_by_key(|a| a.path.len())?;
    Some(format!("{}/{}", holds.provider.as_str(), holds.name))
}

/// A copy with its account, for the question on This PC about an
/// environment's: the path stays last, by which its kind is known there
/// (exchange/batch.rs `waits`).
fn copy_in(accounts: &[AccountInfo], copy: &str) -> String {
    let named = holder(accounts, Path::new(copy)).map(|account| format!("{account}: {copy}"));
    named.filter(|named| named.len() <= exchange::MAX_PATH).unwrap_or_else(|| copy.to_owned())
}

/// Copies Luna wrote, as a person knows them: "2 copies in claude/main and
/// codex/work", and a line for each skill and for the instructions.
fn copies_said<'a>(
    dirs: &Dirs,
    accounts: &[AccountInfo],
    ledger: &Ledger,
    copies: impl Iterator<Item = &'a String>,
) -> (usize, String, Vec<String>) {
    let place = |path: &Path| match holder(accounts, path) {
        Some(account) => account,
        None if within(path, &dirs.data) => "Luna's own folder".to_owned(),
        None => path.parent().unwrap_or(path).display().to_string(),
    };
    let mut count = 0;
    let mut everywhere = BTreeSet::new();
    let mut items: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for copy in copies {
        let path = Path::new(copy);
        let item = if ledger.written.get(copy).is_some_and(is_file) {
            "Instructions".to_owned()
        } else {
            format!("Skill {}", path.file_name().unwrap_or(path.as_os_str()).to_string_lossy())
        };
        let place = place(path);
        count += 1;
        everywhere.insert(place.clone());
        items.entry(item).or_default().insert(place);
    }
    let names = |set: BTreeSet<String>| and_more(&set.into_iter().collect::<Vec<_>>(), NAMED_PLACES);
    let mut lines: Vec<_> = items.into_iter().map(|(item, places)| format!("{item}: {}", names(places))).collect();
    if lines.len() > NAMED_COPIES {
        let more = lines.split_off(NAMED_COPIES).len();
        lines.push(format!("and {more} more"));
    }
    let noun = if count == 1 { "copy" } else { "copies" };
    (count, format!("{count} {noun} in {}", names(everywhere)), lines)
}

fn confirm_replacement(
    dirs: &Dirs,
    id: &str,
    lib: &LibrarySettings,
    accounts: &[AccountInfo],
    ledger: &Ledger,
) -> Option<RemovalConfirmation> {
    let old = ledger.source.as_ref()?;
    let path = ident(&dirs.root);
    if source_matches(dirs, id, old) {
        return None;
    }
    let copies = ledger.written.keys().filter(|path| top_of(dirs, accounts, &lib.folders, Path::new(path)).is_some());
    let (count, said, lines) = copies_said(dirs, accounts, ledger, copies);
    let mut message = format!(
        "The Library folder {} is a different folder than last time. Nothing is copied from it until you say yes.",
        dirs.root.display()
    );
    if count > 0 {
        message.push_str(&format!(" It would then replace the {said}, and a copy it has nothing for would go."));
    }
    let message = [vec![message], lines].concat().join("\n");
    let noted =
        serde_json::to_vec(&("source replacement", path, ident(Path::new(&old.path)), &old.id, id, &message)).expect("strings serialize");
    Some(RemovalConfirmation { token: sha256_hex(&noted), message, replacement: true, copies: vec![] })
}

pub(super) fn source_matches(dirs: &Dirs, id: &str, source: &SourceIdentity) -> bool {
    id == source.id && ident(&dirs.root) == ident(Path::new(&source.path))
}

pub(super) fn confirmed_source(dirs: &Dirs) -> Option<(Dir, String)> {
    let (_, ledger) = Ledger::read(dirs).ok()?;
    let root = dirs.open_root().ok()?;
    let id = root.id().ok()?;
    if ledger.source.as_ref().is_some_and(|source| !source_matches(dirs, &id, source)) {
        return None;
    }
    Some((root, id))
}

/// Confirm only the set of old copies shown for this particular source.
fn confirm_removal(
    dirs: &Dirs,
    id: &str,
    lib: &LibrarySettings,
    accounts: &[AccountInfo],
    units: &[Unit],
    ledger: &Ledger,
) -> Option<RemovalConfirmation> {
    let (kinds, selection) = removal_kinds(dirs, lib, accounts, units, ledger);
    if kinds.is_empty() {
        return None;
    }
    // As a pass has it: a copy whose own file in the library does not read
    // stays, and so does one in none of its folders.
    let kept: BTreeSet<_> = units.iter().map(|u| ident(&u.dest)).collect();
    let go = selection.iter().copied().filter(|path| {
        let dest = Path::new(path);
        !kept.contains(&ident(dest)) && !in_library(dirs, dest) && top_of(dirs, accounts, &lib.folders, dest).is_some()
    });
    let go: Vec<_> = go.collect();
    let (count, said, lines) = copies_said(dirs, accounts, ledger, go.iter().copied());
    let nothing = match kinds[..] {
        ["skill copies"] => "No account would get a skill from the Library now.",
        ["instructions copies"] => "No account would get instructions from the Library now.",
        _ => "No account would get a skill or instructions from the Library now.",
    };
    let first = if count > 0 {
        format!("{nothing} Luna waits for your yes before it takes out the {said}.")
    } else {
        format!("{nothing} What is there cannot be read, so its copies stay. Nothing else is copied until you say yes.")
    };
    let message = [vec![first], lines].concat().join("\n");
    let noted = serde_json::to_vec(&(dirs.root.to_string_lossy(), id, &kinds, &selection, &message)).expect("string lists serialize");
    let token = sha256_hex(&noted);
    Some(RemovalConfirmation { token, message, replacement: false, copies: go.into_iter().map(|copy| copy_in(accounts, copy)).collect() })
}

/// The kinds a pass would stop on to ask before removing copies ("skill
/// copies", "instructions copies"), and the copies it would name: those of a
/// kind no readable unit is left for, where an account still has one.
fn removal_kinds<'a>(
    dirs: &Dirs,
    lib: &LibrarySettings,
    accounts: &[AccountInfo],
    units: &[Unit],
    ledger: &'a Ledger,
) -> (Vec<&'static str>, Vec<&'a String>) {
    let frozen_instructions: BTreeSet<_> = accounts
        .iter()
        .filter(|a| frozen_instructions(lib, a).is_some())
        .map(|a| ident(&Path::new(&a.path).join(instructions_name(a.provider))))
        .collect();
    let mut kinds = Vec::new();
    let mut selection = Vec::new();
    for (file, kind) in [(false, "skill copies"), (true, "instructions copies")] {
        // A readable unit can leave a copy even at a new destination. A
        // failed unit keeps any old copy in place but cannot lay one out.
        if units.iter().any(|u| u.file == file && u.source.is_ok()) {
            continue;
        }
        let copies: Vec<_> = ledger
            .written
            .iter()
            .filter(|(path, h)| is_file(h) == file && (!file || !frozen_instructions.contains(&ident(Path::new(path)))))
            .map(|(path, _)| path)
            .collect();
        if copies.iter().any(|path| top_of(dirs, accounts, &lib.folders, Path::new(path)).is_some()) {
            kinds.push(kind);
            selection.extend(copies);
        }
    }
    (kinds, selection)
}

/// A Library item as a batch of Review edits leaves it: its key
/// (`skills/<name>`, `instructions/<name>.md`), the key it moves from, and
/// whether there is anything in it to lay out, or None where it goes.
pub(super) struct Patched {
    pub(super) key: String,
    pub(super) from: Option<String>,
    pub(super) lays: Option<bool>,
}

/// What layout goes by besides the Library's own files — the settings, the
/// accounts and the copies the ledger has written — read once, to tell
/// whether a batch of edits would make a pass stop to confirm removal where
/// it would not stop now (`confirm_removal`).
pub(super) struct LayoutCheck {
    lib: LibrarySettings,
    accounts: Vec<AccountInfo>,
    ledger: Ledger,
    skills: Result<Skills, String>,
    instructions: Result<Instructions, String>,
    before: [bool; 2],
}

impl LayoutCheck {
    pub(super) fn read(dirs: &Dirs, root: &Dir) -> Result<Self, String> {
        Self::read_with(dirs, root, crate::settings::get().library, crate::accounts::list_accounts()?)
    }

    pub(super) fn read_with(dirs: &Dirs, root: &Dir, lib: LibrarySettings, accounts: Vec<AccountInfo>) -> Result<Self, String> {
        let (_, ledger) = Ledger::read(dirs)?;
        // Only which items lay something out matters here, not their files,
        // which `units` copies for every account.
        let mut skills = read_skills_in(dirs, root, ledger.has_skills());
        for (_, files) in skills.iter_mut().flat_map(|skills| skills.values_mut()) {
            files.iter_mut().for_each(Files::clear);
        }
        let mut instructions = read_instructions_in(dirs, root, ledger.has_instructions());
        for text in instructions.iter_mut().flat_map(|found| found.values_mut()) {
            text.iter_mut().flatten().for_each(Vec::clear);
        }
        let mut check = Self { lib, accounts, ledger, skills, instructions, before: [false; 2] };
        check.before = check.pauses(dirs, &check.skills, &check.instructions);
        Ok(check)
    }

    /// Changes with each of the settings, the accounts and the ledger: a
    /// reach changed while a batch waits for its confirmation gives another.
    pub(super) fn fingerprint(&self) -> String {
        let accounts: Vec<_> = self.accounts.iter().map(|a| (&a.path, a.provider, &a.name)).collect();
        sha256_hex(&serde_json::to_vec(&(&self.lib, accounts, &self.ledger)).unwrap_or_default())
    }

    fn pauses(&self, dirs: &Dirs, skills: &Result<Skills, String>, instructions: &Result<Instructions, String>) -> [bool; 2] {
        let units = units(dirs, &self.lib, &self.accounts, skills, instructions);
        let (kinds, _) = removal_kinds(dirs, &self.lib.at(here()), &self.accounts, &units, &self.ledger);
        [kinds.contains(&"skill copies"), kinds.contains(&"instructions copies")]
    }

    /// For skill copies and for instructions copies: whether a pass over the
    /// Library as `items` leave it would stop to confirm removal, where one
    /// over the Library as it is would not. Blank instructions lay out
    /// nothing, as a pass reads them.
    pub(super) fn newly_paused(&self, dirs: &Dirs, items: &[Patched]) -> [bool; 2] {
        let mut skills = self.skills.clone();
        let mut instructions = self.instructions.clone();
        for item in items {
            for (key, lays) in item.from.iter().map(|from| (from, None)).chain([(&item.key, item.lays)]) {
                if let Some(name) = key.strip_prefix("skills/") {
                    if let Ok(skills) = &mut skills {
                        if lays.is_some() {
                            let info = SkillInfo {
                                name: name.into(),
                                description: String::new(),
                                problem: None,
                                accounts: Vec::new(),
                                audience: Audience::EVERY,
                                runs_on: RunsOn::Both,
                                runs: Vec::new(),
                            };
                            skills.insert(name.into(), (info, Ok(Files::new())));
                        } else {
                            skills.remove(name);
                        }
                    }
                } else if let Some(name) = key.strip_prefix("instructions/").and_then(|n| n.strip_suffix(".md")) {
                    if let Ok(instructions) = &mut instructions {
                        match lays {
                            None => instructions.remove(name),
                            Some(lays) => instructions.insert(name.into(), Ok(lays.then(Vec::new))),
                        };
                    }
                }
            }
        }
        let after = self.pauses(dirs, &skills, &instructions);
        [after[0] && !self.before[0], after[1] && !self.before[1]]
    }
}

/// A settings change, then a pass to lay it out: under the lock from the
/// start, so that a change made is one laid out, or with no lock not made.
pub(super) fn change(f: impl FnOnce(&mut LibrarySettings)) -> Result<Overview, String> {
    change_with(|s| {
        f(&mut s.library);
        Ok(())
    })?
    .1
}

pub(super) fn change_with<T>(
    f: impl FnOnce(&mut crate::settings::Settings) -> Result<T, String>,
) -> Result<(T, Result<Overview, String>), String> {
    change_saying(f, |_| ())
}

/// `saved` hears of the change before the pass, which can take a while. It
/// runs under the lock.
pub(super) fn change_saying<T>(
    f: impl FnOnce(&mut crate::settings::Settings) -> Result<T, String>,
    saved: impl FnOnce(&T),
) -> Result<(T, Result<Overview, String>), String> {
    let _guard = lock()?;
    let mut changed = None;
    crate::settings::update_checked(|s| {
        changed = Some(f(s)?);
        Ok(())
    })?;
    let changed = changed.expect("a saved change");
    saved(&changed);
    Ok((changed, overview_locked(true)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::FIRST_INSTRUCTIONS;
    use std::fs;

    fn run(f: &Fixture, lib: &LibrarySettings, act: bool) -> Overview {
        fs::create_dir_all(&f.dirs.data).unwrap();
        overview_for(&f.dirs, lib.clone(), f.accounts.clone(), act, None).unwrap()
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn widen_folder_reports_failure_and_retries_before_removing_the_old_copy() {
        let f = Fixture::new("widen-manifest-blocked");
        f.skill("review", "Review it.");
        let parent = f.base.join("project");
        let app = parent.join("app");
        fs::create_dir_all(&app).unwrap();
        let lib = LibrarySettings {
            folders: vec![LibraryFolder { path: app.to_string_lossy().into_owned(), slug: "app".into(), skills: skills(&["review"]) }],
            ..Default::default()
        };
        run(&f, &lib, true);
        let old = codex_plugin_dir(&f.accounts[1], "app");
        let new = codex_plugin_dir(&f.accounts[1], "project");
        let foreign = f.base.join("foreign");
        fs::create_dir_all(&foreign).unwrap();
        fs::create_dir_all(&new).unwrap();
        link_dir(&new.join(".codex-plugin"), &foreign);
        let mut proposed = lib.clone();
        proposed.folders[0].path = parent.to_string_lossy().into_owned();
        proposed.folders[0].slug = "project".into();
        let moved = BTreeSet::from(["review".into()]);
        let stage = || prepare_widen(&f.dirs, proposed.clone(), f.accounts.clone(), &parent.to_string_lossy(), &moved).unwrap();
        let launch = |lib| folder_args(&f.dirs, lib, &f.accounts[1], &app.to_string_lossy(), Role::Chat).args;
        for _ in 0..2 {
            let report = stage();
            assert!(widen_layout_error(&report, &parent.to_string_lossy()).is_some_and(|e| e.contains("link")));
            assert!(old.join("skills/review/SKILL.md").is_file());
            assert!(old.join(".codex-plugin/plugin.json").is_file());
            assert!(!foreign.join("plugin.json").exists());
            assert_eq!(launch(&lib), ["-c", "plugins.app@rm-luna.enabled=true"]);
        }
        unlink_dir(&new.join(".codex-plugin"));
        assert!(widen_layout_error(&stage(), &parent.to_string_lossy()).is_none());
        assert_eq!(launch(&lib), ["-c", "plugins.app@rm-luna.enabled=true"]);
        let report = run(&f, &proposed, true);
        assert!(widen_layout_error(&report, &parent.to_string_lossy()).is_none());
        assert!(new.join(".codex-plugin/plugin.json").is_file());
        assert!(!old.exists());
        assert_eq!(launch(&proposed), ["-c", "plugins.project@rm-luna.enabled=true"]);
    }

    #[test]
    fn missing_root_keeps_every_copy_and_reports_the_path() {
        let f = Fixture::new("source-missing-root");
        f.skill("review", "Review it.");
        f.instructions(FIRST_INSTRUCTIONS, "Be brief.");
        let lib = LibrarySettings {
            source: Some(f.dirs.root.to_string_lossy().into_owned()),
            skills: skills(&["review"]),
            instructions: first(all()),
            ..Default::default()
        };
        assert_eq!(run(&f, &lib, true).written.len(), 6);
        let ledger = fs::read(f.dirs.ledger()).unwrap();

        fs::rename(&f.dirs.root, f.base.join("moved-library")).unwrap();
        let skill = f.account(0).join("skills/review/SKILL.md");
        fs::write(&skill, "Locally edited.").unwrap();
        for act in [false, true] {
            let o = run(&f, &lib, act);
            assert!(!o.found);
            assert_eq!(o.source_problem, Some(missing_folder(&f.dirs.root)));
            assert!(o.written.is_empty() && o.removed.is_empty());
        }
        assert_eq!(fs::read_to_string(skill).unwrap(), "Locally edited.");
        assert!(f.read(1, "skills/review/SKILL.md").contains("Review it."));
        assert_eq!(f.read(0, "CLAUDE.md"), "Be brief.");
        assert_eq!(f.read(1, "AGENTS.md"), "Be brief.");
        assert_eq!(fs::read(f.dirs.ledger()).unwrap(), ledger);
        assert!(backed_up(&f.dirs).is_empty());

        let default = Dirs { root: f.dirs.root.clone(), data: f.dirs.data.clone(), is_default: true };
        let o = overview_for(&default, LibrarySettings::default(), f.accounts.clone(), true, None).unwrap();
        assert_eq!(o.source_problem, Some(missing_folder(&f.dirs.root)));
    }

    #[test]
    fn folder_parents_are_nearest_first_regardless_of_settings_order() {
        let f = Fixture::new("source-folder-parents");
        let outer = f.base.join("project");
        let middle = outer.join("src");
        let inner = middle.join("nested");
        let other = f.base.join("projects");
        let lib = LibrarySettings {
            folders: [&outer, &inner, &other, &middle]
                .map(|p| LibraryFolder { path: p.to_string_lossy().into_owned(), ..Default::default() })
                .into(),
            ..Default::default()
        };
        let o = run(&f, &lib, false);
        assert_eq!(o.folders[1].parents, [middle.to_string_lossy(), outer.to_string_lossy()]);
        assert!(o.folders[2].parents.is_empty());
    }

    #[test]
    fn missing_subfolder_is_empty_only_without_managed_copies_of_its_kind() {
        let f = Fixture::new("source-missing-subfolder");
        f.instructions(FIRST_INSTRUCTIONS, "Be brief.");
        let lib = LibrarySettings { skills: skills(&["review"]), instructions: first(all()), ..Default::default() };
        let o = run(&f, &lib, true);
        assert!(o.found && o.source_problem.is_none());
        assert_eq!(o.written.len(), 3);

        f.skill("review", "Review it.");
        assert_eq!(run(&f, &lib, true).written.len(), 3);
        let ledger = fs::read(f.dirs.ledger()).unwrap();
        for folder in [f.dirs.skills(), f.dirs.instructions()] {
            let moved = f.base.join("moved-subfolder");
            fs::rename(&folder, &moved).unwrap();
            let o = run(&f, &LibrarySettings::default(), true);
            assert!(o.found);
            assert_eq!(o.source_problem, Some(missing_folder(&folder)));
            assert!(o.written.is_empty() && o.removed.is_empty());
            assert_eq!(f.read(1, "AGENTS.md"), "Be brief.");
            assert!(f.read(1, "skills/review/SKILL.md").contains("Review it."));
            assert_eq!(fs::read(f.dirs.ledger()).unwrap(), ledger);
            fs::rename(moved, folder).unwrap();
        }
    }

    #[test]
    fn first_run_keeps_the_default_library_uncreated() {
        let f = Fixture::new("source-first-run");
        let dirs = Dirs { root: f.dirs.data.join("library"), data: f.dirs.data.clone(), is_default: true };
        for act in [false, true] {
            let o = overview_for(&dirs, LibrarySettings::default(), f.accounts.clone(), act, None).unwrap();
            assert!(o.is_default && !o.found && o.source_problem.is_none());
            assert!(o.written.is_empty() && o.removed.is_empty());
            assert!(!dirs.root.exists() && !dirs.ledger().exists());
        }
        let configured = Dirs { is_default: false, ..dirs };
        let o = overview_for(&configured, LibrarySettings::default(), f.accounts.clone(), true, None).unwrap();
        assert_eq!(o.source_problem, Some(missing_folder(&configured.root)));
    }

    fn replace_source(f: &Fixture, backup: &str) {
        fs::rename(&f.dirs.root, f.base.join(backup)).unwrap();
        f.skill("review", "Replacement.");
    }

    #[test]
    fn a_replaced_root_with_a_wanted_skill_waits_for_matching_confirmation() {
        let f = Fixture::new("source-replaced");
        f.skill("review", "Original.");
        f.skill("notes", "Write notes.");
        let lib = LibrarySettings { skills: skills(&["review", "notes"]), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 6);
        let ledger = fs::read(f.dirs.ledger()).unwrap();

        replace_source(&f, "original");
        let first = run(&f, &lib, false).removal_confirmation.unwrap();
        assert!(first.replacement);
        assert!(first.first_line().contains("a different folder than last time"));
        assert!(first.first_line().contains("It would then replace the 6 copies in "), "{}", first.message);
        assert_eq!(
            first.message.lines().skip(1).map(|l| l.split(':').next().unwrap()).collect::<Vec<_>>(),
            ["Skill notes", "Skill review"]
        );
        let o = run(&f, &lib, true);
        assert_eq!(o.removal_confirmation.unwrap().token, first.token);
        assert!(o.written.is_empty() && o.removed.is_empty());
        assert_eq!(fs::read(f.dirs.ledger()).unwrap(), ledger);
        assert!(f.read(1, "skills/review/SKILL.md").contains("Original."));
        assert!(f.read(1, "skills/notes/SKILL.md").contains("Write notes."));

        let confirm = |token| overview_for(&f.dirs, lib.clone(), f.accounts.clone(), true, Some(Confirmation::Token(token))).unwrap();
        replace_source(&f, "first-replacement");
        let o = confirm(&first.token);
        assert!(o.written.is_empty() && o.removed.is_empty());
        let second = o.removal_confirmation.unwrap();
        assert_ne!(second.token, first.token);
        let o = confirm(&second.token);
        assert!(o.removal_confirmation.is_none());
        assert_eq!((o.written.len(), o.removed.len()), (3, 3));
        assert!(f.read(1, "skills/review/SKILL.md").contains("Replacement."));
        assert!(run(&f, &lib, true).removal_confirmation.is_none());
    }

    #[test]
    fn choosing_the_source_again_rebinds_its_identity() {
        let f = Fixture::new("source-rebind");
        f.skill("review", "Original.");
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        run(&f, &lib, true);

        replace_source(&f, "original");
        assert!(run(&f, &lib, false).removal_confirmation.is_some());
        let selected = select_source(&f.dirs, || Ok(())).unwrap();
        let o = overview_for(&f.dirs, lib.clone(), f.accounts.clone(), true, Some(Confirmation::SourceChanged(&selected))).unwrap();
        assert!(o.removal_confirmation.is_none());
        assert_eq!(o.written.len(), 3);
        assert!(run(&f, &lib, true).removal_confirmation.is_none());
    }

    #[test]
    fn choosing_an_incomplete_source_binds_it_before_any_inventory_can_be_used() {
        let f = Fixture::new("source-select-incomplete");
        f.skill("review", "Original.");
        f.skill("notes", "Keep notes.");
        let lib = LibrarySettings { skills: skills(&["review", "notes"]), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 6);
        let b = Dirs { root: f.base.join("b"), data: f.dirs.data.clone(), is_default: false };
        fs::create_dir(&b.root).unwrap();
        let set = |confirmation| overview_for(&b, lib.clone(), f.accounts.clone(), true, confirmation).unwrap();
        let selected = select_source(&b, || Ok(())).unwrap();
        let o = overview_for(&b, lib.clone(), f.accounts.clone(), true, Some(Confirmation::SourceChanged(&selected))).unwrap();
        assert_eq!(o.source_problem, Some(missing_folder(&b.skills())));
        let binding = Ledger::load(&b).source.unwrap();
        assert_eq!(Path::new(&binding.path), b.root);
        assert_eq!(binding.id, Dir::open_followed(&b.root).unwrap().id().unwrap());
        drop(selected);

        fs::rename(&b.root, f.base.join("b-before")).unwrap();
        write_file(&b.skills().join("review/SKILL.md"), b"Replacement.").unwrap();
        let o = set(None);
        assert!(o.removal_confirmation.is_some());
        assert!(o.written.is_empty() && o.removed.is_empty());
        assert!(f.read(1, "skills/review/SKILL.md").contains("Original."));
        assert!(f.read(1, "skills/notes/SKILL.md").contains("Keep notes."));
    }

    #[test]
    fn an_unbound_path_requires_confirmation_unless_chosen_explicitly() {
        let f = Fixture::new("source-new-path");
        f.skill("review", "Original.");
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        run(&f, &lib, true);
        let b = Dirs { root: f.base.join("b"), data: f.dirs.data.clone(), is_default: false };
        write_file(&b.skills().join("review/SKILL.md"), b"Chosen.").unwrap();
        let set = |confirmation| overview_for(&b, lib.clone(), f.accounts.clone(), true, confirmation).unwrap();
        let pending = set(None);
        assert!(pending.removal_confirmation.is_some() && pending.written.is_empty());
        let selected = select_source(&b, || Ok(())).unwrap();
        let accepted = set(Some(Confirmation::SourceChanged(&selected)));
        assert!(accepted.removal_confirmation.is_none());
        assert_eq!(accepted.written.len(), 3);
        assert_eq!(Path::new(&Ledger::load(&b).source.unwrap().path), b.root);
    }

    #[test]
    fn a_replacement_confirmation_does_not_confirm_removing_all_copies() {
        let f = Fixture::new("source-two-confirmations");
        f.skill("review", "Original.");
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        run(&f, &lib, true);
        fs::rename(&f.dirs.root, f.base.join("original")).unwrap();
        fs::create_dir_all(f.dirs.skills()).unwrap();

        let replace = run(&f, &lib, false).removal_confirmation.unwrap();
        let confirm = |token| overview_for(&f.dirs, lib.clone(), f.accounts.clone(), true, Some(Confirmation::Token(token))).unwrap();
        let o = confirm(&replace.token);
        assert!(o.removed.is_empty());
        assert_eq!(Ledger::load(&f.dirs).source.unwrap().id, Dir::open_followed(&f.dirs.root).unwrap().id().unwrap());
        let removal = o.removal_confirmation.unwrap();
        assert!(removal.first_line().contains("before it takes out the "), "{}", removal.message);
        assert_ne!(removal.token, replace.token);
        assert_eq!(confirm(&removal.token).removed.len(), 3);
    }

    #[test]
    fn inventory_reads_stay_on_the_held_root_when_a_link_flips_and_flips_back() {
        let f = Fixture::new("source-aba");
        f.skill("review", "Original.");
        f.skill("notes", "Keep notes.");
        let b = f.base.join("replacement");
        write_file(&b.join("skills/review/SKILL.md"), b"Wrong tree.").unwrap();
        write_file(&b.join("instructions/main.md"), b"Wrong instructions.").unwrap();
        f.instructions(FIRST_INSTRUCTIONS, "Original instructions.");
        let link = f.base.join("active");
        link_dir(&link, &f.dirs.root);
        let linked = Dirs { root: link.clone(), data: f.dirs.data.clone(), is_default: false };
        fs::create_dir_all(&linked.data).unwrap();
        let lib = LibrarySettings { skills: skills(&["review", "notes"]), instructions: first(all()), ..Default::default() };
        let run = || overview_for(&linked, lib.clone(), f.accounts.clone(), true, None).unwrap();
        assert_eq!(run().written.len(), 9);
        f.skill("review", "Updated original.");
        f.instructions(FIRST_INSTRUCTIONS, "Updated instructions.");
        let a = f.dirs.root.clone();
        INVENTORY_HOOK.with(|hook| {
            hook.replace(Some(Box::new(move |before| {
                unlink_dir(&link);
                link_dir(&link, if before { &b } else { &a });
            })));
        });
        let o = run();
        INVENTORY_HOOK.with(|hook| hook.replace(None));
        assert!(o.source_problem.is_none() && o.removal_confirmation.is_none());
        assert_eq!((o.written.len(), o.removed.len()), (6, 0));
        assert!(f.read(1, "skills/review/SKILL.md").contains("Updated original."));
        assert!(f.read(1, "skills/notes/SKILL.md").contains("Keep notes."));
        assert_eq!(f.read(1, "AGENTS.md"), "Updated instructions.");
    }

    #[test]
    fn properties_receipt_names_the_instruction_selected_by_the_layout_pass() {
        let f = Fixture::new("properties-account-file");
        f.instructions("alpha", "Identical instructions.");
        f.instructions("beta", "Identical instructions.");
        let mut lib = LibrarySettings {
            instructions: BTreeMap::from([("alpha".into(), all()), ("beta".into(), vec!["codex".into()])]),
            ..Default::default()
        };
        let receipt = |overview: &Overview, index: usize| {
            let applied = account_instructions(overview, &f.accounts[index].path)?;
            crate::applied::PropertyScrub::library(&[applied]).into_iter().next()
        };
        // A hand-written account file is not a copy even where one is wanted.
        fs::write(Path::new(&f.accounts[0].path).join("CLAUDE.md"), "Instructions kept by hand.").unwrap();
        let first = run(&f, &lib, true);
        assert!(receipt(&first, 0).is_none());
        assert_eq!(receipt(&first, 1).unwrap().name, "beta");
        // The layout adopts the new selection when the bytes are the same.
        lib.instructions.remove("beta");
        fs::write(Path::new(&f.accounts[1].path).join("AGENTS.override.md"), "Local priority.").unwrap();
        let second = run(&f, &lib, true);
        let row = receipt(&second, 1).unwrap();
        assert_eq!(row.name, "alpha");
        assert_eq!(row.reason.as_deref(), Some("Codex reads AGENTS.override.md instead."));
    }

    #[test]
    fn sessions_get_no_role_instructions_or_folder_plugins_from_an_unconfirmed_root() {
        let f = Fixture::new("source-session");
        f.skill("review", "Original skill.");
        f.instructions(FIRST_INSTRUCTIONS, "Original instructions.");
        let folder = f.base.join("project");
        fs::create_dir(&folder).unwrap();
        let folder = folder.to_string_lossy().into_owned();
        let mut lib = LibrarySettings {
            folders: vec![LibraryFolder { path: folder.clone(), skills: skills(&["review"]), ..Default::default() }],
            instructions: first(all()),
            ..Default::default()
        };
        lib.audience.instructions.insert(FIRST_INSTRUCTIONS.into(), Audience::CHATS);
        run(&f, &lib, true);
        let args = |i: usize| folder_args(&f.dirs, &lib, &f.accounts[i], &folder, Role::Chat);
        assert_eq!(args(0).plugins.len(), 1);
        assert_eq!(args(1).role_entries.len(), 1);
        assert!(!args(1).args.is_empty());
        replace_source(&f, "original");
        f.instructions(FIRST_INSTRUCTIONS, "Replacement instructions.");
        assert_eq!(args(0), SessionSkills::default());
        let stale_copy = codex_plugin_dir(&f.accounts[1], "project").join("skills/review").join(SKILL_FILE);
        let hide =
            format!("skills.config=[{{path={},enabled=false}}]", toml_edit::Value::from(stale_copy.to_string_lossy().replace('\\', "/")));
        assert_eq!(
            args(1),
            SessionSkills {
                args: vec!["-c".into(), "plugins.project@rm-luna.enabled=false".into(), "-c".into(), hide],
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_hand_edited_account_exclusion_is_frozen_and_reported() {
        let f = Fixture::new("source-invalid-reach");
        f.instructions("main", "Valid instructions.");
        f.instructions("invalid", "Should not be laid out.");
        let lib: LibrarySettings = serde_json::from_str(
            r#"{"instructions":{"main":["all"],"invalid":["codex","!claude"]},"noInstructions":["all","!codex/home"]}"#,
        )
        .unwrap();
        let o = run(&f, &lib, true);
        assert_eq!(o.settings_problems.len(), 2);
        assert!(o.settings_problems.iter().any(|problem| problem.contains("Instructions invalid")));
        assert!(o.settings_problems.iter().any(|problem| problem.contains("no-instructions")));
        assert!(o.instructions_for.is_empty());
        assert!(o.written.is_empty());
        assert!(!f.account(1).join("AGENTS.md").exists());
    }

    #[test]
    fn invalid_instruction_reaches_freeze_existing_account_copies_and_their_ledger() {
        for (tag, no_instructions, fallback) in [("removal", false, false), ("replacement", false, true), ("no-instructions", true, true)] {
            let f = Fixture::new(&format!("source-invalid-{tag}"));
            f.instructions("work", "Original work.");
            f.instructions("main", "Replacement.");
            let mut lib = LibrarySettings::default();
            lib.instructions.insert("work".into(), reach(&["codex/home"]));
            assert_eq!(run(&f, &lib, true).written.len(), 1);
            let ledger = fs::read(f.dirs.ledger()).unwrap();

            if no_instructions {
                lib.no_instructions = reach(&["codex/home", "!claude"]);
                f.instructions("work", "Updated work.");
            } else {
                lib.instructions.insert("work".into(), reach(&["codex/home", "!claude"]));
            }
            if fallback {
                lib.instructions.insert("main".into(), reach(&["codex"]));
            }
            let o = run(&f, &lib, true);
            assert!(o.removal_confirmation.is_none(), "{tag}");
            assert!(!o.settings_problems.is_empty(), "{tag}");
            assert!(o.written.is_empty() && o.removed.is_empty(), "{tag}");
            assert_eq!(f.read(1, "AGENTS.md"), "Original work.", "{tag}");
            assert_eq!(fs::read(f.dirs.ledger()).unwrap(), ledger, "{tag}");

            lib.no_instructions.clear();
            lib.instructions.insert("work".into(), reach(&["codex/home"]));
            f.instructions("work", "Repaired work.");
            assert_eq!(run(&f, &lib, true).written.len(), 1, "{tag}");
            assert_eq!(f.read(1, "AGENTS.md"), "Repaired work.", "{tag}");
        }
    }

    #[test]
    fn selecting_an_unavailable_source_cannot_redirect_a_ledger_from_before_bindings() {
        let f = Fixture::new("source-select-absent");
        f.skill("review", "Original.");
        f.skill("notes", "Keep notes.");
        let mut lib = LibrarySettings {
            source: Some(f.dirs.root.to_string_lossy().into_owned()),
            skills: skills(&["review", "notes"]),
            ..Default::default()
        };
        assert_eq!(run(&f, &lib, true).written.len(), 6);
        let mut old = Ledger::load(&f.dirs);
        old.source = None;
        old.save(&f.dirs).unwrap();
        let settings_path = f.dirs.data.join("settings.json");
        fs::write(&settings_path, serde_json::to_vec(&lib).unwrap()).unwrap();
        let b = Dirs { root: f.base.join("unavailable"), data: f.dirs.data.clone(), is_default: false };
        let error = select_source(&b, || {
            lib.source = Some(b.root.to_string_lossy().into_owned());
            fs::write(&settings_path, serde_json::to_vec(&lib).unwrap()).map_err(|e| e.to_string())
        })
        .err()
        .unwrap();
        assert_eq!(error, missing_folder(&b.root));
        let lib: LibrarySettings = serde_json::from_slice(&fs::read(&settings_path).unwrap()).unwrap();
        assert_eq!(Path::new(lib.source.as_deref().unwrap()), f.dirs.root);
        assert!(Ledger::load(&f.dirs).source.is_none());

        write_file(&b.skills().join("review/SKILL.md"), b"Wrong tree.").unwrap();
        let configured = Dirs { root: PathBuf::from(lib.source.as_ref().unwrap()), data: f.dirs.data.clone(), is_default: false };
        let o = overview_for(&configured, lib, f.accounts.clone(), true, None).unwrap();
        assert!(o.written.is_empty() && o.removed.is_empty());
        assert!(f.read(1, "skills/review/SKILL.md").contains("Original."));
        assert!(f.read(1, "skills/notes/SKILL.md").contains("Keep notes."));
    }

    #[test]
    fn a_pending_replacement_keeps_chats_only_account_skills_hidden_from_helpers() {
        let f = Fixture::new("source-hide-installed");
        f.skill("report", "Chats only.");
        let mut lib = LibrarySettings { skills: skills(&["report"]), ..Default::default() };
        lib.audience.skills.insert("report".into(), Audience::CHATS);
        assert_eq!(run(&f, &lib, true).written.len(), 3);
        fs::rename(&f.dirs.root, f.base.join("original")).unwrap();
        f.skill("report", "Replacement.");
        assert!(run(&f, &lib, false).removal_confirmation.is_some());
        for i in [0, 1] {
            let account = &f.accounts[i];
            assert!(f.account(i).join("skills/report/SKILL.md").is_file());
            let helper = folder_args(&f.dirs, &lib, account, &account.path, Role::Helper);
            assert_eq!(helper.audience, ["skill report (chats only)"]);
            if i == 0 {
                assert_eq!(helper.hidden, ["report"]);
            } else {
                assert_eq!(helper.hidden, [format!("{}/skills/report/SKILL.md", account.path.replace('\\', "/"))]);
                assert!(helper.args[1].contains("enabled=false"));
            }
            let chat = folder_args(&f.dirs, &lib, account, &account.path, Role::Chat);
            assert!(chat.hidden.is_empty() && chat.args.is_empty());
        }
    }

    #[test]
    #[cfg(windows)]
    fn legacy_instructions_and_a_case_variant_of_main_can_coexist_without_pausing_layout() {
        let f = Fixture::new("source-legacy-capitalized");
        write_file(&f.dirs.root.join(OLD_INSTRUCTIONS), b"Legacy.").unwrap();
        write_file(&f.dirs.instructions().join("Main.md"), b"Existing Main.").unwrap();
        assert!(f.dirs.instructions_file(FIRST_INSTRUCTIONS).is_file(), "the test needs a case-insensitive volume");
        f.skill("review", "Review it.");
        let lib = LibrarySettings { instructions: first(all()), skills: skills(&["review"]), ..Default::default() };
        let o = run(&f, &lib, true);
        assert!(o.source_problem.is_none());
        assert!(o.old_instructions.is_some());
        assert_eq!(o.written.len(), 6);
        assert_eq!(f.read(1, "AGENTS.md"), "Existing Main.");
        assert_eq!(fs::read(f.dirs.root.join(OLD_INSTRUCTIONS)).unwrap(), b"Legacy.");
        assert_eq!(fs::read(f.dirs.instructions().join("Main.md")).unwrap(), b"Existing Main.");
    }

    #[test]
    fn a_ledger_without_a_source_identity_binds_silently_on_layout() {
        let f = Fixture::new("source-upgrade");
        f.skill("review", "Review it.");
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        fs::create_dir_all(&f.dirs.data).unwrap();
        crate::secret::write_private(&f.dirs.ledger(), br#"{"format":1,"written":{}}"#).unwrap();
        assert!(run(&f, &lib, false).removal_confirmation.is_none());
        assert!(Ledger::load(&f.dirs).source.is_none());
        let o = run(&f, &lib, true);
        assert!(o.removal_confirmation.is_none());
        assert_eq!(o.written.len(), 3);
        let source = Ledger::load(&f.dirs).source.unwrap();
        assert_eq!(Path::new(&source.path), f.dirs.root);
        assert_eq!(source.id, Dir::open_followed(&f.dirs.root).unwrap().id().unwrap());
    }

    #[test]
    fn deleting_the_last_entries_removes_their_copies_only_after_confirmation() {
        let f = Fixture::new("source-delete-entries");
        f.skill("review", "Review it.");
        f.instructions(FIRST_INSTRUCTIONS, "Be brief.");
        let lib = LibrarySettings { skills: skills(&["review"]), instructions: first(all()), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 6);
        fs::remove_dir_all(f.dirs.skills().join("review")).unwrap();
        fs::remove_file(f.dirs.instructions_file(FIRST_INSTRUCTIONS)).unwrap();
        let o = run(&f, &lib, true);
        assert!(o.source_problem.is_none());
        assert!(o.removed.is_empty());
        assert!(f.account(0).join("skills/review").exists());
        assert!(f.account(1).join("AGENTS.md").exists());
        let pending = o.removal_confirmation.unwrap();
        assert!(pending.first_line().starts_with("No account would get a skill or instructions from the Library now."));
        assert!(pending.first_line().contains("takes out the 6 copies in "), "{}", pending.message);
        let each = |a: &AccountInfo| format!("{}/{}", a.provider.as_str(), a.name);
        let named: Vec<_> = pending.message.lines().skip(1).collect();
        assert!(named.len() == 2 && named[0].starts_with("Instructions: ") && named[1].starts_with("Skill review: "), "{named:?}");
        assert!(named.iter().all(|line| f.accounts.iter().all(|a| line.contains(&each(a)))), "{named:?}");
        assert!(!pending.replacement);
        // Each with its account, and none of one that stays: Luna wrote it to a
        // place that is no longer of an account or a folder.
        assert!(pending.copies.len() == 6 && pending.copies.iter().all(|c| f.accounts.iter().any(|a| c.starts_with(&each(a)))));
        let stray = f.base.join("elsewhere").join("skills").join("review");
        let mut ledger = Ledger::load(&f.dirs);
        let hashes = ledger.written.values().find(|h| !is_file(h)).unwrap().clone();
        ledger.written.insert(stray.to_string_lossy().into_owned(), hashes);
        ledger.save(&f.dirs).unwrap();
        let more = run(&f, &lib, true).removal_confirmation.unwrap();
        assert_eq!(more.copies, pending.copies);
        let pending = more;
        let confirmed =
            |token: &str| overview_for(&f.dirs, lib.clone(), f.accounts.clone(), true, Some(Confirmation::Token(token))).unwrap();
        assert!(confirmed("another source").removed.is_empty());
        let other = Dirs { root: f.base.join("other"), data: f.dirs.data.clone(), is_default: false };
        fs::create_dir(&other.root).unwrap();
        let change = |confirmation| overview_for(&other, lib.clone(), f.accounts.clone(), true, confirmation).unwrap();
        assert!(change(None).source_problem.is_some(), "a bare root cannot be confirmed");
        fs::create_dir(other.skills()).unwrap();
        fs::create_dir(other.instructions()).unwrap();
        let o = change(Some(Confirmation::Token(&pending.token)));
        assert!(o.removed.is_empty());
        assert_ne!(o.removal_confirmation.unwrap().token, pending.token);
        let o = confirmed(&pending.token);
        assert_eq!(o.removed.len(), 6);
        assert!(!f.account(0).join("skills/review").exists());
        assert!(!f.account(1).join("AGENTS.md").exists());
    }

    #[test]
    fn deleting_one_skill_while_another_remains_needs_no_confirmation() {
        let f = Fixture::new("source-delete-one");
        f.skill("review", "Review it.");
        f.skill("notes", "Write notes.");
        let lib = LibrarySettings { skills: skills(&["review", "notes"]), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 6);
        fs::remove_dir_all(f.dirs.skills().join("review")).unwrap();
        let pending = run(&f, &lib, false);
        assert!(pending.pending_removals);
        assert!(pending.removal_confirmation.is_none());
        assert!(pending.places.iter().all(|place| place.status == Status::Current));
        let o = run(&f, &lib, true);
        assert!(o.removal_confirmation.is_none());
        assert_eq!(o.removed.len(), 3);
    }

    #[test]
    fn renaming_the_only_skill_lays_out_its_new_copies_without_confirmation() {
        let f = Fixture::new("source-rename-only");
        f.skill("review", "Review it.");
        let mut lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 3);
        fs::rename(f.dirs.skills().join("review"), f.dirs.skills().join("inspect")).unwrap();
        lib.skills = skills(&["inspect"]);

        let o = run(&f, &lib, true);
        assert!(o.removal_confirmation.is_none());
        assert_eq!((o.written.len(), o.removed.len()), (3, 3));
        assert!(f.read(1, "skills/inspect/SKILL.md").contains("Review it."));
        assert!(!f.account(1).join("skills/review").exists());
    }

    #[test]
    fn a_broken_skill_is_not_a_surviving_copy() {
        let f = Fixture::new("source-broken-only");
        f.skill("review", "Review it.");
        f.skill("notes", "Write notes.");
        let lib = LibrarySettings { skills: skills(&["review", "notes"]), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 6);
        fs::remove_dir_all(f.dirs.skills().join("review")).unwrap();
        fs::remove_file(f.dirs.skills().join("notes").join(SKILL_FILE)).unwrap();

        let o = run(&f, &lib, true);
        // The copies of the one that does not read stay, and are not said to go.
        let message = o.removal_confirmation.unwrap().message;
        assert!(message.contains("takes out the 3 copies in ") && message.contains("\nSkill review: "), "{message}");
        assert!(!message.contains("notes"), "{message}");
        assert!(o.written.is_empty() && o.removed.is_empty());
        assert!(f.read(1, "skills/review/SKILL.md").contains("Review it."));
        assert!(f.read(1, "skills/notes/SKILL.md").contains("Write notes."));
    }

    #[test]
    fn stale_codex_manifest_notes_do_not_require_a_skills_folder() {
        let f = Fixture::new("source-stale-manifest");
        let plugin = f.account(1).join("plugins/cache/luna/project/.codex-plugin/plugin.json");
        fs::create_dir_all(&f.dirs.data).unwrap();
        let mut ledger = Ledger::default();
        let plugin = plugin.to_string_lossy().into_owned();
        ledger.manifests.insert(plugin.clone());
        ledger.save(&f.dirs).unwrap();
        f.instructions(FIRST_INSTRUCTIONS, "Be brief.");
        let lib = LibrarySettings { instructions: first(all()), ..Default::default() };

        let o = run(&f, &lib, true);
        assert!(o.source_problem.is_none() && o.removal_confirmation.is_none());
        assert_eq!(o.written.len(), 3);
        assert_eq!(f.read(1, "AGENTS.md"), "Be brief.");
        assert!(!f.dirs.skills().exists());
        assert!(Ledger::load(&f.dirs).manifests.contains(&plugin));
    }

    #[test]
    fn migration_does_not_create_an_instructions_folder_with_tracked_copies() {
        let f = Fixture::new("source-migrate-missing");
        f.instructions(FIRST_INSTRUCTIONS, "Be brief.");
        let lib = LibrarySettings { instructions: first(all()), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 3);
        fs::rename(f.dirs.instructions(), f.base.join("missing-instructions")).unwrap();
        fs::write(f.dirs.root.join(OLD_INSTRUCTIONS), "An older version.").unwrap();
        let o = run(&f, &lib, true);
        assert_eq!(o.source_problem, Some(missing_folder(&f.dirs.instructions())));
        assert!(!f.dirs.instructions().exists());
        assert_eq!(f.read(1, "AGENTS.md"), "Be brief.");
        fs::rename(&f.dirs.root, f.base.join("moved-root")).unwrap();
        assert_eq!(run(&f, &lib, true).source_problem, Some(missing_folder(&f.dirs.root)));
        assert!(!f.dirs.root.exists());
    }

    #[test]
    fn a_retargeted_library_is_not_the_root_that_was_read() {
        let f = Fixture::new("source-retarget");
        let other = f.base.join("other");
        fs::create_dir(&other).unwrap();
        let link = f.base.join("source");
        link_dir(&link, &f.dirs.root);
        let dirs = Dirs { root: link.clone(), data: f.dirs.data.clone(), is_default: false };
        let pinned = open_source(&dirs, false).unwrap().unwrap();
        let id = pinned.id().unwrap();
        assert!(check_source_identity(&dirs, &id).is_ok());
        unlink_dir(&link);
        link_dir(&link, &other);
        assert!(check_source_identity(&dirs, &id).unwrap_err().contains("changed while it was being read"));
        unlink_dir(&link);
    }

    fn written_at(path: &Path) -> std::time::SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    /// `bytes` in the ledger's place, as if written at `at`.
    fn spoil(dirs: &Dirs, bytes: &[u8], at: std::time::SystemTime) {
        fs::write(dirs.ledger(), bytes).unwrap();
        fs::File::options().write(true).open(dirs.ledger()).unwrap().set_modified(at).unwrap();
    }

    /// What a power cut left of a ledger written without a flush: its
    /// length, all zeros, and the time of its writing.
    #[test]
    fn a_ledger_of_zeros_is_taken_from_the_copy_kept_at_the_last_save() {
        let f = Fixture::new("source-zeroed-ledger");
        f.skill("review", "Review it.");
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 3);
        let good = fs::read(f.dirs.ledger()).unwrap();
        assert_eq!(fs::read(f.dirs.kept_ledger()).unwrap(), good);
        let zeros = vec![0; good.len()];
        spoil(&f.dirs, &zeros, written_at(&f.dirs.ledger()));
        // Looking changes nothing on disk.
        assert!(run(&f, &lib, false).source_problem.is_none());
        assert_eq!(fs::read(f.dirs.ledger()).unwrap(), zeros);
        // The copies are known as Luna's, so a new text reaches them.
        f.skill("review", "Review it well.");
        let o = run(&f, &lib, true);
        assert!(o.source_problem.is_none());
        assert_eq!(o.written.len(), 3);
        assert!(f.read(1, "skills/review/SKILL.md").contains("Review it well."));
        assert!(!f.dirs.unreadable_ledger().exists());
        assert!(Ledger::parse(&fs::read(f.dirs.ledger()).unwrap()).is_ok());
        assert_eq!(fs::read(f.dirs.ledger()).unwrap(), fs::read(f.dirs.kept_ledger()).unwrap());
        // With no ledger at all the copy stands for none.
        fs::remove_file(f.dirs.ledger()).unwrap();
        assert!(Ledger::read(&f.dirs).unwrap().0.is_none());
    }

    /// An earlier Luna saves the ledger alone, and a person may edit it: the
    /// copy from before then could claim what is the person's by now.
    #[test]
    fn a_kept_copy_older_than_the_bad_ledger_is_not_used() {
        let f = Fixture::new("source-stale-kept-ledger");
        f.skill("review", "Review it.");
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 3);
        let theirs = f.account(1).join("skills/review/SKILL.md");
        fs::write(&theirs, "the person's own by now").unwrap();
        spoil(&f.dirs, &[0; 9], written_at(&f.dirs.kept_ledger()) + std::time::Duration::from_secs(1));
        let o = run(&f, &lib, true);
        assert!(o.source_problem.unwrap().contains(".unreadable"));
        assert!(o.written.is_empty() && o.removed.is_empty());
        assert_eq!(fs::read_to_string(&theirs).unwrap(), "the person's own by now");
        assert_eq!(fs::read(f.dirs.unreadable_ledger()).unwrap(), [0; 9]);
        assert!(f.dirs.kept_ledger().exists());
    }

    #[test]
    fn a_save_that_changes_nothing_writes_nothing_and_a_missing_copy_is_made_again() {
        let f = Fixture::new("source-unchanged-ledger");
        f.skill("review", "Review it.");
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        run(&f, &lib, true);
        run(&f, &lib, true);
        let long_ago = written_at(&f.dirs.ledger()) - std::time::Duration::from_secs(60);
        for path in [f.dirs.ledger(), f.dirs.kept_ledger()] {
            fs::File::options().write(true).open(path).unwrap().set_modified(long_ago).unwrap();
        }
        run(&f, &lib, true);
        assert_eq!(written_at(&f.dirs.ledger()), long_ago);
        assert_eq!(written_at(&f.dirs.kept_ledger()), long_ago);
        fs::remove_file(f.dirs.kept_ledger()).unwrap();
        run(&f, &lib, true);
        assert_eq!(fs::read(f.dirs.ledger()).unwrap(), fs::read(f.dirs.kept_ledger()).unwrap());
    }

    #[test]
    fn a_corrupt_ledger_is_quarantined_and_layout_stays_paused_until_it_is_restored() {
        let f = Fixture::new("source-corrupt-ledger");
        f.skill("review", "Review it.");
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 3);
        let good = fs::read(f.dirs.ledger()).unwrap();
        fs::write(f.dirs.ledger(), "partial").unwrap();
        fs::remove_file(f.dirs.kept_ledger()).unwrap();
        assert!(run(&f, &lib, false).source_problem.is_some());
        assert!(!f.dirs.unreadable_ledger().exists());
        for _ in 0..2 {
            let o = run(&f, &lib, true);
            assert!(o.source_problem.unwrap().contains(".unreadable"));
            assert!(o.written.is_empty() && o.removed.is_empty());
            assert!(!f.dirs.ledger().exists());
            assert_eq!(fs::read_to_string(f.dirs.unreadable_ledger()).unwrap(), "partial");
            assert!(f.read(1, "skills/review/SKILL.md").contains("Review it."));
        }
        fs::write(f.dirs.ledger(), "another bad ledger").unwrap();
        assert!(run(&f, &lib, true).source_problem.is_some());
        assert_eq!(fs::read_to_string(f.dirs.ledger()).unwrap(), "another bad ledger");
        assert_eq!(fs::read_to_string(f.dirs.unreadable_ledger()).unwrap(), "partial");
        crate::secret::write_private(&f.dirs.ledger(), &good).unwrap();
        assert!(run(&f, &lib, true).source_problem.is_none());
    }
}
