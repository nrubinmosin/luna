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
    /// The instructions its sessions get in place of their account's, by the
    /// reach entry they are for; None: none at all.
    pub instructions: BTreeMap<String, Option<String>>,
    pub found: bool,
    /// The accounts, as `provider/name`, whose sessions here would get each
    /// skill were the folder to say nothing of it (`inherited`); a skill no
    /// account's would get is not there.
    pub inherited: BTreeMap<String, Vec<String>>,
}

/// The accounts whose sessions in a folder would get a skill were it to say
/// nothing of it — by what the skill is meant for, or by the deepest folder
/// it lies in that says something.
pub(super) fn inherited(lib: &LibrarySettings, accounts: &[AccountInfo], f: &LibraryFolder, name: &str) -> Vec<String> {
    let outer: Vec<&LibraryFolder> = lib
        .folders
        .iter()
        .filter(|g| ident(Path::new(&g.path)) != ident(Path::new(&f.path)) && within(Path::new(&f.path), Path::new(&g.path)))
        .collect();
    accounts
        .iter()
        .filter(|a| gets_in(lib, outer.iter().copied(), name, a))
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
    pub removal_confirmation: Option<RemovalConfirmation>,
    pub instructions: Vec<InstructionsInfo>,
    /// The accounts that get no instructions however others reach them.
    pub no_instructions: Reach,
    /// The instructions each account gets, by `provider/name`; an account
    /// that gets none is not there.
    pub instructions_for: BTreeMap<String, String>,
    /// The `instructions.md` of before there could be several, still in the
    /// library beside `instructions/main.md`: nothing is laid out from it.
    pub old_instructions: Option<String>,
    pub skills: Vec<SkillInfo>,
    /// Every account, to pick a reach from.
    pub accounts: Vec<AccountInfo>,
    pub folders: Vec<FolderInfo>,
    pub places: Vec<Place>,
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

/// Whether a link `codex_manifests` keeps clear of, or a copy a pass would not
/// take out (a link on the way to it), is yet to be said: once a run, as a
/// pass comes with every session's start.
pub(super) fn link_is_news(link: &Path) -> bool {
    static SAID: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
    SAID.lock().unwrap_or_else(|e| e.into_inner()).insert(link.to_path_buf())
}

pub(super) fn overview(act: bool) -> Result<Overview, String> {
    // Only a pass that lays out needs the lock file (`lock_to_read`).
    let _guard = if act { lock()? } else { lock_to_read() };
    overview_locked(act)
}

pub(super) fn overview_locked(act: bool) -> Result<Overview, String> {
    overview_confirming(act, None)
}

pub(super) fn overview_confirming(act: bool, confirmation: Option<&str>) -> Result<Overview, String> {
    // A pass goes by settings as the file has them now, or not at all.
    let mut lib = if act { crate::settings::get_checked()?.library } else { crate::settings::get().library };
    let dirs = Dirs::for_source(lib.source.as_deref());
    // Folders listed before they kept their names keep the ones they have
    // gone by, which is what is on disk.
    if act && lib.folders.iter().any(|f| f.slug.is_empty()) {
        crate::settings::update(|s| settle_slugs(&mut s.library))?;
        settle_slugs(&mut lib);
    }
    overview_for(&dirs, lib, crate::accounts::list_accounts()?, act, confirmation)
}

pub(super) fn open_source(dirs: &Dirs, first_run: bool) -> Result<Option<Dir>, String> {
    let Some(_) = list_source(&dirs.root, !first_run)? else { return Ok(None) };
    Dir::open_followed(&dirs.root).map(Some).map_err(|e| format!("{}: {e}", dirs.root.display()))
}

fn overview_for(
    dirs: &Dirs,
    lib: LibrarySettings,
    accounts: Vec<AccountInfo>,
    act: bool,
    confirmation: Option<&str>,
) -> Result<Overview, String> {
    let (first_run, mut ledger, mut source_problem) = match Ledger::for_layout(dirs, act) {
        Ok((bytes, ledger)) => (dirs.is_default && bytes.is_none(), ledger, None),
        Err(e) => (false, Ledger::default(), Some(e)),
    };
    let root = match open_source(dirs, first_run) {
        Ok(root) => root,
        Err(e) => {
            source_problem.get_or_insert(e);
            None
        }
    };
    let mut found = root.is_some();
    let root_id = root.as_ref().and_then(|root| match root.id() {
        Ok(id) => Some(id),
        Err(e) => {
            source_problem.get_or_insert_with(|| format!("{}: {e}", dirs.root.display()));
            None
        }
    });
    if let Some(root) = root.as_ref().filter(|_| act && source_problem.is_none()) {
        if let Err(e) = migrate_instructions(dirs, root, ledger.has_instructions()) {
            source_problem = Some(e);
        }
    }
    let skills = if found { read_skills(dirs, ledger.has_skills()) } else { Ok(BTreeMap::new()) };
    let instructions = if found { read_instructions(dirs, ledger.has_instructions()) } else { Ok(BTreeMap::new()) };
    if let Some(id) = &root_id {
        // A directory can disappear even after read_dir opened it. Check
        // the folders with managed copies again before using the inventory.
        let inventory_problem = skills.as_ref().err().or_else(|| instructions.as_ref().err()).cloned().or_else(|| {
            [(dirs.skills(), ledger.has_skills()), (dirs.instructions(), ledger.has_instructions())]
                .into_iter()
                .filter(|&(_, required)| required)
                .find_map(|(path, _)| list_source(&path, true).err())
        });
        if let Err(e) = check_source_identity(dirs, id) {
            found = false;
            source_problem = source_problem.or(Some(e));
        }
        source_problem = source_problem.or(inventory_problem);
    }
    let units = if found { units(dirs, &lib, &accounts, &skills, &instructions) } else { Vec::new() };
    let removal_confirmation = root_id
        .filter(|_| source_problem.is_none())
        .and_then(|id| confirm_removal(dirs, &id, &lib, &accounts, &units, &ledger))
        .filter(|pending| Some(pending.token.as_str()) != confirmation);
    let lay_out = act && found && source_problem.is_none() && removal_confirmation.is_none();
    let p = pass(dirs, &accounts, &lib.folders, &units, &mut ledger, lay_out);
    if lay_out {
        codex_manifests(&lib, &accounts, &mut ledger);
        prune_folder_dirs(dirs);
        ledger.save(dirs)?;
        sweep_backups(dirs);
    }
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
    let instructions_for =
        accounts.iter().filter_map(|a| Some((format!("{}/{}", a.provider.as_str(), a.name), chosen(&lib, have, a)?.to_string()))).collect();
    let old_instructions = dirs.root.join(OLD_INSTRUCTIONS);
    let skills: Vec<SkillInfo> = skills
        .unwrap_or_default()
        .into_values()
        .map(|(info, _)| SkillInfo {
            accounts: lib.skills.get(&info.name).cloned().unwrap_or_default(),
            audience: skill_audience(&lib, &info.name),
            ..info
        })
        .collect();
    let folders = lib
        .folders
        .iter()
        .map(|f| FolderInfo {
            found: Path::new(&f.path).is_dir(),
            inherited: skills
                .iter()
                .map(|s| (s.name.clone(), inherited(&lib, &accounts, f, &s.name)))
                .filter(|(_, gets)| !gets.is_empty())
                .collect(),
            path: f.path.clone(),
            skills: f.skills.clone(),
            instructions: f.instructions.clone(),
        })
        .collect();
    let overridden = accounts
        .iter()
        .filter(|a| a.provider == Provider::Codex && Path::new(&a.path).join("AGENTS.override.md").is_file())
        .map(|a| a.name.clone())
        .collect();
    // An entry given per session that some Codex session could not be given
    // at all, its config's own developer_instructions leaving no room (role.rs).
    let mut over = if found { codex_overflows(dirs, &lib, &accounts) } else { BTreeMap::new() };
    let mut info = |name: &String, text| {
        let mut i = instructions_info(name, text, &lib);
        i.problem = i.problem.or_else(|| over.remove(name));
        i
    };
    Ok(Overview {
        root: dirs.root.to_string_lossy().into_owned(),
        is_default: lib.source.is_none(),
        found,
        source_problem,
        removal_confirmation,
        instructions: instructions.as_ref().map(|i| i.iter().map(|(name, text)| info(name, text)).collect()).unwrap_or_default(),
        instructions_for,
        old_instructions: old_instructions.is_file().then(|| old_instructions.to_string_lossy().into_owned()),
        skills,
        no_instructions: lib.no_instructions,
        accounts,
        folders,
        places: p.places,
        written: p.written,
        removed: p.removed,
        not_removed: p.not_removed,
        found_instructions,
        overridden,
        system: SYSTEM_TEXTS.iter().filter_map(|t| resolve_text(dirs, t.name)).map(|r| r.state()).collect(),
        system_aside: set_aside(dirs),
    })
}

fn check_source_identity(dirs: &Dirs, id: &str) -> Result<(), String> {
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
    pub(super) message: String,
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
    let mut kinds = Vec::new();
    let mut selection = Vec::new();
    for (file, kind) in [(false, "skill copies"), (true, "instructions copies")] {
        // A readable unit can leave a copy even at a new destination. A
        // failed unit keeps any old copy in place but cannot lay one out.
        if units.iter().any(|u| u.file == file && u.source.is_ok()) {
            continue;
        }
        let copies: Vec<_> = ledger.written.iter().filter(|(_, h)| is_file(h) == file).map(|(path, _)| path).collect();
        if copies.iter().any(|path| top_of(dirs, accounts, &lib.folders, Path::new(path)).is_some()) {
            kinds.push(kind);
            selection.extend(copies);
        }
    }
    if kinds.is_empty() {
        return None;
    }
    let noted = serde_json::to_vec(&(dirs.root.to_string_lossy(), id, &kinds, selection)).expect("string lists serialize");
    let token = sha256_hex(&noted);
    let message = format!(
        "No readable entries would be laid out as {}. Press Sync to confirm removal of copies no longer wanted.",
        kinds.join(" and ")
    );
    Some(RemovalConfirmation { token, message })
}

/// A settings change, then a pass to lay it out: under the lock from the
/// start, so that a change made is one laid out, or with no lock not made.
pub(super) fn change(f: impl FnOnce(&mut LibrarySettings)) -> Result<Overview, String> {
    let _guard = lock()?;
    crate::settings::update(|s| f(&mut s.library))?;
    overview_locked(true)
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
        assert!(pending.message.contains("skill copies and instructions copies"));
        let confirmed = |token: &str| overview_for(&f.dirs, lib.clone(), f.accounts.clone(), true, Some(token)).unwrap();
        assert!(confirmed("another source").removed.is_empty());
        let other = Dirs { root: f.base.join("other"), data: f.dirs.data.clone(), is_default: false };
        fs::create_dir(&other.root).unwrap();
        let change = |confirmation| overview_for(&other, lib.clone(), f.accounts.clone(), true, confirmation).unwrap();
        assert!(change(None).source_problem.is_some(), "a bare root cannot be confirmed");
        fs::create_dir(other.skills()).unwrap();
        fs::create_dir(other.instructions()).unwrap();
        let o = change(Some(&pending.token));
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
        assert!(o.removal_confirmation.unwrap().message.contains("skill copies"));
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

    #[test]
    fn a_corrupt_ledger_is_quarantined_and_layout_stays_paused_until_it_is_restored() {
        let f = Fixture::new("source-corrupt-ledger");
        f.skill("review", "Review it.");
        let lib = LibrarySettings { skills: skills(&["review"]), ..Default::default() };
        assert_eq!(run(&f, &lib, true).written.len(), 3);
        let good = fs::read(f.dirs.ledger()).unwrap();
        fs::write(f.dirs.ledger(), "partial").unwrap();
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
