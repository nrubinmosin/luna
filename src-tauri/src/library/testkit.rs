//! The library its tests lay out: a folder of its own with three accounts in it,
//! and the reaches they are given.

use super::*;
use crate::settings::FIRST_INSTRUCTIONS;

/// The temp folder as the disk spells it. A runner's TEMP can be an 8.3 short
/// name (`C:\Users\RUNNER~1\…`), and a session given a folder under it is told
/// of both its spellings (pty/start.rs `added_dir`): a golden written for one
/// would meet the other unredacted. Without Windows' `\\?\` prefix, which
/// canonicalizing adds and no path a CLI reports carries.
fn temp_as_on_disk() -> PathBuf {
    let temp = std::env::temp_dir();
    let Ok(full) = std::fs::canonicalize(&temp) else { return temp };
    let text = full.to_string_lossy().into_owned();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with(r"UNC\") => PathBuf::from(rest),
        _ => full,
    }
}

pub(super) struct Fixture {
    pub(super) base: PathBuf,
    pub(super) dirs: Dirs,
    pub(super) accounts: Vec<AccountInfo>,
}

impl Fixture {
    pub(super) fn new(tag: &str) -> Fixture {
        let base = temp_as_on_disk().join(format!("luna-library-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dirs = Dirs { root: base.join("library"), data: base.join("data"), is_default: false };
        let accounts =
            [(Provider::Claude, "anthropic", "work"), (Provider::Codex, "openai", "home"), (Provider::Claude, "anthropic", "home")]
                .into_iter()
                .map(|(provider, vendor, name)| {
                    let path = base.join("accounts").join(vendor).join(name);
                    std::fs::create_dir_all(&path).unwrap();
                    AccountInfo { provider, name: name.into(), path: path.to_string_lossy().into_owned() }
                })
                .collect();
        std::fs::create_dir_all(&dirs.root).unwrap();
        Fixture { base, dirs, accounts }
    }
    pub(super) fn skill(&self, name: &str, body: &str) {
        let text = format!("---\nname: {name}\ndescription: Does {name}.\n---\n{body}\n");
        write_file(&self.dirs.skills().join(name).join(SKILL_FILE), text.as_bytes()).unwrap();
    }
    pub(super) fn instructions(&self, name: &str, text: &str) {
        write_file(&self.dirs.instructions_file(name), text.as_bytes()).unwrap();
    }
    pub(super) fn account(&self, i: usize) -> PathBuf {
        PathBuf::from(&self.accounts[i].path)
    }
    pub(super) fn read(&self, i: usize, file: &str) -> String {
        std::fs::read_to_string(self.account(i).join(file)).unwrap_or_default()
    }
    pub(super) fn run(&self, lib: &LibrarySettings, ledger: &mut Ledger, act: bool) -> Pass {
        let skills = read_skills(&self.dirs, false);
        let instructions = read_instructions(&self.dirs, false);
        let units = units(&self.dirs, lib, &self.accounts, &skills, &instructions);
        pass(&self.dirs, &self.accounts, &lib.folders, &units, &instructions, ledger, act)
    }
    pub(super) fn status(p: &Pass, dest: &Path) -> Status {
        // By components: a test's `join("a/b")` keeps its slash on Windows.
        p.places.iter().find(|x| Path::new(&x.dest) == dest).map(|x| x.status).expect("a place for it")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// A folder link at `link` to `target`: a symlink on Unix, a junction on
/// Windows (no privilege needed), as a person or a program would plant one.
pub(super) fn link_dir(link: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .is_ok_and(|o| o.status.success()));
}

/// The link itself, never what it leads to.
pub(super) fn unlink_dir(link: &Path) {
    let _ = std::fs::remove_dir(link).or_else(|_| std::fs::remove_file(link));
}

/// Every file under `dir`.
pub(super) fn walk(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.flatten().flat_map(|e| if e.path().is_dir() { walk(&e.path()) } else { vec![e.path()] }).collect()
}

/// What the backups hold, file by file, each backup's `from.txt` aside.
pub(super) fn backed_up(dirs: &Dirs) -> Vec<String> {
    walk(&dirs.backups())
        .iter()
        .filter(|p| p.file_name() != Some("from.txt".as_ref()))
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect()
}

/// The click that makes `name`, or none, the choice of `scope`.
pub(super) fn choose(lib: &mut LibrarySettings, name: Option<&str>, scope: &str) {
    choose_instructions(lib, &InstructionsChoice { name: name.map(Into::into), scope: scope.into(), chosen: true }).unwrap();
}

/// The click that has `scope` go by the wider ones again, `name` its choice
/// until then.
pub(super) fn inherit(lib: &mut LibrarySettings, name: Option<&str>, scope: &str) {
    choose_instructions(lib, &InstructionsChoice { name: name.map(Into::into), scope: scope.into(), chosen: false }).unwrap();
}

pub(super) fn all() -> Reach {
    vec![ALL.into()]
}

/// These skills, each into every account.
pub(super) fn skills(names: &[&str]) -> BTreeMap<String, Reach> {
    names.iter().map(|n| (n.to_string(), all())).collect()
}

/// The first instructions, `main`, with this reach.
pub(super) fn first(reach: Reach) -> BTreeMap<String, Reach> {
    BTreeMap::from([(FIRST_INSTRUCTIONS.to_string(), reach)])
}

pub(super) fn reach(r: &[&str]) -> Reach {
    r.iter().map(|s| s.to_string()).collect()
}

/// A library with one folder in it, for the launch golden tests (pty/start.rs,
/// background/command.rs): a repository whose sessions get `notes` from it and
/// skip `review`, which their accounts have as a whole. While it is held,
/// `session_args` reads it for its accounts (`held`).
pub(crate) struct GoldenLibrary {
    f: Fixture,
    /// The repository.
    pub(crate) folder: String,
}

/// The libraries tests hold, with the accounts each has.
static HELD: Mutex<Vec<(Dirs, LibrarySettings, Vec<AccountInfo>)>> = Mutex::new(Vec::new());

impl GoldenLibrary {
    /// The name its folder's skills wait under.
    pub(crate) const SLUG: &'static str = "golden";

    pub(crate) fn with_bound_role_source(&self, run: impl FnOnce(&Path)) {
        let dirs = &self.f.dirs;
        std::fs::create_dir_all(&dirs.data).unwrap();
        let id = crate::held::Dir::open_followed(&dirs.root).unwrap().id().unwrap();
        let mut ledger = Ledger::load(dirs);
        ledger.source = Some(SourceIdentity { path: dirs.root.to_string_lossy().into_owned(), id });
        ledger.save(dirs).unwrap();
        ROLE_SOURCE.with(|source| {
            assert!(source.replace(Some(Dirs { root: dirs.root.clone(), data: dirs.data.clone(), is_default: false })).is_none());
            struct Reset<'a>(&'a std::cell::RefCell<Option<Dirs>>);
            impl Drop for Reset<'_> {
                fn drop(&mut self) {
                    self.0.replace(None);
                }
            }
            let _reset = Reset(source);
            run(&dirs.root);
        });
    }

    pub(crate) fn new(tag: &str) -> Self {
        Self::with_folder_exclusions(tag, &["review"])
    }

    pub(crate) fn with_folder_exclusions(tag: &str, hidden: &[&str]) -> Self {
        let f = Fixture::new(&format!("golden-{tag}"));
        for name in hidden {
            f.skill(name, "v1");
        }
        f.skill("notes", "v1");
        let repo = f.base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let folder = LibraryFolder {
            path: repo.to_string_lossy().into_owned(),
            skills: std::iter::once(("notes".into(), all())).chain(hidden.iter().map(|n| ((*n).into(), Vec::new()))).collect(),
            slug: Self::SLUG.into(),
        };
        let lib = LibrarySettings { skills: skills(hidden), folders: vec![folder], ..Default::default() };
        let mut ledger = Ledger::default();
        f.run(&lib, &mut ledger, true);
        codex_manifests(&f.dirs, &lib, &f.accounts, &mut ledger);
        let dirs = Dirs { root: f.dirs.root.clone(), data: f.dirs.data.clone(), is_default: false };
        HELD.lock().unwrap_or_else(|e| e.into_inner()).push((dirs, lib, f.accounts.clone()));
        GoldenLibrary { folder: repo.to_string_lossy().into_owned(), f }
    }

    /// A library whose entries are all the person's chats' (audience.rs): its
    /// `main` instructions, given per session, and its `report` skill, into
    /// every account. Its folder is a repository the library says nothing of.
    pub(crate) fn chats_only(tag: &str) -> Self {
        let f = Fixture::new(&format!("golden-{tag}"));
        f.skill("report", "v1");
        f.instructions(FIRST_INSTRUCTIONS, "# Me\n\nSpeak Russian to me.\n");
        let repo = f.base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let mut lib = LibrarySettings { instructions: first(all()), skills: skills(&["report"]), ..Default::default() };
        lib.audience.instructions.insert(FIRST_INSTRUCTIONS.into(), Audience::CHATS);
        lib.audience.skills.insert("report".into(), Audience::CHATS);
        f.run(&lib, &mut Ledger::default(), true);
        let dirs = Dirs { root: f.dirs.root.clone(), data: f.dirs.data.clone(), is_default: false };
        HELD.lock().unwrap_or_else(|e| e.into_inner()).push((dirs, lib, f.accounts.clone()));
        GoldenLibrary { folder: repo.to_string_lossy().into_owned(), f }
    }

    /// What its per-session `main` instructions say (`per_session`).
    pub(crate) const PER_SESSION: &'static str = "# Me\n\nAsk before you change anything.\n";

    /// A library whose one instructions file, `main`, goes to the roles
    /// `audience` takes one session at a time, in their role layers, and into
    /// no account (audience.rs `laid_into_accounts`). Its folder is a
    /// repository the library says nothing of.
    pub(crate) fn per_session(tag: &str, audience: Audience) -> Self {
        let f = Fixture::new(&format!("golden-{tag}"));
        f.instructions(FIRST_INSTRUCTIONS, Self::PER_SESSION);
        let repo = f.base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let mut lib = LibrarySettings { instructions: first(all()), ..Default::default() };
        lib.audience.instructions.insert(FIRST_INSTRUCTIONS.into(), audience);
        f.run(&lib, &mut Ledger::default(), true);
        let dirs = Dirs { root: f.dirs.root.clone(), data: f.dirs.data.clone(), is_default: false };
        HELD.lock().unwrap_or_else(|e| e.into_inner()).push((dirs, lib, f.accounts.clone()));
        GoldenLibrary { folder: repo.to_string_lossy().into_owned(), f }
    }

    pub(crate) fn remove_main_instructions(&self) {
        std::fs::remove_file(self.f.dirs.instructions_file(FIRST_INSTRUCTIONS)).unwrap();
    }

    /// Its Claude Code account, `claude/work`.
    pub(crate) fn claude(&self) -> String {
        self.f.accounts[0].path.clone()
    }

    /// Its Codex account.
    pub(crate) fn codex(&self) -> String {
        self.f.accounts[1].path.clone()
    }
}

impl Drop for GoldenLibrary {
    fn drop(&mut self) {
        HELD.lock().unwrap_or_else(|e| e.into_inner()).retain(|(dirs, _, _)| dirs.root != self.f.dirs.root);
    }
}

/// The library a test holds for this account, if one does.
pub(super) fn held(provider: Provider, account_path: &str) -> Option<(Dirs, LibrarySettings, AccountInfo)> {
    let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    held.iter().find_map(|(dirs, lib, accounts)| {
        let a = accounts.iter().find(|a| a.provider == provider && a.path == account_path)?;
        Some((Dirs { root: dirs.root.clone(), data: dirs.data.clone(), is_default: false }, lib.clone(), a.clone()))
    })
}

/// The Library where it is by default, in a data folder others can write to,
/// with nothing made yet: what makes it is to make it private.
pub(super) fn open_data(tag: &str) -> Dirs {
    let data = crate::secret::open_dir_for_test(tag);
    Dirs { root: data.join("library"), data, is_default: true }
}
