//! The folders the user names: the name each one's skills wait under, the Codex
//! plugins they wait in (Claude Code's are each session's own,
//! session_plugin.rs), and what a session started in one, or in a worktree of
//! it, is given and has hidden.

use super::*;

/// Each folder of the library with the name its skills wait under: the one it
/// keeps (`LibraryFolder::slug`), unless an earlier folder keeps that too, else
/// one made for it (`fresh_slug`) past those kept. A list with none kept, as
/// before they were, gets the names it always had: by its order.
pub(super) fn folder_slugs(folders: &[LibraryFolder]) -> Vec<(&LibraryFolder, String)> {
    let mut taken = BTreeSet::new();
    let kept: Vec<bool> = folders.iter().map(|f| slug_ok(&f.slug) && taken.insert(f.slug.clone())).collect();
    folders
        .iter()
        .zip(kept)
        .map(|(f, kept)| {
            if kept {
                return (f, f.slug.clone());
            }
            let slug = fresh_slug(&f.path, &taken);
            taken.insert(slug.clone());
            (f, slug)
        })
        .collect()
}

/// A name for the folder at `path` to keep its skills under: its own name as
/// `check_name` takes names — the prefix Codex lists them by, and a part of a
/// `-c` key, which Codex splits at every dot — with `-2`, `-3` after one taken.
pub(super) fn fresh_slug(path: &str, taken: &BTreeSet<String>) -> String {
    let own = Path::new(path).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let base: String = own.chars().map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() { c } else { '-' }).collect();
    let base: String = base.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(56).collect();
    let base = if base.is_empty() { "folder".to_string() } else { base.trim_end_matches('-').to_string() };
    std::iter::once(base.clone()).chain((2..).map(|i| format!("{base}-{i}"))).find(|s| !taken.contains(s)).unwrap_or(base)
}

/// Whether a kept slug is one `fresh_slug` could have made: a settings file
/// edited by hand is not to put a dot or a path in a `-c` key.
fn slug_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Every folder keeps the name it goes by now, so that none passes to another
/// as an earlier one goes.
pub(super) fn settle_slugs(lib: &mut LibrarySettings) {
    let slugs: Vec<String> = folder_slugs(&lib.folders).into_iter().map(|(_, s)| s).collect();
    for (f, slug) in lib.folders.iter_mut().zip(slugs) {
        f.slug = slug;
    }
}

/// The names folders' skills wait under on disk: each Codex account's
/// marketplace. A folder gone may have left copies changed since there, which
/// stay: a new folder is not to take them up as its own.
pub(super) fn slugs_on_disk() -> BTreeSet<String> {
    let names = |dir: PathBuf| -> Vec<String> {
        std::fs::read_dir(dir).map(|e| e.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
    };
    let mut out = BTreeSet::new();
    for a in crate::accounts::list_accounts().unwrap_or_default().iter().filter(|a| a.provider == Provider::Codex) {
        out.extend(names(codex_market_dir(a)));
    }
    out
}

/// Luna's marketplace folder in a Codex account's plugin cache.
fn codex_market_dir(a: &AccountInfo) -> PathBuf {
    Path::new(&a.path).join("plugins").join("cache").join(CODEX_MARKET)
}

/// A folder's plugin in a Codex account: its version folder, `local` — the
/// one Codex takes over any version — holding the manifest and `skills/`.
pub(super) fn codex_plugin_dir(a: &AccountInfo, slug: &str) -> PathBuf {
    codex_market_dir(a).join(slug).join("local")
}

/// Whether the account has the skill as a whole, in its own `skills/`.
pub(super) fn account_copy_for(lib: &LibrarySettings, name: &str, a: &AccountInfo) -> bool {
    lib.skills.get(name).is_some_and(|reach| reaches(reach, a))
}

pub(super) fn same_scope(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    if let (Ok(a), Ok(b)) = (crate::held::Dir::open_followed(a), crate::held::Dir::open_followed(b)) {
        return a.same_directory(&b);
    }
    ident(&resolved(a)) == ident(&resolved(b))
}

/// Whether a folder gives its sessions on the account a copy of the skill of
/// their own: where it gives the skill to the account, unless the account
/// has it as a whole already — twice over, the session would list it under
/// its own name and again in the folder's plugin — or a folder this one lies
/// in gives it a copy: every session here lies in that one too, and would
/// list both (as `<outer>:<name>` and `<inner>:<name>`). An outer folder that
/// may not give now (`ScopeIndex::gives`) does not count.
pub(super) fn folder_copy_for(
    scopes: &folder_scope::ScopeIndex,
    lib: &LibrarySettings,
    f: &LibraryFolder,
    name: &str,
    a: &AccountInfo,
) -> bool {
    let gives = |g: &LibraryFolder| g.skills.get(name).is_some_and(|reach| reaches(reach, a));
    let outer = |g: &&LibraryFolder| {
        let paths = scopes.get(f).zip(scopes.get(g)).filter(|_| scopes.gives(f) && scopes.gives(g));
        paths.is_some_and(|(path, other)| !other.same(path) && other.contains(path))
    };
    gives(f) && !account_copy_for(lib, name, a) && !lib.folders.iter().filter(outer).any(gives)
}

/// Whether the sessions on an account whose work lies in these folders get
/// the skill. The deepest setting decides, with exclusions winning ties
/// between entries for the same directory. A folder that may not give now
/// (`ScopeIndex::gives`) still excludes, so an exclusion stands unless a
/// folder inside it that may give takes the skill back.
pub(super) fn gets_in<'a>(
    scopes: &folder_scope::ScopeIndex,
    lib: &LibrarySettings,
    lies_in: impl IntoIterator<Item = &'a LibraryFolder>,
    name: &str,
    a: &AccountInfo,
) -> bool {
    let mut given = Vec::new();
    let mut excluded = Vec::new();
    for f in lies_in {
        let Some((path, reach)) = scopes.get(f).zip(f.skills.get(name)) else { continue };
        if !reaches(reach, a) {
            excluded.push(path);
        } else if scopes.gives(f) {
            given.push(path);
        }
    }
    let taken_back = |off: &&folder_scope::ScopePath| given.iter().any(|on| off.contains(on) && !off.same(on));
    excluded.iter().all(taken_back) && (!given.is_empty() || account_copy_for(lib, name, a))
}

/// Installs the manifest before the pass treats a folder skill as current.
/// A manifest someone else changed or put there stays theirs.
pub(super) fn ensure_codex_manifest(top: &Path, plugin: &Path, path: &str, ledger: &mut Ledger) -> Result<(), String> {
    let manifest = plugin.join(".codex-plugin").join("plugin.json");
    let key = manifest.to_string_lossy().into_owned();
    manifest_path(top, &manifest)?;
    let slug = plugin.parent().and_then(Path::file_name).ok_or("Missing plugin name")?.to_string_lossy();
    let json = serde_json::json!({
        "name": slug,
        "description": format!("Skills Luna's library gives sessions in {path}"),
        "skills": "./skills/",
    });
    let text = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())? + "\n";
    let desired = Files::from([(String::new(), text.into_bytes())]);
    let there = read_at(&manifest, true)?;
    let known = ledger.manifests.iter().find(|p| ident(Path::new(p)) == ident(&manifest)).cloned();
    if let Some(there) = &there {
        if *there == desired {
            if let Some(known) = known {
                ledger.manifest_hashes.insert(known, hashes(&desired));
            }
            return Ok(());
        }
        if known.as_ref().and_then(|k| ledger.manifest_hashes.get(k)) != Some(&hashes(there)) {
            return Err(format!("{} holds a manifest Luna does not own", manifest.display()));
        }
    }
    write_over(&manifest, true, &desired, &there.unwrap_or_default()).map_err(|e| e.to_string())?;
    if let Some(known) = known {
        ledger.manifests.remove(&known);
        ledger.manifest_hashes.remove(&known);
    }
    ledger.manifests.insert(key.clone());
    ledger.manifest_hashes.insert(key, hashes(&desired));
    Ok(())
}

fn manifest_path(top: &Path, manifest: &Path) -> Result<(), String> {
    no_link_between(top, manifest)?;
    match std::fs::symlink_metadata(manifest) {
        Ok(m) if crate::boundary::is_link(&m) || !m.is_file() => Err(format!("{} is a link or is not a plain file", manifest.display())),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", manifest.display())),
    }
}

/// Removes empty plugins' tracked manifests. Changed manifests are backed
/// up and left in place, and old path-only notes cannot authorize a delete.
pub(super) fn codex_manifests(dirs: &Dirs, lib: &LibrarySettings, accounts: &[AccountInfo], ledger: &mut Ledger) -> Vec<String> {
    let slugs: BTreeMap<String, &str> = folder_slugs(&lib.folders).into_iter().map(|(f, s)| (s, f.path.as_str())).collect();
    let mut failures = Vec::new();
    for a in accounts.iter().filter(|a| a.provider == Provider::Codex) {
        let market = codex_market_dir(a);
        let mut names: BTreeSet<String> = slugs.keys().cloned().collect();
        if let Ok(entries) = std::fs::read_dir(&market) {
            names.extend(entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()));
        }
        for slug in names {
            let plugin = codex_plugin_dir(a, &slug);
            let manifest = plugin.join(".codex-plugin").join("plugin.json");
            let id = ident(&manifest);
            let noted = ledger.manifests.iter().find(|m| ident(Path::new(m)) == id).cloned();
            let top = Path::new(&a.path);
            let result = (|| {
                manifest_path(top, &manifest)?;
                let skills = plugin.join("skills");
                no_link_between(top, &skills.join(SKILL_FILE))?;
                let holds = match std::fs::read_dir(&skills) {
                    Ok(mut entries) => entries.next().is_some(),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                    Err(e) => return Err(format!("{}: {e}", skills.display())),
                };
                if holds {
                    if let Some(path) = slugs.get(&slug) {
                        ensure_codex_manifest(top, &plugin, path, ledger)?;
                    }
                } else if let Some(noted) = &noted {
                    if let Some(there) = read_at(&manifest, true)? {
                        match ledger.manifest_hashes.get(noted) {
                            Some(h) if *h == hashes(&there) => {
                                manifest_path(top, &manifest)?;
                                take_out(&manifest, true, &there).map_err(|e| e.to_string())?;
                            }
                            _ => {
                                back_up(dirs, &manifest, &there)?;
                            }
                        }
                    }
                    ledger.manifests.remove(noted);
                    ledger.manifest_hashes.remove(noted);
                    for dir in [skills, plugin.join(".codex-plugin"), plugin, market.join(&slug), market.clone()] {
                        let _ = std::fs::remove_dir(dir);
                    }
                }
                Ok::<_, String>(())
            })();
            if let Err(why) = result {
                if noted.is_some() || slugs.contains_key(&slug) {
                    failures.push(why.clone());
                }
                if link_is_news(&manifest) {
                    crate::log::warn("library", &format!("Luna leaves the plugin manifest at {} alone: {why}", manifest.display()));
                }
            }
        }
    }
    failures
}

/// The folders an earlier Luna made in `library-folders` for Claude Code's
/// sessions in a folder, `<slug>/<account>/.claude/skills`, once nothing is
/// left in them, and each folder above that this leaves empty, up to
/// `library-folders` itself: no session reads them now (its folder skills
/// are a plugin of its own, session_plugin.rs), and a pass takes out the
/// copies Luna wrote there, each skill's folder with them (pass.rs `pass`).
/// Only that layout: any other folder there, empty or not (an accounts
/// folder put there, say), stays, and so do the folders around it. Listed
/// folders' are no longer kept for their sessions: none is given them. No
/// link is gone through or taken out: at `library-folders` it leads out of
/// Luna's data folder.
pub(super) fn prune_folder_dirs(dirs: &Dirs) {
    let top = dirs.folders();
    let plain = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !crate::boundary::is_link(&m));
    let dirs_in = |p: &Path| -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(p) else { return Vec::new() };
        entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()
    };
    if !plain(&top) {
        return;
    }
    let mut any = false;
    for slug in dirs_in(&top) {
        let mut emptied = false;
        for holder in dirs_in(&slug) {
            let claude = holder.join(".claude");
            let skills = claude.join("skills");
            emptied |= plain(&claude) && plain(&skills) && [&skills, &claude, &holder].into_iter().all(|d| std::fs::remove_dir(d).is_ok());
        }
        any |= emptied && std::fs::remove_dir(&slug).is_ok();
    }
    if any {
        let _ = std::fs::remove_dir(&top);
    }
}

/// What a session Luna starts gets of the library's folders.
#[derive(Default, Debug, PartialEq)]
pub struct SessionSkills {
    pub(crate) role_text: Option<&'static str>,
    pub(crate) receipt: Vec<luna_window::dto::LibraryReceipt>,
    /// For its CLI: Codex a `-c` per folder's plugin and a capped one for the
    /// skills its folders keep from it; Claude Code nothing until the `--plugin-dir`
    /// of `plugins` is added once they are made (`give_plugins`).
    pub args: Vec<String>,
    /// Claude Code: the folders' skills this session is given as plugins
    /// of its own, one per folder, only the skills it is to have in them.
    pub plugins: Vec<FolderPlugin>,
    /// The account's skills its folders keep from the session, as its CLI
    /// keys them: Claude Code by the name it
    /// lists them under — `skillOverrides` in the settings it is started with
    /// (pty/start.rs `claude_settings_file`), the one way to keep a skill from
    /// a session that its account has as a whole; Codex helpers by the path of the
    /// skill's `SKILL.md` in the thread's `skills.config`, so a skill of the repository's
    /// that happens to share the name, or one whose front matter names it
    /// otherwise than its folder, is neither hidden nor missed.
    pub hidden: Vec<String>,
    /// Codex chats: the skills to hide that did not fit the command line's room for
    /// them (`CODEX_HIDE_MAX`), by path: visible to the session after all.
    pub unhidden: Vec<String>,
    /// Claude Code: the memory files of the other folders added to the
    /// session, which reading the library's instructions would have it read
    /// too (claude/launch.rs `memory_excludes`); set by the session's start,
    /// in `claudeMdExcludes`.
    pub memory_off: Vec<String>,
    /// Claude Code: the folders `memory_off` would have left out but could
    /// not, their patterns colliding with the session's own instruction paths
    /// (claude/launch.rs `keep_own_memory`), said as what Luna applied.
    pub memory_kept: Vec<String>,
    /// The library's instructions for some roles that this session's role
    /// takes and its account's reach does, by name and in name order, with
    /// their text: given to it alone, in its role layers (role.rs), never laid
    /// into an account (audience.rs).
    pub role_entries: Vec<(String, String)>,
    /// What of the above the entries' audience decided (library/audience.rs),
    /// said as what Luna applied (`audience_applied`).
    pub audience: Vec<String>,
}

/// What a session Luna starts gets of the library's folders, for each folder
/// its work lies in — the folder it starts in, or the project a worktree of
/// it belongs to: Claude Code a plugin of the session's own holding the
/// skills that folder gives it (`FolderPlugin`), Codex a `-c` turning that
/// folder's plugin on where the account has one; and, from either, the skills those folders keep from it
/// (`gets_in`) hidden. Due at every start, resumes and each helper turn
/// included: one started without them keeps the skills named in its
/// conversation, and none of them answers. Its caller lays the library out
/// first (`lay_out_for`), so the session reads its copies as the library has
/// them now — off any lock of the caller's, as a pass reads and writes every
/// account's copies. `role`: whose session it is, for the entries meant for
/// some roles alone (library/audience.rs).
pub fn session_args(provider: Provider, account_path: &str, folder: &str, role: Role) -> SessionSkills {
    // A library a test holds, for the accounts it made (testkit
    // `GoldenLibrary`), in place of Luna's own settings and accounts.
    #[cfg(test)]
    if let Some((dirs, lib, a)) = held(provider, account_path) {
        return folder_args(&dirs, &lib, &a, folder, role);
    }
    let nothing = || SessionSkills { role_text: role_text_name(role), ..Default::default() };
    // Settings that never read say of no skill whom it is for: the defaults
    // give none to anybody, and would have every copy hidden.
    let Ok((settings, _)) = crate::settings::get_to_show() else { return nothing() };
    let lib = settings.library;
    let dirs = Dirs::for_source(lib.source.as_deref());
    let plain = lib.folders.is_empty() && lib.audience.is_empty() && lib.runs_on.is_empty();
    let account = crate::accounts::list_accounts()
        .unwrap_or_default()
        .into_iter()
        .find(|a| a.provider == provider && crate::pty::same_dir(&a.path, account_path));
    // With no rule at all, only a copy left in the account is to be hidden:
    // of a skill gone, or of one the account is to have no more.
    let leftovers = |a: &AccountInfo| {
        let laid = laid_here(&dirs, a);
        laid.iter().flat_map(BTreeMap::values).any(|name| !account_copy_for(&lib, name, a))
            || !left_behind(&dirs, &lib, a, laid.as_ref()).is_empty()
    };
    match account.filter(|a| !plain || leftovers(a)) {
        Some(a) => folder_args(&dirs, &lib, &a, folder, role),
        None => nothing(),
    }
}

pub(super) fn folder_args(dirs: &Dirs, lib: &LibrarySettings, a: &AccountInfo, folder: &str, role: Role) -> SessionSkills {
    folder_args_for_projects(dirs, lib, a, folder, role, crate::core_volume::root().map(|p| p.join("projects")))
}

fn folder_args_for_projects(
    dirs: &Dirs,
    lib: &LibrarySettings,
    a: &AccountInfo,
    folder: &str,
    role: Role,
    projects: Option<PathBuf>,
) -> SessionSkills {
    use luna_window::dto::LibraryReceiptKind::*;
    // Where an entry runs comes first (runs_on.rs): no folder's rule, checked
    // or not, brings back what does not run here.
    let saved = lib;
    let lib = &saved.at(here());
    let scopes = folder_scope::ScopeIndex::new(&lib.folders, Some(folder), projects);
    let lies_in = lying_in(&scopes, lib);
    let content = confirmed_source(dirs).and_then(|(root, id)| {
        let out = folder_content(dirs, &root, lib, a, &scopes, &lies_in, role);
        check_source_identity(dirs, &id).ok()?;
        Some(out)
    });
    let mut laid = laid_here(dirs, a);
    let gone = left_behind(dirs, saved, a, laid.as_ref());
    if let Some(laid) = &mut laid {
        gone.iter().for_each(|(name, _)| drop(laid.remove(&ident(Path::new(name)))));
    }
    let Hidden { mut kept, mut left, by_audience, mut receipt } =
        hidden_here(lib, a, &scopes, &lies_in, role, content.is_some(), laid.as_ref());
    for (name, why) in gone {
        left.insert(match a.provider {
            Provider::Claude => name.clone(),
            Provider::Codex => skill_path(&Path::new(&a.path).join("skills"), &name),
        });
        receipt.push(super::receipt(HiddenSkill, name, Some(why.into())));
    }
    let source_ready = content.is_some();
    let mut content = content.unwrap_or_default();
    if source_ready || a.provider == Provider::Codex {
        let wanted = |name: &str| gets_in(&scopes, lib, lies_in.iter().map(|(f, _)| *f), name, a) && skill_audience(lib, name).takes(role);
        let installed = |name: &str, skills: &Path| {
            let file = skills.join(name).join(SKILL_FILE);
            check_skill_name(name).is_ok() && no_link_between(Path::new(&a.path), &file).is_ok() && file.is_file()
        };
        let account_skills = Path::new(&a.path).join("skills");
        let mut received: BTreeSet<_> = lib
            .skills
            .keys()
            .filter(|name| source_ready && wanted(name) && account_copy_for(lib, name, a) && installed(name, &account_skills))
            .cloned()
            .collect();
        if a.provider == Provider::Codex {
            for (folder, slug) in &lies_in {
                let plugin = codex_plugin_dir(a, slug);
                let manifest = plugin.join(".codex-plugin").join("plugin.json");
                let top = Path::new(&a.path);
                if manifest_path(top, &manifest).is_err() || !manifest.is_file() {
                    continue;
                }
                let skills = plugin.join("skills");
                let mut allowed = Vec::new();
                let mut excluded = BTreeSet::new();
                if no_link_between(top, &skills.join(SKILL_FILE)).is_ok() {
                    if let Ok(entries) = std::fs::read_dir(&skills) {
                        for name in entries.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| installed(n, &skills)) {
                            if source_ready && scopes.gives(folder) && wanted(&name) && folder_copy_for(&scopes, lib, folder, &name, a) {
                                allowed.push(name);
                            } else {
                                excluded.insert(skill_path(&skills, &name));
                            }
                        }
                    }
                }
                let all: BTreeSet<&String> = kept.iter().chain(&left).chain(&excluded).collect();
                let fits = excluded.is_empty() || codex_hiding_fits(all.into_iter());
                let enabled = !allowed.is_empty() && fits;
                if enabled {
                    received.extend(allowed);
                }
                // A plugin is off when none of its skills may be used, or
                // when its excluded copies cannot all be hidden at startup.
                content.args.extend(["-c".into(), format!("plugins.{slug}@{CODEX_MARKET}.enabled={enabled}")]);
                if fits {
                    kept.extend(excluded);
                }
            }
        }
        receipt.extend(received.into_iter().map(|name| super::receipt(Skill, name, None)));
    }
    // What a rule keeps out comes first: a copy that only waits to be taken
    // out is not to push it off the end of Codex's list.
    let left: Vec<String> = left.difference(&kept).cloned().collect();
    let hidden = kept.into_iter().chain(left).collect();
    let mut out = apply_hiding(a.provider, role, content, hidden, by_audience);
    if a.provider == Provider::Codex {
        receipt.retain(|entry| {
            entry.kind != HiddenSkill
                || !out.unhidden.iter().any(|path| {
                    Path::new(path).parent().and_then(Path::file_name).and_then(|name| name.to_str()) == Some(entry.name.as_str())
                })
        });
    }
    out.role_text = role_text_name(role);
    out.receipt = receipt;
    out
}

/// The listed folders a session's work lies in, each with its slug.
fn lying_in<'a>(scopes: &folder_scope::ScopeIndex, lib: &'a LibrarySettings) -> Vec<(&'a LibraryFolder, String)> {
    let holds = |f: &LibraryFolder| scopes.get(f).zip(scopes.work.as_ref()).is_some_and(|(scope, work)| scope.contains(work));
    folder_slugs(&lib.folders).into_iter().filter(|(f, _)| holds(f)).collect()
}

fn folder_content(
    dirs: &Dirs,
    root: &crate::held::Dir,
    lib: &LibrarySettings,
    a: &AccountInfo,
    scopes: &folder_scope::ScopeIndex,
    lies_in: &[(&LibraryFolder, String)],
    role: Role,
) -> SessionSkills {
    let skills = root.read_child("skills").ok().flatten();
    let instructions = root.read_child(INSTRUCTIONS_DIR).ok().flatten();
    let mut out = SessionSkills::default();
    if a.provider == Provider::Claude {
        for (f, slug) in lies_in {
            let skills: BTreeMap<String, Files> = f
                .skills
                .keys()
                .filter(|n| scopes.gives(f) && folder_copy_for(scopes, lib, f, n, a) && skill_audience(lib, n).takes(role))
                .filter(|n| gets_in(scopes, lib, lies_in.iter().map(|(f, _)| *f), n, a))
                .filter_map(|n| Some((n.clone(), read_skill(skills.as_ref()?, &dirs.skills(), n).ok()?)))
                .collect();
            if !skills.is_empty() {
                out.plugins.push(FolderPlugin { slug: slug.clone(), skills });
            }
        }
    }
    // The library's instructions for some roles, this one among them, whose
    // reach takes the account: each given to this session alone, all of them
    // in name order. Blank or missing files contribute no layer.
    for (name, reach) in &lib.instructions {
        let audience = instructions_audience(lib, name);
        if laid_into_accounts(lib, name) || !audience.takes(role) || !reaches(reach, a) {
            continue;
        }
        let text = instructions.as_ref().and_then(|dir| read_file(dir, &format!("{name}.md")).ok()).and_then(|t| String::from_utf8(t).ok());
        if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
            out.audience.push(given_note(name, audience));
            out.role_entries.push((name.clone(), text));
        }
    }
    out
}

fn codex_hide(path: &str) -> String {
    format!("{{path={},enabled=false}}", toml_edit::Value::from(path))
}

fn codex_hiding_fits<'a>(paths: impl Iterator<Item = &'a String>) -> bool {
    let mut size = command_line_units("skills.config=[]");
    for path in paths {
        size += command_line_units(&codex_hide(path)) + 1;
        if size > CODEX_HIDE_MAX {
            return false;
        }
    }
    true
}

fn codex_hide_value(entries: &[String]) -> String {
    format!("skills.config=[{}]", entries.join(","))
}

/// As many of the paths as Codex's list has room for, in their order, as its
/// entries; and those that find none.
fn codex_hide_list(hidden: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut entries, mut trimmed) = (Vec::new(), Vec::new());
    for path in hidden {
        entries.push(codex_hide(path));
        if command_line_units(&codex_hide_value(&entries)) > CODEX_HIDE_MAX {
            entries.pop();
            trimmed.push(path.clone());
        }
    }
    (entries, trimmed)
}

/// A Codex account some of whose sessions have no room on their list for all
/// that would be kept from them.
pub(crate) struct NoRoom {
    pub account: String,
    pub fits: usize,
    pub hidden: usize,
}

/// Whether `after` in place of `before` leaves some Codex session seeing a
/// skill that a rule keeps from it and that found room on its list before, or
/// was not on it. Asked for a chat's change; the window's goes on, and a chat
/// says how many stay visible to it.
pub(crate) fn no_room_to_hide(before: &LibrarySettings, after: &LibrarySettings) -> Result<Option<NoRoom>, String> {
    let dirs = Dirs::for_source(after.source.as_deref());
    let accounts = crate::accounts::list_accounts()?;
    Ok(accounts.iter().filter(|a| a.provider == Provider::Codex).find_map(|a| no_room(&dirs, before, after, a)))
}

fn no_room(dirs: &Dirs, before: &LibrarySettings, after: &LibrarySettings, a: &AccountInfo) -> Option<NoRoom> {
    let (before, after) = (before.at(here()), after.at(here()));
    let laid = laid_here(dirs, a);
    let own = Path::new(&a.path).join("skills");
    let names: BTreeSet<&String> =
        after.skills.keys().chain(after.audience.skills.keys()).chain(laid.iter().flat_map(BTreeMap::values)).collect();
    let mut most: BTreeSet<String> = names.into_iter().map(|name| skill_path(&own, name)).collect();
    for (f, slug) in folder_slugs(&after.folders) {
        let plugin = codex_plugin_dir(a, &slug).join("skills");
        most.extend(f.skills.keys().flat_map(|name| [skill_path(&own, name), skill_path(&plugin, name)]));
    }
    // With all of them hidden there is room still: no folder is looked at.
    if codex_hiding_fits(most.iter()) {
        return None;
    }
    let projects = crate::core_volume::root().map(|p| p.join("projects"));
    // A session in none of the listed folders, and one in each.
    std::iter::once(&a.path).chain(after.folders.iter().map(|f| &f.path)).find_map(|place| {
        let scopes = folder_scope::ScopeIndex::new(&after.folders, Some(place), projects.clone());
        Role::ALL.into_iter().find_map(|role| {
            let kept = |lib: &LibrarySettings| -> Vec<String> {
                hidden_here(lib, a, &scopes, &lying_in(&scopes, lib), role, true, laid.as_ref()).kept.into_iter().collect()
            };
            let hidden = kept(&after);
            let (entries, trimmed) = codex_hide_list(&hidden);
            if trimmed.is_empty() {
                return None;
            }
            let seen = codex_hide_list(&kept(&before)).1;
            let more = trimmed.iter().any(|path| !seen.contains(path));
            more.then(|| NoRoom { account: format!("codex/{}", a.name), fits: entries.len(), hidden: hidden.len() })
        })
    })
}

/// `hidden` is in the order it is to go into Codex's list.
fn apply_hiding(provider: Provider, role: Role, mut out: SessionSkills, hidden: Vec<String>, by_audience: Vec<String>) -> SessionSkills {
    out.audience.extend(by_audience);
    match provider {
        Provider::Claude => out.hidden = hidden,
        // One `-c` for them all: a second on the key would take the first's
        // place. Codex adds its entries to the account's own `skills.config`
        // ones, selector by selector, rather than putting them in their place.
        // By path (a `SKILL.md`'s), as Codex's `skills.config` takes it: a
        // spelling of it that Codex normalizes alike, junctions followed
        // (0.169.0).
        // Keep the capped argv override for helpers too until thread-level
        // filtering is verified. A helper also sends the full list with its thread.
        Provider::Codex if !hidden.is_empty() => {
            let (entries, trimmed) = codex_hide_list(&hidden);
            if !trimmed.is_empty() {
                crate::log::warn(
                    "library",
                    &format!(
                        "library.hidden-trimmed: {} of {} skills to hide from a Codex session ({role:?}) do not fit its command line",
                        trimmed.len(),
                        hidden.len()
                    ),
                );
            }
            if !entries.is_empty() {
                out.args.extend(["-c".to_string(), codex_hide_value(&entries)]);
            }
            if role == Role::Chat {
                out.unhidden = trimmed;
            } else {
                out.hidden = hidden;
            }
        }
        Provider::Codex => {}
    }
    out
}

/// What `hidden_here` finds.
struct Hidden {
    /// Kept from the session by a rule: its role, or a folder it lies in.
    kept: BTreeSet<String>,
    /// Copies in an account that is to have the skill no more.
    left: BTreeSet<String>,
    /// Which of them the role decided, as said to the person.
    by_audience: Vec<String>,
    receipt: Vec<luna_window::dto::LibraryReceipt>,
}

/// The skills a session on this account would see that it is not given, as
/// its CLI keys them: Claude Code the account's own copy
/// by the skill's name (`skillOverrides`); Codex each copy by the path of its `SKILL.md` (`skill_path`), the account's
/// own and a folder's plugin's, so a skill of the repository's with the same
/// name stays. A Claude Code plugin holds only what its session is given
/// (`folder_args`), so a copy kept from it is never made. A skill not meant
/// for this session's role (`role`) is kept from it wherever it comes from,
/// and said in `by_audience`.
///
/// The account has a copy where the settings give it one, and where Luna's is
/// on disk still (`laid`, runs_on.rs `laid_here`) whatever they say now: a
/// pass that waits for the person, or could not remove it, shows it to nobody.
fn hidden_here(
    lib: &LibrarySettings,
    a: &AccountInfo,
    scopes: &folder_scope::ScopeIndex,
    lies_in: &[(&LibraryFolder, String)],
    role: Role,
    source_ready: bool,
    laid: Option<&BTreeMap<String, String>>,
) -> Hidden {
    let mut named: BTreeSet<&String> =
        lib.skills.keys().chain(lib.audience.skills.keys()).chain(lies_in.iter().flat_map(|(f, _)| f.skills.keys())).collect();
    let fold = |name: &str| ident(Path::new(name));
    if let Some(laid) = laid {
        let known: BTreeSet<String> = named.iter().map(|name| fold(name)).collect();
        named.extend(laid.iter().filter(|(same, _)| !known.contains(*same)).map(|(_, name)| name));
    }
    let mut out = Hidden { kept: BTreeSet::new(), left: BTreeSet::new(), by_audience: Vec::new(), receipt: Vec::new() };
    let account_skills = Path::new(&a.path).join("skills");
    for name in named {
        let audience = skill_audience(lib, name);
        let not_for_it = !audience.takes(role);
        if !not_for_it && gets_in(scopes, lib, lies_in.iter().map(|(f, _)| *f), name, a) {
            continue;
        }
        let by_folder = lies_in.iter().any(|(f, _)| f.skills.contains_key(name));
        let mut copies = Vec::new();
        // A folder's copy left out of a Claude Code plugin counts as kept too.
        let mut withheld = false;
        // With no ledger to say whose it is, a copy of the name counts.
        let there = match laid {
            Some(laid) if source_ready => account_copy_for(lib, name, a) || laid.contains_key(&fold(name)),
            None if source_ready && account_copy_for(lib, name, a) => true,
            _ => check_skill_name(name).is_ok() && account_skills.join(name).join(SKILL_FILE).is_file(),
        };
        if there {
            copies.push(match a.provider {
                Provider::Claude => name.clone(),
                Provider::Codex => skill_path(&account_skills, name),
            });
        }
        for (_, slug) in lies_in.iter().filter(|(f, _)| source_ready && folder_copy_for(scopes, lib, f, name, a)) {
            match a.provider {
                Provider::Claude => withheld = true,
                Provider::Codex => copies.push(skill_path(&codex_plugin_dir(a, slug).join("skills"), name)),
            }
        }
        if copies.is_empty() && !withheld {
            continue;
        }
        if not_for_it {
            out.by_audience.push(kept_note("skill", name, audience));
        }
        let unchecked = lies_in.iter().any(|(f, _)| f.skills.contains_key(name) && !scopes.gives(f));
        let why = if not_for_it {
            "The skill’s audience excludes this role."
        } else if unchecked {
            "Luna could not check the folder in time, so its rule only keeps skills out."
        } else if by_folder {
            "The folder’s scope excludes this account."
        } else {
            "This account no longer gets it."
        };
        out.receipt.push(receipt(luna_window::dto::LibraryReceiptKind::HiddenSkill, name.clone(), Some(why.into())));
        let of = if not_for_it || by_folder { &mut out.kept } else { &mut out.left };
        of.extend(copies);
    }
    out
}

/// The path of the `SKILL.md` of the skill `name` in `skills`, which is how
/// Codex's `skills.config` names a skill by where it is (0.169.0): the file,
/// not its folder. Slashes on Windows too, which Codex matches as it does
/// backslashes and which a `-c` value takes without escapes.
fn skill_path(skills: &Path, name: &str) -> String {
    let path = skills.join(name).join(SKILL_FILE).to_string_lossy().into_owned();
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a chat of the person's started there gets: these tests are of
    /// folders, the same for every role where no audience is set.
    fn folder_args(dirs: &Dirs, lib: &LibrarySettings, a: &AccountInfo, folder: &str) -> SessionSkills {
        super::folder_args(dirs, lib, a, folder, Role::Chat)
    }

    #[test]
    fn another_folders_failure_does_not_keep_an_excluded_codex_copy_visible() {
        let f = Fixture::new("unrelated-folder-failure");
        for name in ["review", "notes"] {
            f.skill(name, "v1");
        }
        let (app, listed) = repo_folder(&f, "app", &["review", "notes"]);
        let mut lib = LibrarySettings { folders: vec![listed], ..Default::default() };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        let old = codex_plugin_dir(&f.accounts[1], "app").join("skills/review/SKILL.md");
        assert!(old.is_file());
        lib.folders[0].skills.insert("review".into(), Vec::new());
        lib.folders.push(LibraryFolder {
            path: f.base.join("unavailable").to_string_lossy().into_owned(),
            skills: given(&["review"]),
            ..Default::default()
        });
        let args = folder_args(&f.dirs, &lib, &f.accounts[1], &app.to_string_lossy()).args;
        assert!(args.contains(&"plugins.app@rm-luna.enabled=true".into()));
        assert!(args.iter().any(|arg| arg.contains(&old.to_string_lossy().replace('\\', "/")) && arg.contains("enabled=false")));
        let pass = f.run(&lib, &mut ledger, true);
        assert!(pass.places.iter().any(|p| p.status == Status::Failed));
        assert!(!old.exists());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn guest_folder_retargeted_outside_projects_no_longer_applies() {
        let f = Fixture::new("guest-folder-repointed");
        f.skill("review", "v1");
        let projects = f.base.join("projects");
        let repo = projects.join("site");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let (outside, _) = repo_folder(&f, "outside", &[]);
        let alias = projects.join("alias");
        link_dir(&alias, &repo);
        let lib = LibrarySettings {
            folders: vec![LibraryFolder { path: alias.to_string_lossy().into_owned(), skills: given(&["review"]), ..Default::default() }],
            ..Default::default()
        };
        let launch = |work: &Path| {
            folder_args_for_projects(&f.dirs, &lib, &f.accounts[0], &work.to_string_lossy(), Role::Chat, Some(projects.clone()))
        };
        assert_eq!(launch(&repo).plugins.len(), 1);
        unlink_dir(&alias);
        link_dir(&alias, &outside);
        assert!(launch(&outside).plugins.is_empty());
        unlink_dir(&alias);
    }

    /// `repo` gives notes, keeps review, which its accounts have as a whole,
    /// from its sessions; `repo/web` inside it gives tidy and keeps notes.
    fn nested_rules(f: &Fixture) -> (PathBuf, PathBuf, LibrarySettings) {
        for name in ["notes", "review", "tidy"] {
            f.skill(name, "v1");
        }
        let (repo, mut outer) = repo_folder(f, "repo", &["notes"]);
        outer.skills.insert("review".into(), Vec::new());
        let web = repo.join("web");
        std::fs::create_dir_all(web.join("src")).unwrap();
        let mut inner = LibraryFolder { path: web.to_string_lossy().into_owned(), skills: given(&["tidy"]), ..Default::default() };
        inner.skills.insert("notes".into(), Vec::new());
        let lib = LibrarySettings { skills: skills(&["review"]), folders: vec![outer, inner], ..Default::default() };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        (repo, web, lib)
    }

    fn given_plugins(skills: &SessionSkills) -> Vec<(&str, Vec<&str>)> {
        skills.plugins.iter().map(|p| (p.slug.as_str(), p.skills.keys().map(String::as_str).collect())).collect()
    }

    fn hides(args: &[String], file: &Path) -> bool {
        let file = format!("path=\"{}\",enabled=false", file.to_string_lossy().replace('\\', "/"));
        args.iter().any(|arg| arg.starts_with("skills.config=") && arg.contains(&file))
    }

    #[test]
    fn a_late_session_folder_keeps_its_exclusions_and_is_given_nothing() {
        let f = Fixture::new("late-session-folder");
        let (repo, _, lib) = nested_rules(&f);
        let work = repo.join("src");
        std::fs::create_dir_all(&work).unwrap();
        let launch = |i: usize| folder_args(&f.dirs, &lib, &f.accounts[i], &work.to_string_lossy());
        let review = f.account(1).join("skills/review/SKILL.md");
        assert!(review.is_file());

        let held = folder_scope::hold::path(&work);
        let claude = launch(0);
        assert_eq!(claude.hidden, ["review"]);
        assert!(claude.plugins.is_empty(), "{:?}", given_plugins(&claude));
        assert!(claude.receipt.iter().any(|r| r.name == "review" && r.reason.as_ref().is_some_and(|why| why.contains("could not check"))));
        let codex = launch(1).args;
        assert!(hides(&codex, &review), "{codex:?}");
        assert!(codex.contains(&"plugins.repo@rm-luna.enabled=false".into()), "{codex:?}");

        // Slower than the wait for the listed folders, yet within its own.
        std::thread::scope(|threads| {
            threads.spawn(move || {
                std::thread::sleep(folder_scope::FOLDER_SCAN_TIME + std::time::Duration::from_millis(200));
                drop(held);
            });
            let claude = launch(0);
            assert_eq!((claude.hidden.clone(), given_plugins(&claude)), (vec!["review".to_string()], vec![("repo", vec!["notes"])]));
        });
        let codex = launch(1).args;
        assert!(hides(&codex, &review) && codex.contains(&"plugins.repo@rm-luna.enabled=true".into()), "{codex:?}");
    }

    #[test]
    fn a_late_inner_folder_keeps_its_exclusions_and_gives_nothing() {
        let f = Fixture::new("late-inner-folder");
        let (_, web, lib) = nested_rules(&f);
        let work = web.join("src").to_string_lossy().into_owned();
        let launch = |i: usize| folder_args(&f.dirs, &lib, &f.accounts[i], &work);
        let notes = codex_plugin_dir(&f.accounts[1], "repo").join("skills/notes/SKILL.md");
        assert!(notes.is_file());
        assert_eq!(given_plugins(&launch(0)), [("web", vec!["tidy"])]);

        let _held = folder_scope::hold::path(&web);
        let claude = launch(0);
        assert_eq!(claude.hidden, ["review"], "the outer folder's own rule holds as ever");
        assert!(claude.plugins.is_empty(), "{:?}", given_plugins(&claude));
        let codex = launch(1).args;
        assert!(hides(&codex, &notes), "{codex:?}");
        for plugin in ["repo", "web"] {
            assert!(codex.contains(&format!("plugins.{plugin}@rm-luna.enabled=false")), "{codex:?}");
        }
    }

    #[test]
    fn a_late_folder_keeps_the_copy_that_waits_for_it() {
        let f = Fixture::new("late-folder-copy");
        let (repo, _, lib) = nested_rules(&f);
        let copy = codex_plugin_dir(&f.accounts[1], "repo").join("skills/notes");
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        let _held = folder_scope::hold::path(&repo);
        let pass = f.run(&lib, &mut ledger, true);
        let place = pass.places.iter().find(|p| Path::new(&p.dest) == copy).unwrap();
        assert!(place.problem.as_ref().is_some_and(|p| p.contains("could not be checked")), "{:?}", place.problem);
        assert!(copy.join("SKILL.md").is_file());
    }

    #[test]
    fn a_late_guest_projects_folder_keeps_exclusions_and_gives_nothing() {
        let f = Fixture::new("late-guest-projects");
        let (repo, _, lib) = nested_rules(&f);
        let launch = || folder_args_for_projects(&f.dirs, &lib, &f.accounts[0], &repo.to_string_lossy(), Role::Chat, Some(f.base.clone()));
        assert_eq!(given_plugins(&launch()), [("repo", vec!["notes"])]);
        let _held = folder_scope::hold::path(&f.base);
        let late = launch();
        assert_eq!(late.hidden, ["review"]);
        assert!(late.plugins.is_empty());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn arbitrary_linked_worktree_under_an_alias_uses_the_projects_inner_rule() {
        let f = Fixture::new("custom-worktree");
        f.skill("review", "v1");
        let (repo, mut listed) = repo_folder(&f, "project", &["review"]);
        let wt = f.base.join("my-checkout");
        let alias = f.base.join("checkout-alias");
        let marker = wt.join(".git");
        let admin = repo.join(".git/worktrees/custom-name");
        write_file(&marker, format!("gitdir: {}\n", admin.display()).as_bytes()).unwrap();
        write_file(&admin.join("gitdir"), format!("{}\n", alias.join(".git").display()).as_bytes()).unwrap();
        write_file(&admin.join("commondir"), b"../..\n").unwrap();
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        link_dir(&alias, &wt);
        listed.slug = "main-project".into();
        let nested = LibraryFolder {
            path: repo.join("src").to_string_lossy().into_owned(),
            skills: BTreeMap::from([("review".into(), vec![])]),
            ..Default::default()
        };
        let lib = LibrarySettings { folders: vec![listed, nested], ..Default::default() };
        let launch = |p: &Path| folder_args(&f.dirs, &lib, &f.accounts[0], &p.to_string_lossy());
        assert_eq!(launch(&alias).plugins.len(), 1);
        assert!(launch(&alias.join("src")).plugins.is_empty());
        unlink_dir(&alias);
    }

    #[test]
    fn a_folder_that_is_gone_is_not_made_again() {
        let f = Fixture::new("gone-folder");
        f.skill("review", "v1");
        let folder = f.base.join("deleted-repo/skills");
        let lib = LibrarySettings {
            folders: vec![LibraryFolder { path: folder.to_string_lossy().into_owned(), skills: given(&["review"]), ..Default::default() }],
            ..Default::default()
        };
        let p = f.run(&lib, &mut Ledger::default(), true);
        assert!(p.places.iter().all(|p| p.status == Status::Failed));
        assert!(!f.base.join("deleted-repo").exists());
        assert!(!f.dirs.folders().exists(), "nothing waits for a folder that is not there");
    }

    /// These skills, each to every account's sessions in a folder.
    fn given(names: &[&str]) -> BTreeMap<String, Reach> {
        skills(names)
    }

    /// A repository at `<base>/<name>`, and a folder of the library on it
    /// giving these skills to every account's sessions there.
    fn repo_folder(f: &Fixture, name: &str, skills: &[&str]) -> (PathBuf, LibraryFolder) {
        let repo = f.base.join(name);
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        (repo.clone(), LibraryFolder { path: repo.to_string_lossy().into_owned(), skills: given(skills), ..Default::default() })
    }

    /// The registration Git writes for a worktree in the Codex account.
    fn codex_worktree(f: &Fixture, repo: &Path) -> PathBuf {
        let wt = f.account(1).join("worktrees/0a1b/repo");
        let marker = wt.join(".git");
        let gitdir = repo.join(".git/worktrees/repo");
        write_file(&marker, format!("gitdir: {}\n", gitdir.display()).as_bytes()).unwrap();
        write_file(&gitdir.join("commondir"), b"../..\n").unwrap();
        write_file(&gitdir.join("gitdir"), format!("{}\n", marker.display()).as_bytes()).unwrap();
        wt
    }

    #[test]
    fn a_folders_skills_wait_for_its_sessions_and_never_go_into_it() {
        let f = Fixture::new("folder-or");
        f.skill("review", "v1");
        let (repo, folder) = repo_folder(&f, "shop-app", &["review"]);
        // Meant for claude/work as a whole, and for every account in the folder.
        let lib = LibrarySettings {
            skills: BTreeMap::from([("review".into(), reach(&["claude/work"]))]),
            folders: vec![folder],
            ..Default::default()
        };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        assert!(f.account(0).join("skills/review/SKILL.md").is_file());
        assert!(!f.dirs.folders().exists(), "Claude Code's are a plugin made for each session");
        let plugin = f.account(1).join("plugins/cache/rm-luna/shop-app/local");
        assert!(plugin.join("skills/review/SKILL.md").is_file());
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(plugin.join(".codex-plugin/plugin.json")).unwrap()).unwrap();
        assert_eq!(manifest["name"], "shop-app");
        assert_eq!(manifest["skills"], "./skills/");
        assert!(!repo.join("review").exists() && !repo.join(".claude").exists(), "nothing goes into the folder");

        // Its accounts only in the folder: none as a whole.
        let mut lib = lib;
        lib.skills.clear();
        lib.folders[0].skills = BTreeMap::from([("review".into(), reach(&["claude/work"]))]);
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        assert!(!f.account(0).join("skills/review").exists());
        assert!(!f.account(1).join("plugins/cache/rm-luna").exists(), "a plugin with nothing in it goes, manifest and all");
    }

    #[test]
    fn copies_once_laid_into_a_folder_go_as_ever() {
        let f = Fixture::new("folder-old");
        f.skill("review", "v1");
        let (repo, folder) = repo_folder(&f, "repo", &["review"]);
        // Where a folder's skill went before: `<folder>/<name>`, noted as Luna's.
        let old = repo.join("review");
        let files = read_dir_files(&f.dirs.skills().join("review")).unwrap();
        write_at(&old, false, &files).unwrap();
        let mut ledger = Ledger::default();
        ledger.written.insert(old.to_string_lossy().into_owned(), hashes(&files));
        f.run(&LibrarySettings { folders: vec![folder], ..Default::default() }, &mut ledger, true);
        assert!(!old.exists());
        assert!(!f.dirs.folders().exists(), "nor does one wait for its sessions in Luna's folder");
    }

    /// A session of Claude Code is given its folder's skills as a plugin made
    /// for it (session_plugin.rs), so no copy waits for it anywhere.
    #[test]
    fn a_claude_sessions_folder_skills_are_a_plugin_and_no_copy_waits_for_it() {
        let f = Fixture::new("folder-plugin");
        f.skill("review", "v1");
        f.skill("notes", "v1");
        // The repository has a review of its own, and so has the account: a
        // plugin's skills are namespaced, so neither name is taken.
        let (repo, folder) = repo_folder(&f, "repo", &["review", "notes"]);
        write_file(&repo.join(".claude/skills/review/SKILL.md"), b"---\nname: review\ndescription: The repo's.\n---\n").unwrap();
        let on = LibrarySettings { folders: vec![folder], ..Default::default() };
        let p = f.run(&on, &mut Ledger::default(), true);
        assert!(p.places.iter().all(|x| !x.dest.contains("library-folders")), "{:?}", p.places);
        assert!(!f.dirs.folders().exists());

        let repo_s = repo.to_string_lossy().into_owned();
        let work = folder_args(&f.dirs, &on, &f.accounts[0], &repo_s);
        assert!(work.args.is_empty() && work.hidden.is_empty());
        let given: Vec<(&str, Vec<&str>)> =
            work.plugins.iter().map(|p| (p.slug.as_str(), p.skills.keys().map(String::as_str).collect())).collect();
        assert_eq!(given, [("repo", vec!["notes", "review"])]);
        assert!(work.plugins[0].skills["review"].contains_key(SKILL_FILE));
        // A folder that is not the folder's: nothing.
        let elsewhere = f.base.join("elsewhere").to_string_lossy().into_owned();
        assert_eq!(folder_args(&f.dirs, &on, &f.accounts[0], &elsewhere), SessionSkills::default());
        // A skill gone from the library is not given.
        std::fs::remove_dir_all(f.dirs.skills().join("notes")).unwrap();
        let work = folder_args(&f.dirs, &on, &f.accounts[0], &repo_s);
        assert_eq!(work.plugins[0].skills.keys().map(String::as_str).collect::<Vec<_>>(), ["review"]);
    }

    /// What an earlier Luna left in `library-folders` for Claude Code's
    /// sessions goes, whichever account it was for: its copies, noted as
    /// Luna's, are taken out (one changed since to the backups first), and
    /// the folders they leave empty go. What Luna did not write there stays,
    /// and Codex's copies, in its account's plugin cache, stay as they are.
    #[test]
    fn copies_an_earlier_luna_left_for_claude_sessions_go() {
        let f = Fixture::new("folder-leftovers");
        f.skill("review", "v1");
        let (_, folder) = repo_folder(&f, "repo", &["review"]);
        let lib = LibrarySettings { folders: vec![folder], ..Default::default() };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        let codex = codex_plugin_dir(&f.accounts[1], "repo").join("skills").join("review");
        let codex_note = ledger.written.get(&*codex.to_string_lossy()).cloned().expect("Codex's copy, noted");

        // 0.20's layout: `<slug>/<account>/.claude/skills/<name>`, for a
        // listed account and for one no longer there.
        let files = read_dir_files(&f.dirs.skills().join("review")).unwrap();
        let copy = |account: &str, name: &str| f.dirs.folders().join("repo").join(account).join(".claude/skills").join(name);
        let (work, changed, gone) = (copy("work", "review"), copy("home", "luna-review"), copy("gone", "review"));
        for at in [&work, &changed, &gone] {
            write_at(at, false, &files).unwrap();
            ledger.written.insert(at.to_string_lossy().into_owned(), hashes(&files));
        }
        std::fs::write(changed.join(SKILL_FILE), "changed there").unwrap();
        let theirs = copy("home", "theirs").join(SKILL_FILE);
        write_file(&theirs, b"not Luna's").unwrap();
        std::fs::create_dir_all(f.dirs.folders().join("old-folder/work/.claude/skills")).unwrap();

        let p = f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        prune_folder_dirs(&f.dirs);
        assert!(!work.exists() && !changed.exists() && !gone.exists(), "Luna's copies are taken out");
        let mut removed = p.removed.clone();
        removed.sort();
        let mut want: Vec<String> = [&work, &changed, &gone].iter().map(|p| p.to_string_lossy().into_owned()).collect();
        want.sort();
        assert_eq!(removed, want, "and said as taken out");
        assert!(backed_up(&f.dirs).iter().any(|b| b == "changed there"), "the changed one is in the backups");
        assert!(!ledger.written.keys().any(|k| k.contains("library-folders")), "no note of them stays");
        assert_eq!(std::fs::read(&theirs).unwrap(), b"not Luna's", "someone else's file stays");
        assert!(!f.dirs.folders().join("repo/work").exists() && !f.dirs.folders().join("repo/gone").exists());
        assert!(!f.dirs.folders().join("old-folder").exists(), "empty folders go, listed or not");
        assert!(codex.join(SKILL_FILE).is_file(), "Codex's copy stays");
        assert_eq!(ledger.written.get(&*codex.to_string_lossy()), Some(&codex_note));
        assert_eq!(Fixture::status(&p, &codex), Status::Current);

        // Once nothing is left, `library-folders` itself goes.
        std::fs::remove_dir_all(theirs.parent().unwrap()).unwrap();
        prune_folder_dirs(&f.dirs);
        assert!(!f.dirs.folders().exists());
    }

    /// Only the folders of the copies' layout go: an empty folder of someone
    /// else's beside them under a listed folder's slug, or one standing for
    /// an accounts folder put in `library-folders`, stays, and so do the
    /// folders around it.
    #[test]
    fn only_the_copies_own_folders_are_pruned() {
        let f = Fixture::new("folder-prune-foreign");
        let (_, folder) = repo_folder(&f, "repo", &[]);
        let lib = LibrarySettings { folders: vec![folder], ..Default::default() };
        let top = f.dirs.folders();
        for dir in ["repo/work/.claude/skills", "repo/foreign", "accounts/anthropic/work", "other/home/.claude/notes"] {
            std::fs::create_dir_all(top.join(dir)).unwrap();
        }
        f.run(&lib, &mut Ledger::default(), true);
        prune_folder_dirs(&f.dirs);
        assert!(!top.join("repo/work").exists(), "the copies' own folders go");
        assert!(top.join("repo/foreign").is_dir(), "someone else's empty folder stays");
        assert!(top.join("accounts/anthropic/work").is_dir(), "and an accounts folder put there");
        assert!(top.join("other/home/.claude/notes").is_dir(), "a `.claude` with no `skills` alone in it stays");
    }

    /// A link at `library-folders` leads out of Luna's data folder: nothing
    /// is pruned through it.
    #[test]
    fn a_linked_library_folders_is_not_pruned_through() {
        let f = Fixture::new("folder-prune-link");
        let elsewhere = f.base.join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("repo/work/.claude/skills")).unwrap();
        std::fs::create_dir_all(&f.dirs.data).unwrap();
        link_dir(&f.dirs.folders(), &elsewhere);
        prune_folder_dirs(&f.dirs);
        assert!(elsewhere.join("repo/work/.claude/skills").is_dir());
        unlink_dir(&f.dirs.folders());
    }

    /// A copy an earlier Luna laid into a folder still listed, but given no
    /// skill any more, goes too: the folder is listed, so its top. One in a
    /// folder no longer listed stays, Luna's note with it.
    #[test]
    fn an_old_copy_in_a_listed_folder_giving_nothing_goes_and_an_unlisted_ones_stays() {
        let f = Fixture::new("folder-old-idle");
        f.skill("review", "v1");
        let (repo, folder) = repo_folder(&f, "repo", &[]);
        let (gone_repo, _) = repo_folder(&f, "unlisted", &[]);
        let files = read_dir_files(&f.dirs.skills().join("review")).unwrap();
        let mut ledger = Ledger::default();
        let (old, stray) = (repo.join("review"), gone_repo.join("review"));
        for at in [&old, &stray] {
            write_at(at, false, &files).unwrap();
            ledger.written.insert(at.to_string_lossy().into_owned(), hashes(&files));
        }
        f.run(&LibrarySettings { folders: vec![folder], ..Default::default() }, &mut ledger, true);
        assert!(!old.exists(), "a listed folder is its top");
        assert!(stray.join(SKILL_FILE).is_file(), "an unlisted one has none: not taken out");
        assert!(ledger.written.contains_key(&*stray.to_string_lossy()), "its note stays");
    }

    #[test]
    fn a_folders_name_is_one_codex_takes_in_a_key() {
        let folders: Vec<LibraryFolder> = ["C:/a/Shop App", "D:/b/shop.app", "E:/c/shop-app", "/"]
            .iter()
            .map(|p| LibraryFolder { path: p.to_string(), ..Default::default() })
            .collect();
        let slugs: Vec<String> = folder_slugs(&folders).into_iter().map(|(_, s)| s).collect();
        assert_eq!(slugs, ["shop-app", "shop-app-2", "shop-app-3", "folder"]);
        assert!(slugs.iter().all(|s| check_name(s).is_ok()));
    }

    /// Kept, a folder's name stays its own as an earlier folder goes; one the
    /// file holds that no folder could have been given is not taken.
    #[test]
    fn a_folder_keeps_its_name_when_an_earlier_one_goes() {
        let mut lib = LibrarySettings {
            folders: ["E:/a/app", "E:/b/app", "E:/c/app"]
                .iter()
                .map(|p| LibraryFolder { path: p.to_string(), ..Default::default() })
                .collect(),
            ..Default::default()
        };
        settle_slugs(&mut lib);
        let slugs = |lib: &LibrarySettings| folder_slugs(&lib.folders).into_iter().map(|(_, s)| s).collect::<Vec<_>>();
        assert_eq!(slugs(&lib), ["app", "app-2", "app-3"], "as they always were, by their order");
        lib.folders.remove(0);
        assert_eq!(slugs(&lib), ["app-2", "app-3"]);
        // A new one takes none listed and none on disk.
        let taken: BTreeSet<String> = lib.folders.iter().map(|f| f.slug.clone()).chain(["app".to_string()]).collect();
        assert_eq!(fresh_slug("E:/d/app", &taken), "app-4");
        lib.folders[0].slug = "../x".into();
        lib.folders[1].slug = "app-2".into();
        assert_eq!(slugs(&lib), ["app", "app-2"], "a bad one is made anew, past the one kept");
    }

    /// A link or junction on the way down from a Codex account's folder to a
    /// plugin's manifest Luna wrote and noted, at the plugin's `.codex-plugin`
    /// or at `plugins/cache` above all of Luna's plugins: the manifest is
    /// neither written through it nor, once the folder's copies are gone,
    /// taken out through it, and its note stays for a later pass.
    #[test]
    fn a_manifest_behind_a_link_is_left_alone() {
        type At = fn(&Path, &Path) -> PathBuf;
        let ways: [(&str, At); 2] =
            [("plugin", |plugin, _| plugin.join(".codex-plugin")), ("cache", |_, account| account.join("plugins").join("cache"))];
        for (tag, at) in ways {
            let f = Fixture::new(&format!("manifest-link-{tag}"));
            f.skill("review", "v1");
            let (_, folder) = repo_folder(&f, "repo", &["review"]);
            let lib = LibrarySettings { folders: vec![folder], ..Default::default() };
            let mut ledger = Ledger::default();
            f.run(&lib, &mut ledger, true);
            codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
            let plugin = codex_plugin_dir(&f.accounts[1], "repo");
            let manifest = plugin.join(".codex-plugin").join("plugin.json");
            assert!(manifest.is_file() && ledger.manifests.contains(&*manifest.to_string_lossy()), "{tag}: noted as Luna's");

            // That folder moved elsewhere, a link in its place, and what it
            // leads to given someone else's manifest.
            let link = at(&plugin, &f.account(1));
            let elsewhere = f.base.join("elsewhere");
            std::fs::rename(&link, &elsewhere).unwrap();
            link_dir(&link, &elsewhere);
            std::fs::write(&manifest, "theirs").unwrap();
            codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
            assert_eq!(std::fs::read_to_string(&manifest).unwrap(), "theirs", "{tag}: not written through the link");

            let none = LibrarySettings::default();
            f.run(&none, &mut ledger, true);
            codex_manifests(&f.dirs, &none, &f.accounts, &mut ledger);
            assert_eq!(std::fs::read_to_string(&manifest).unwrap(), "theirs", "{tag}: nor taken out through it");
            assert!(ledger.manifests.contains(&*manifest.to_string_lossy()), "{tag}: still noted, for a later pass");
            unlink_dir(&link);
        }
    }

    #[test]
    fn a_session_in_a_folder_or_a_worktree_of_it_is_given_its_skills() {
        let f = Fixture::new("folder-args");
        f.skill("review", "v1");
        let (repo, folder) = repo_folder(&f, "repo", &["review"]);
        let lib = LibrarySettings { folders: vec![folder], ..Default::default() };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        let repo_s = repo.to_string_lossy().into_owned();

        // In it, in a folder inside it, and in a worktree Claude Code made of
        // it: the same plugin.
        let sub = repo.join("src").to_string_lossy().into_owned();
        let claude_wt = repo.join(".claude/worktrees/x").to_string_lossy().into_owned();
        for at in [&repo_s, &sub, &claude_wt] {
            let given = folder_args(&f.dirs, &lib, &f.accounts[0], at);
            assert!(given.args.is_empty(), "nothing is added: the plugin is passed once it is made");
            assert_eq!(given.plugins.iter().map(|p| p.slug.as_str()).collect::<Vec<_>>(), ["repo"], "{at}");
        }
        let empty = LibrarySettings { folders: vec![LibraryFolder { path: repo_s.clone(), ..Default::default() }], ..Default::default() };
        assert!(folder_args(&f.dirs, &empty, &f.accounts[2], &repo_s).plugins.is_empty(), "a folder giving nothing, no plugin");

        // Codex, in a registered worktree it made of the repository.
        let wt = codex_worktree(&f, &repo);
        let codex = ["-c".to_string(), "plugins.repo@rm-luna.enabled=true".to_string()];
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[1], &repo_s).args, codex);
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[1], &wt.to_string_lossy()).args, codex);
        // And in a submodule of that worktree, whose own .git leads elsewhere.
        let sub = wt.join("sub");
        write_file(&sub.join(".git"), format!("gitdir: {}\n", repo.join(".git/worktrees/repo/modules/sub").display()).as_bytes()).unwrap();
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[1], &sub.to_string_lossy()).args, codex);
        #[cfg(windows)]
        if let Some(short) = crate::checkout::short_alias(&f.base) {
            let short = short.join(repo.file_name().unwrap());
            let mut alternate = lib.clone();
            alternate.folders[0].path = short.to_string_lossy().into_owned();
            assert_eq!(folder_args(&f.dirs, &alternate, &f.accounts[1], &repo_s).args, codex);
            assert_eq!(folder_args(&f.dirs, &alternate, &f.accounts[1], &wt.to_string_lossy()).args, codex);
        }
        #[cfg(any(unix, windows))]
        {
            let alias = f.base.join("repo-parent-alias");
            link_dir(&alias, repo.parent().unwrap());
            let mut aliased = lib.clone();
            aliased.folders[0].path = alias.join(repo.file_name().unwrap()).to_string_lossy().into_owned();
            assert_eq!(folder_args(&f.dirs, &aliased, &f.accounts[1], &wt.join("src").to_string_lossy()).args, codex);
            unlink_dir(&alias);
        }
        f.run(&empty, &mut ledger, true);
        codex_manifests(&f.dirs, &empty, &f.accounts, &mut ledger);
        assert!(folder_args(&f.dirs, &empty, &f.accounts[1], &repo_s).args.is_empty(), "no plugin, nothing to turn on");

        let elsewhere = f.base.join("elsewhere").to_string_lossy().into_owned();
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[0], &elsewhere), SessionSkills::default());
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[1], &elsewhere), SessionSkills::default());
    }

    /// Only a manifest the ledger says Luna wrote is taken out: a plugin
    /// someone else put in Luna's marketplace folder, with no `skills/`,
    /// keeps its own; Luna's goes once its folder's copies have.
    #[test]
    fn only_a_manifest_luna_wrote_is_taken_out() {
        let f = Fixture::new("manifest-theirs");
        f.skill("review", "v1");
        let (_, folder) = repo_folder(&f, "repo", &["review"]);
        let lib = LibrarySettings { folders: vec![folder], ..Default::default() };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        let theirs = codex_plugin_dir(&f.accounts[1], "theirs").join(".codex-plugin").join("plugin.json");
        write_file(&theirs, b"{}").unwrap();
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        let ours = codex_plugin_dir(&f.accounts[1], "repo").join(".codex-plugin").join("plugin.json");
        assert!(ours.is_file() && ledger.manifests.contains(&*ours.to_string_lossy()));
        assert!(theirs.is_file());

        let none = LibrarySettings::default();
        f.run(&none, &mut ledger, true);
        codex_manifests(&f.dirs, &none, &f.accounts, &mut ledger);
        assert!(!ours.exists(), "Luna's, taken out");
        assert!(ledger.manifests.is_empty());
        assert_eq!(std::fs::read(&theirs).unwrap(), b"{}", "someone else's stays");
    }

    #[test]
    fn replaced_manifest_is_backed_up_and_kept() {
        let f = Fixture::new("manifest-replaced");
        f.skill("review", "v1");
        let (_, folder) = repo_folder(&f, "repo", &["review"]);
        let lib = LibrarySettings { folders: vec![folder], ..Default::default() };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        let manifest = codex_plugin_dir(&f.accounts[1], "repo").join(".codex-plugin/plugin.json");
        std::fs::write(&manifest, b"person's replacement").unwrap();
        let none = LibrarySettings::default();
        f.run(&none, &mut ledger, true);
        assert!(codex_manifests(&f.dirs, &none, &f.accounts, &mut ledger).is_empty());
        assert_eq!(std::fs::read(&manifest).unwrap(), b"person's replacement");
        assert!(ledger.manifests.is_empty());
        assert!(std::fs::read_dir(f.dirs.backups()).unwrap().next().is_some());
        assert!(codex_manifests(&f.dirs, &none, &f.accounts, &mut ledger).is_empty());
    }

    #[test]
    fn a_folder_keeps_a_skill_from_its_sessions_and_one_inside_it_takes_it_back() {
        let f = Fixture::new("folder-off");
        f.skill("review", "v1");
        f.skill("notes", "v1");
        // `work` gives notes and keeps review; `work/repo` inside it keeps notes.
        let outer = f.base.join("work");
        std::fs::create_dir_all(&outer).unwrap();
        let outer_folder = LibraryFolder {
            path: outer.to_string_lossy().into_owned(),
            skills: BTreeMap::from([("notes".into(), all()), ("review".into(), Vec::new())]),
            ..Default::default()
        };
        let (repo, mut inner) = repo_folder(&f, "work/repo", &[]);
        inner.skills.insert("notes".into(), Vec::new());
        let lib = LibrarySettings {
            skills: BTreeMap::from([("review".into(), all()), ("notes".into(), reach(&["claude/work"]))]),
            folders: vec![outer_folder, inner],
            ..Default::default()
        };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        assert!(f.account(0).join("skills/review/SKILL.md").is_file(), "the account's copy stays where it is");
        assert!(!f.dirs.folders().join("work").exists(), "Claude Code's folder skills are a plugin made for each session");

        // In the outer folder: review hidden, its copy the account's own.
        let other = outer.join("other").to_string_lossy().into_owned();
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[0], &other).hidden, ["review"]);
        // Codex hides each copy by the path of its SKILL.md.
        let md = |dir: PathBuf, name: &str| dir.join(name).join("SKILL.md").to_string_lossy().replace('\\', "/");
        let review = md(f.account(1).join("skills"), "review");
        let notes = md(codex_plugin_dir(&f.accounts[1], "work").join("skills"), "notes");
        let codex = folder_args(&f.dirs, &lib, &f.accounts[1], &other).args;
        assert_eq!(
            codex,
            ["-c", "plugins.work@rm-luna.enabled=true", "-c", &format!("skills.config=[{{path=\"{review}\",enabled=false}}]")]
        );

        // In the repository: notes too. Claude Code's account copy by its name,
        // the outer folder's copy never made for the plugin; Codex's by path,
        // the account's own and the outer folder's plugin's.
        let repo_s = repo.to_string_lossy().into_owned();
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[2], &repo_s).hidden, ["review"]);
        assert!(folder_args(&f.dirs, &lib, &f.accounts[2], &repo_s).plugins.is_empty(), "the outer folder's notes are kept from it");
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[0], &repo_s).hidden, ["notes", "review"]);
        let codex = folder_args(&f.dirs, &lib, &f.accounts[1], &repo_s).args;
        let mut both = [notes, review];
        both.sort();
        let entries: Vec<String> = both.iter().map(|p| format!("{{path=\"{p}\",enabled=false}}")).collect();
        assert_eq!(codex.last().map(String::as_str), Some(format!("skills.config=[{}]", entries.join(",")).as_str()));

        // Ticked in the repository again, the closer folder decides.
        let mut lib = lib;
        lib.folders[1] = LibraryFolder { skills: given(&["review", "notes"]), ..lib.folders[1].clone() };
        f.run(&lib, &mut ledger, true);
        assert!(folder_args(&f.dirs, &lib, &f.accounts[2], &repo_s).hidden.is_empty());
        let elsewhere = f.base.join("elsewhere").to_string_lossy().into_owned();
        use luna_window::dto::LibraryReceiptKind;
        let receipt = ["notes", "review"].into_iter().map(|name| receipt(LibraryReceiptKind::Skill, name.into(), None)).collect();
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[0], &elsewhere), SessionSkills { receipt, ..Default::default() });
    }

    #[test]
    fn a_folder_says_what_its_sessions_get_of_a_skill_it_names_not() {
        let f = Fixture::new("folder-inherited");
        let outer = f.base.join("work").to_string_lossy().into_owned();
        let inner = f.base.join("work").join("repo").to_string_lossy().into_owned();
        let lib = LibrarySettings {
            skills: BTreeMap::from([("review".into(), all()), ("notes".into(), reach(&["claude/work"]))]),
            folders: vec![
                LibraryFolder { path: outer.clone(), skills: BTreeMap::from([("review".into(), reach(&["codex"]))]), ..Default::default() },
                LibraryFolder { path: inner.clone(), ..Default::default() },
            ],
            ..Default::default()
        };
        let (o, i) = (&lib.folders[0], &lib.folders[1]);
        assert_eq!(
            inherited(&lib, &f.accounts, o, "review"),
            ["claude/work", "codex/home", "claude/home"],
            "every account has it as a whole"
        );
        assert_eq!(inherited(&lib, &f.accounts, i, "review"), ["codex/home"], "the folder it lies in gives it to Codex alone");
        assert_eq!(inherited(&lib, &f.accounts, o, "notes"), ["claude/work"]);
        assert!(inherited(&lib, &f.accounts, o, "tidy").is_empty(), "meant for none, given nowhere");
    }

    /// One account everywhere, another only in one folder, and none of them
    /// in another: what a reach of the folder's own says, account by account.
    #[test]
    fn a_folder_gives_a_skill_to_some_accounts_and_keeps_it_from_others() {
        let f = Fixture::new("folder-reach");
        f.skill("review", "v1");
        let (app, mut app_folder) = repo_folder(&f, "app", &[]);
        let (web, mut web_folder) = repo_folder(&f, "web", &[]);
        // claude/work everywhere; claude/home and codex too, in app; in web,
        // Codex alone.
        app_folder.skills.insert("review".into(), reach(&["claude", "codex"]));
        web_folder.skills.insert("review".into(), reach(&["codex"]));
        let lib = LibrarySettings {
            skills: BTreeMap::from([("review".into(), reach(&["claude/work"]))]),
            folders: vec![app_folder, web_folder],
            ..Default::default()
        };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        assert!(f.account(0).join("skills/review/SKILL.md").is_file());
        assert!(!f.account(2).join("skills/review").exists());
        assert!(f.account(1).join("plugins/cache/rm-luna/app/local/skills/review/SKILL.md").is_file());
        assert!(f.account(1).join("plugins/cache/rm-luna/web/local/skills/review/SKILL.md").is_file());

        let (app_s, web_s) = (app.to_string_lossy().into_owned(), web.to_string_lossy().into_owned());
        assert!(folder_args(&f.dirs, &lib, &f.accounts[0], &app_s).hidden.is_empty());
        assert!(folder_args(&f.dirs, &lib, &f.accounts[2], &app_s).hidden.is_empty());
        // Claude Code's folder skills are a plugin made for the session: in
        // app, claude/home's gets it, claude/work's has it as a whole already,
        // in web neither is given it.
        let plugin_slugs = |i: usize, folder: &str| -> Vec<String> {
            folder_args(&f.dirs, &lib, &f.accounts[i], folder).plugins.iter().map(|p| p.slug.clone()).collect()
        };
        assert_eq!(plugin_slugs(2, &app_s), ["app"]);
        assert!(plugin_slugs(0, &app_s).is_empty(), "work has it as a whole");
        assert!(plugin_slugs(0, &web_s).is_empty() && plugin_slugs(2, &web_s).is_empty());
        assert!(!f.dirs.folders().exists(), "no copy waits for a Claude Code session");
        // In web the account that has it as a whole does not get it; Codex does.
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[0], &web_s).hidden, ["review"]);
        assert!(folder_args(&f.dirs, &lib, &f.accounts[2], &web_s).hidden.is_empty(), "nothing of it to hide");
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[1], &web_s).args, ["-c", "plugins.web@rm-luna.enabled=true"]);
    }

    #[test]
    fn a_folder_inside_a_repository_holds_in_its_worktrees_too() {
        let f = Fixture::new("folder-in-worktree");
        f.skill("review", "v1");
        let (repo, _) = repo_folder(&f, "repo", &[]);
        let src = LibraryFolder {
            path: repo.join("src").to_string_lossy().into_owned(),
            skills: BTreeMap::from([("review".into(), Vec::new())]),
            ..Default::default()
        };
        let lib = LibrarySettings { skills: skills(&["review"]), folders: vec![src], ..Default::default() };
        f.run(&lib, &mut Ledger::default(), true);
        // A Codex worktree of it, in the account's own folder.
        let wt = codex_worktree(&f, &repo);
        std::fs::create_dir_all(wt.join("src")).unwrap();
        let review = f.account(1).join("skills/review/SKILL.md").to_string_lossy().replace('\\', "/");
        let hide = ["-c".to_string(), format!("skills.config=[{{path=\"{review}\",enabled=false}}]")];
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[1], &wt.join("src").to_string_lossy()).args, hide);
        assert!(
            folder_args(&f.dirs, &lib, &f.accounts[1], &wt.to_string_lossy()).args.is_empty(),
            "the worktree's root is the repository's"
        );
    }

    /// Where an outer folder and one inside it both give an account a skill,
    /// the outer one's copy serves the sessions of both.
    #[test]
    fn folders_one_inside_another_give_an_account_one_copy() {
        let f = Fixture::new("folder-nested-copy");
        f.skill("review", "v1");
        let (repo, outer) = repo_folder(&f, "repo", &["review"]);
        std::fs::create_dir_all(repo.join("web")).unwrap();
        let inner =
            LibraryFolder { path: repo.join("web").to_string_lossy().into_owned(), skills: given(&["review"]), ..Default::default() };
        let mut lib = LibrarySettings { folders: vec![outer, inner], ..Default::default() };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        assert!(!f.account(1).join("plugins/cache/rm-luna/web").exists());
        let web = repo.join("web").to_string_lossy().into_owned();
        assert_eq!(folder_args(&f.dirs, &lib, &f.accounts[1], &web).args, ["-c", "plugins.repo@rm-luna.enabled=true"]);
        let plugins = |lib: &LibrarySettings| -> Vec<String> {
            folder_args(&f.dirs, lib, &f.accounts[0], &web).plugins.iter().map(|p| p.slug.clone()).collect()
        };
        assert_eq!(plugins(&lib), ["repo"], "Claude Code's plugin of the outer folder holds it");

        // Kept from the account outside, given again inside: the inside's own.
        lib.folders[0].skills.insert("review".into(), reach(&["codex"]));
        assert_eq!(plugins(&lib), ["web"]);
        assert!(folder_args(&f.dirs, &lib, &f.accounts[0], &web).hidden.is_empty());
    }

    /// Eighty skills meant for chats alone are more to hide from a Codex
    /// helper than the command line has room for: as many go in as fit, the
    /// rest are named as still visible, and the argument stays within its
    /// share.
    #[test]
    fn a_long_hide_list_is_cut_for_the_chat_and_whole_for_the_helper() {
        let f = Fixture::new("hide-budget");
        let names: Vec<String> = (0..80).map(|i| format!("a-skill-with-a-longish-name-{i:02}")).collect();
        let elsewhere = f.base.join("elsewhere").to_string_lossy().into_owned();
        let lib = LibrarySettings {
            skills: names.iter().map(|n| (n.clone(), all())).collect(),
            folders: vec![LibraryFolder {
                path: elsewhere.clone(),
                skills: names.iter().map(|n| (n.clone(), Vec::new())).collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let a = &f.accounts[1];
        let chat = folder_args(&f.dirs, &lib, a, &elsewhere);
        let value = &chat.args[1];
        assert!(command_line_units(value) <= CODEX_HIDE_MAX, "{} units", command_line_units(value));
        assert!(!chat.unhidden.is_empty(), "all eighty cannot fit");
        assert_eq!(value.matches("{path=").count() + chat.unhidden.len(), 80);
        let applied = audience_applied(&chat);
        let said = applied.iter().find(|i| i.key == "library.hidden-trimmed").expect("said");
        assert!(said.value.starts_with(&format!("{} stay visible", chat.unhidden.len())), "{}", said.value);
        for role in [Role::Lead, Role::Helper] {
            let warning = format!(
                "library.hidden-trimmed: {} of {} skills to hide from a Codex session ({role:?})",
                chat.unhidden.len(),
                names.len()
            );
            let warning_count = || std::fs::read_to_string(crate::log::path()).unwrap_or_default().matches(&warning).count();
            let before = warning_count();
            let helper = super::folder_args(&f.dirs, &lib, a, &elsewhere, role);
            assert!(warning_count() > before, "the capped argv is logged");
            assert_eq!(helper.args, chat.args, "the same capped argv fallback");
            assert!(audience_applied(&helper).iter().all(|i| i.key != "library.hidden-trimmed"));
            assert_eq!(helper.hidden.len(), names.len());
        }
        // A short list is whole.
        let few = LibrarySettings { skills: names.iter().take(3).map(|n| (n.clone(), all())).collect(), ..lib.clone() };
        let chat = folder_args(&f.dirs, &few, a, &elsewhere);
        assert!(chat.unhidden.is_empty() && chat.args[1].matches("{path=").count() == 3);
    }

    fn laid_out(f: &Fixture, lib: &LibrarySettings) -> Overview {
        std::fs::create_dir_all(&f.dirs.data).unwrap();
        overview_for(&f.dirs, lib.clone(), f.accounts.clone(), true, None).unwrap()
    }

    /// Which of `names` a session of the role in `folder` has hidden, Claude
    /// Code's and then Codex's.
    fn hidden_from(f: &Fixture, lib: &LibrarySettings, folder: &Path, role: Role, names: &[&str]) -> [Vec<String>; 2] {
        let of = |i: usize| super::folder_args(&f.dirs, lib, &f.accounts[i], &folder.to_string_lossy(), role);
        let (claude, codex) = (of(0), of(1));
        let there = |name: &&&str| hides(&codex.args, &f.account(1).join("skills").join(name).join(SKILL_FILE));
        [claude.hidden, names.iter().filter(there).map(|name| name.to_string()).collect()]
    }

    /// Whatever the pass waits for, a copy of Luna's that is still in the
    /// account is hidden from each session the settings do not give it to.
    #[test]
    fn a_copy_that_waits_to_be_taken_out_is_hidden_from_whom_it_is_not_for() {
        let f = Fixture::new("hide-waiting");
        let names = ["deploy", "notes"];
        names.iter().for_each(|name| f.skill(name, "v1"));
        let elsewhere = f.base.join("elsewhere");
        let mut lib = LibrarySettings { skills: skills(&names), ..Default::default() };
        lib.audience.skills.insert("deploy".into(), Audience::CHATS);
        laid_out(&f, &lib);
        let hidden = |lib: &LibrarySettings, role| hidden_from(&f, lib, &elsewhere, role, &names);
        assert_eq!(hidden(&lib, Role::Chat), [vec![], Vec::<String>::new()]);
        assert_eq!(hidden(&lib, Role::Helper), [["deploy"], ["deploy"]]);

        // In fewer accounts, the pass held up: only there.
        let given = lib.skills.clone();
        lib.skills.insert("notes".into(), reach(&["codex"]));
        assert_eq!(hidden(&lib, Role::Chat), [vec!["notes"], vec![]]);
        lib.skills = given;

        // For no account: the last copies wait for the person.
        lib.skills.clear();
        assert!(laid_out(&f, &lib).removal_confirmation.is_some());
        assert!((0..3).all(|i| names.iter().all(|name| f.account(i).join("skills").join(name).join(SKILL_FILE).is_file())));
        for role in Role::ALL {
            assert_eq!(hidden(&lib, role), [names, names], "{role:?}");
        }
        let chat = folder_args(&f.dirs, &lib, &f.accounts[0], &elsewhere.to_string_lossy());
        assert!(chat.receipt.iter().all(|r| r.reason.as_deref() == Some("This account no longer gets it.")), "{:?}", chat.receipt);
        // One of the person's own is not Luna's to hide.
        write_file(&f.account(0).join("skills/mine/SKILL.md"), b"---\nname: mine\ndescription: Mine.\n---\n").unwrap();
        assert_eq!(hidden(&lib, Role::Chat)[0], names);
        // Nor does a library that is not there show them again.
        std::fs::rename(&f.dirs.root, f.base.join("away")).unwrap();
        assert_eq!(hidden(&lib, Role::Chat), [names, names]);
    }

    /// The folder's rule goes on deciding there, for a skill no account is to
    /// have as a whole any more.
    #[test]
    fn a_folders_rule_holds_while_copies_wait_to_be_taken_out() {
        let f = Fixture::new("hide-waiting-folder");
        f.skill("deploy", "v1");
        let (repo, mut folder) = repo_folder(&f, "repo", &[]);
        folder.skills.insert("deploy".into(), Vec::new());
        let mut lib = LibrarySettings { skills: skills(&["deploy"]), folders: vec![folder], ..Default::default() };
        laid_out(&f, &lib);
        let hidden = |lib: &LibrarySettings, folder: &Path| hidden_from(&f, lib, folder, Role::Chat, &["deploy"]);
        assert_eq!(hidden(&lib, &repo), [["deploy"], ["deploy"]]);
        lib.skills.clear();
        assert!(laid_out(&f, &lib).removal_confirmation.is_some());
        for place in [&repo, &f.base] {
            assert_eq!(hidden(&lib, place), [["deploy"], ["deploy"]], "{}", place.display());
        }
        // Given by the folder alone, its sessions have it and no others.
        lib.folders[0].skills = given(&["deploy"]);
        assert_eq!(hidden(&lib, &repo), [vec![], Vec::<String>::new()]);
        assert_eq!(hidden(&lib, &f.base), [["deploy"], ["deploy"]]);
    }

    #[test]
    fn a_copy_that_could_not_be_taken_out_is_hidden() {
        let f = Fixture::new("hide-not-removed");
        let names = ["deploy", "notes"];
        names.iter().for_each(|name| f.skill(name, "v1"));
        let mut lib = LibrarySettings { skills: skills(&names), ..Default::default() };
        laid_out(&f, &lib);
        lib.skills.remove("deploy");
        // Each is saved to just as the pass comes to take it out.
        BEFORE_EACH.with(|h| *h.borrow_mut() = Some(Box::new(|p: &Path| std::fs::write(p, "saved meanwhile").unwrap())));
        let o = laid_out(&f, &lib);
        BEFORE_EACH.with(|h| *h.borrow_mut() = None);
        assert!(o.removal_confirmation.is_none() && !o.not_removed.is_empty(), "{:?}", o.not_removed);
        assert!((0..2).all(|i| f.account(i).join("skills/deploy").join(SKILL_FILE).is_file()));
        assert_eq!(hidden_from(&f, &lib, &f.base, Role::Chat, &names), [["deploy"], ["deploy"]]);
    }

    /// What a rule keeps out goes into Codex's list before the copies that
    /// only wait to be taken out, and a change that would leave it no room is
    /// told from one that would not.
    #[test]
    fn a_full_codex_list_drops_what_waits_first_and_a_change_that_overfills_it_is_seen() {
        let f = Fixture::new("hide-room");
        let many: Vec<String> = (0..60).map(|i| format!("a-skill-with-a-longish-name-{i:02}")).collect();
        many.iter().map(String::as_str).chain(["zeta"]).for_each(|name| f.skill(name, "v1"));
        let of = |names: &[String]| -> BTreeMap<String, Reach> { names.iter().map(|n| (n.clone(), all())).collect() };
        let mut lib = LibrarySettings { skills: of(&many), ..Default::default() };
        lib.skills.insert("zeta".into(), all());
        lib.audience.skills.insert("zeta".into(), Audience::of(&[Role::Helper]));
        laid_out(&f, &lib);
        let zeta = f.account(1).join("skills/zeta").join(SKILL_FILE);
        let codex = &f.accounts[1];
        let chat = |lib: &LibrarySettings| folder_args(&f.dirs, lib, codex, &f.base.to_string_lossy());
        assert!(hides(&chat(&lib).args, &zeta) && chat(&lib).unhidden.is_empty());

        let mut emptied = lib.clone();
        emptied.skills.clear();
        let s = chat(&emptied);
        assert!(hides(&s.args, &zeta) && !s.unhidden.is_empty(), "sixty wait, and the ruled one is in");
        assert!(no_room(&f.dirs, &lib, &emptied, codex).is_none(), "they push out nothing that a rule keeps out");

        let helpers_only = |n: usize| {
            let mut lib = lib.clone();
            lib.audience.skills.extend(many.iter().take(n).map(|name| (name.clone(), Audience::of(&[Role::Helper]))));
            lib
        };
        assert!(no_room(&f.dirs, &lib, &helpers_only(3), codex).is_none());
        let full = helpers_only(60);
        assert!(!hides(&chat(&full).args, &zeta), "it sorts last");
        let why = no_room(&f.dirs, &lib, &full, codex).expect("zeta would show");
        assert_eq!((why.account.as_str(), why.hidden), ("codex/home", 61));
        assert_eq!(why.fits, chat(&full).args[1].matches("{path=").count());
        assert!(no_room(&f.dirs, &full, &full, codex).is_none(), "what shows already is no news");
        // The same by a folder's rule, for the sessions there alone.
        let (_, mut folder) = repo_folder(&f, "repo", &[]);
        folder.skills = many.iter().take(40).map(|name| (name.clone(), Vec::new())).collect();
        let mut ruled = lib.clone();
        ruled.audience.skills.clear();
        ruled.folders = vec![folder];
        let mut more = ruled.clone();
        more.audience.skills.insert("zeta".into(), Audience::of(&[Role::Helper]));
        assert!(no_room(&f.dirs, &ruled, &more, codex).is_some());
    }
}
