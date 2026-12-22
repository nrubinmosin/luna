//! Bounded filesystem checks for Placement and session reach.

use super::*;
use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const MAX_ENTRIES: usize = 256;
/// How long the overview waits for what it finds around the listed folders.
/// Tests share the machine with hundreds of others, and get longer.
const SCAN_TIME: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 75 });
const ACTION_SCAN_TIME: Duration = Duration::from_secs(1);
/// How long a pass or a start waits for the listed folders. One that answers
/// later gives a start nothing, so a disk that is merely busy with builds gets
/// time, and a dead share holds a start up by no more than this.
pub(super) const FOLDER_SCAN_TIME: Duration = Duration::from_millis(500);
/// How long a start waits for its own folder. Every rule hangs on that one,
/// and a session has little use of a folder that answers later than this.
const WORK_SCAN_TIME: Duration = Duration::from_secs(2);
/// How often a wait looks whether a path another caller was stuck on is free.
const RETRY_TIME: Duration = Duration::from_millis(10);
static SCANNING: AtomicBool = AtomicBool::new(false);
const OVERVIEW_WORKERS: usize = 6;
static OVERVIEW_ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// A folder and its directory identities. No skill or account comparison
/// reopens the configured folders.
pub(super) struct ScopePath {
    pub real: PathBuf,
    pub found: bool,
    /// Whether the file system answered for it. One it did not answer for is
    /// compared by its spellings alone.
    pub checked: bool,
    /// Every spelling known for it, as `spelling` writes them.
    names: Vec<String>,
    #[cfg(windows)]
    id: Option<String>,
    #[cfg(windows)]
    ancestors: Vec<String>,
}

/// `ident` without the verbatim prefix that canonicalizing adds on Windows,
/// so a path the file system answered for compares with one as it was typed.
fn spelling(path: &Path) -> String {
    let id = ident(path);
    if cfg!(windows) {
        if let Some(share) = id.strip_prefix("//?/unc/") {
            return format!("//{share}");
        }
        if let Some(plain) = id.strip_prefix("//?/") {
            return plain.to_owned();
        }
    }
    id
}

impl ScopePath {
    pub fn read(path: &Path) -> Option<Self> {
        let (real, found) = match fs::canonicalize(path) {
            Ok(real) => {
                let found = fs::metadata(&real).ok()?.is_dir();
                (real, found)
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => (resolved(path), false),
            Err(_) => return None,
        };
        let names = vec![spelling(path), spelling(&real)];
        #[cfg(windows)]
        {
            let id_of = |p: &Path| crate::held::Dir::open_followed(p).and_then(|d| d.id()).ok();
            let id = found.then(|| id_of(&real)).flatten();
            let ancestors = real.ancestors().skip(1).filter_map(id_of).collect();
            Some(Self { real, found, checked: true, names, id, ancestors })
        }
        #[cfg(not(windows))]
        Some(Self { real, found, checked: true, names })
    }

    /// A path the file system did not answer for, or not in time.
    fn unchecked(path: &Path) -> Self {
        Self {
            real: path.to_owned(),
            found: false,
            checked: false,
            names: vec![spelling(path)],
            #[cfg(windows)]
            id: None,
            #[cfg(windows)]
            ancestors: Vec::new(),
        }
    }

    /// The folder a session works in: for a linked worktree, its place in the
    /// project the worktree belongs to.
    fn read_work(path: &Path) -> Option<Self> {
        let checked = Self::read(path)?;
        let projected = crate::checkout::project_work_folder(&checked.real);
        if projected == checked.real {
            return Some(checked);
        }
        let mut project = Self::read(&projected).unwrap_or_else(|| Self::unchecked(&projected));
        project.names.extend(checked.names);
        Some(project)
    }

    pub fn same(&self, other: &Self) -> bool {
        #[cfg(windows)]
        if let (Some(a), Some(b)) = (&self.id, &other.id) {
            return a == b;
        }
        if self.checked && other.checked {
            return ident(&self.real) == ident(&other.real);
        }
        self.names.iter().any(|name| other.names.contains(name))
    }

    pub fn contains(&self, inner: &Self) -> bool {
        #[cfg(windows)]
        if self.id.as_ref().is_some_and(|id| inner.id.as_ref() == Some(id) || inner.ancestors.contains(id)) {
            return true;
        }
        if self.checked && inner.checked {
            return within(&inner.real, &self.real);
        }
        let below = |inner: &str, outer: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        self.names.iter().any(|outer| inner.names.iter().any(|inner| below(inner, outer)))
    }
}

/// One read of a path under way on a thread of its own. An OS call that hangs
/// cannot be stopped, so its thread stays until the call returns. While one
/// has been stuck past the usual wait, no other thread is spent on that path:
/// a dead share costs a few threads however many sessions start, and none of
/// them is taken from the other folders.
struct Reading {
    key: (bool, String),
    since: Instant,
}

static READING: Mutex<Vec<((bool, String), Instant)>> = Mutex::new(Vec::new());

impl Reading {
    fn start(key: &(bool, String)) -> Option<Self> {
        let mut reading = READING.lock().unwrap_or_else(|e| e.into_inner());
        if reading.iter().any(|(k, since)| k == key && since.elapsed() > FOLDER_SCAN_TIME) {
            return None;
        }
        let since = Instant::now();
        reading.push((key.clone(), since));
        Some(Self { key: key.clone(), since })
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        let mut reading = READING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = reading.iter().position(|(key, since)| *key == self.key && *since == self.since) {
            reading.swap_remove(at);
        }
    }
}

/// Reads each path (`true`: a session's own folder) within `FOLDER_SCAN_TIME`, or
/// `WORK_SCAN_TIME` while the session's own is still out. A path with no
/// answer by then, or one the OS refuses to tell of, comes back unchecked.
fn read_scopes(paths: &[(bool, String)]) -> Vec<ScopePath> {
    let (tx, rx) = mpsc::channel();
    let begun = Instant::now();
    let mut answers: Vec<Option<Option<ScopePath>>> = paths.iter().map(|_| None).collect();
    let mut unread: Vec<usize> = (0..paths.len()).collect();
    loop {
        unread.retain(|&i| {
            let Some(reading) = Reading::start(&paths[i]) else { return true };
            let tx = tx.clone();
            let read = move || {
                let (work, path) = &reading.key;
                let path = Path::new(path);
                #[cfg(test)]
                hold::wait(path);
                let answer = if *work { ScopePath::read_work(path) } else { ScopePath::read(path) };
                drop(reading);
                let _ = tx.send((i, answer));
            };
            std::thread::Builder::new().name("library-folder-scope".into()).spawn(read).is_err()
        });
        let mut out = paths.iter().zip(&answers).filter(|(_, answer)| answer.is_none()).peekable();
        if out.peek().is_none() {
            break;
        }
        let budget = if out.any(|((work, _), _)| *work) { WORK_SCAN_TIME } else { FOLDER_SCAN_TIME };
        let left = budget.saturating_sub(begun.elapsed());
        if left.is_zero() {
            break;
        }
        if let Ok((i, answer)) = rx.recv_timeout(if unread.is_empty() { left } else { left.min(RETRY_TIME) }) {
            answers[i] = Some(answer);
        }
    }
    for (i, answer) in rx.try_iter() {
        answers[i] = Some(answer);
    }
    let settled = |(answer, (_, path)): (Option<Option<ScopePath>>, &(bool, String))| {
        answer.flatten().unwrap_or_else(|| ScopePath::unchecked(Path::new(path)))
    };
    answers.into_iter().zip(paths).map(settled).collect()
}

/// The library's folders as a pass or a start compares them, each looked at
/// once. A folder the file system did not answer for is still here, compared
/// by name: it can keep a skill from a session, never give one (`gives`).
#[derive(Default)]
pub(super) struct ScopeIndex {
    folders: BTreeMap<String, ScopePath>,
    ignored: BTreeSet<String>,
    pub work: Option<ScopePath>,
}

impl ScopeIndex {
    pub fn new(folders: &[LibraryFolder], work: Option<&str>, projects: Option<PathBuf>) -> Self {
        if folders.is_empty() {
            return Self::default();
        }
        let mut paths: Vec<_> = work.map(|path| (true, path.to_owned())).into_iter().collect();
        paths.extend(projects.as_ref().map(|path| (false, path.to_string_lossy().into_owned())));
        paths.extend(folders.iter().map(|f| (false, f.path.clone())));
        let mut read = read_scopes(&paths).into_iter();
        let mut index = Self { work: work.and_then(|_| read.next()), ..Default::default() };
        let guest = projects.and_then(|_| read.next());
        for (f, mut path) in folders.iter().zip(read) {
            if let Some(root) = &guest {
                if !path.checked || !root.checked {
                    // Not known to be inside ~/projects.
                    path.checked = false;
                } else if root.found && !root.contains(&path) {
                    index.ignored.insert(f.path.clone());
                    continue;
                } else if !root.found || !path.found {
                    continue;
                }
            }
            index.folders.insert(f.path.clone(), path);
        }
        if let Some(work) = work {
            index.log_unchecked(work);
        }
        index
    }

    pub fn get(&self, f: &LibraryFolder) -> Option<&ScopePath> {
        self.folders.get(&f.path)
    }

    pub fn ignored(&self, f: &LibraryFolder) -> bool {
        self.ignored.contains(&f.path)
    }

    /// Whether the folder's own reach may give a skill: only once the file
    /// system has said where it is, and where the session is.
    pub fn gives(&self, f: &LibraryFolder) -> bool {
        self.get(f).is_some_and(|path| path.checked) && self.work.as_ref().is_none_or(|work| work.checked)
    }

    /// Says which folders a start had to go by the name of: each once, until
    /// it has answered again.
    fn log_unchecked(&self, work: &str) {
        static SAID: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        let work = self.work.iter().map(|path| (work, path));
        let folders = self.folders.iter().map(|(name, path)| (name.as_str(), path));
        let news: Vec<_> =
            work.chain(folders).filter(|(name, path)| unchecked_is_news(&mut said, name, path.checked)).map(|(name, _)| name).collect();
        if !news.is_empty() {
            let names = news.join(", ");
            crate::log::warn(
                "library",
                &format!(
                    "could not check {names} for a session's start: until it answers, folder rules there go by the path's \
                     spelling and only keep skills out"
                ),
            );
        }
    }
}

fn unchecked_is_news(said: &mut BTreeSet<String>, name: &str, checked: bool) -> bool {
    if checked {
        said.remove(name);
        return false;
    }
    said.insert(name.to_owned())
}

/// Holds a path's reads up, as a share that does not answer does.
#[cfg(test)]
pub(super) mod hold {
    use super::*;

    static HELD: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

    pub struct Held(PathBuf);

    pub fn path(path: &Path) -> Held {
        assert!(HELD.lock().unwrap().insert(path.to_owned()));
        Held(path.to_owned())
    }

    pub fn wait(path: &Path) {
        while HELD.lock().unwrap().contains(path) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    impl Drop for Held {
        fn drop(&mut self) {
            HELD.lock().unwrap().remove(&self.0);
        }
    }
}

struct ScanPermit;

impl Drop for ScanPermit {
    fn drop(&mut self) {
        SCANNING.store(false, Ordering::Relaxed);
    }
}

pub(super) struct ScopeRoots {
    home: Option<PathBuf>,
    data: PathBuf,
    accounts: Option<PathBuf>,
}

impl ScopeRoots {
    pub(super) fn for_settings(s: &crate::settings::Settings) -> Self {
        let accounts = crate::accounts::accounts_root_for(
            s.accounts_root.as_deref(),
            crate::core_volume::root(),
            crate::accounts::default_accounts_root,
        );
        Self { home: dirs::home_dir(), data: crate::paths::data_dir(), accounts: accounts.ok() }
    }

    fn allows(&self, parent: &Path) -> bool {
        if parent.parent().is_none() {
            return false;
        }
        let parent_real = resolved(parent);
        if parent_real.parent().is_none() {
            return false;
        }
        let Some(home) = &self.home else { return false };
        if ident(parent) == ident(home) || ident(&parent_real) == ident(&resolved(home)) {
            return false;
        }
        let Some(accounts) = &self.accounts else { return false };
        [&self.data, accounts].into_iter().all(|root| {
            let real = resolved(root);
            !within(root, parent) && !within(parent, root) && !within(&real, &parent_real) && !within(&parent_real, &real)
        })
    }
}

fn plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !crate::boundary::is_link(&m))
}

// Check the ancestors top down so an existing link is never traversed.
fn plain_chain(path: &Path) -> std::io::Result<bool> {
    let ancestors: Vec<_> = path.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        let m = fs::symlink_metadata(ancestor)?;
        if crate::boundary::is_link(&m) {
            return Ok(false);
        }
        if !m.is_dir() {
            return Err(std::io::ErrorKind::NotADirectory.into());
        }
    }
    Ok(true)
}

fn is_repository(path: &Path) -> bool {
    plain_dir(path) && fs::symlink_metadata(path.join(".git")).is_ok_and(|m| (m.is_dir() || m.is_file()) && !crate::boundary::is_link(&m))
}

fn repositories(path: &Path, until: Instant) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .take(MAX_ENTRIES)
        .take_while(move |_| Instant::now() < until)
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|child| is_repository(child))
}

fn eligible_parent(path: &Path, roots: &ScopeRoots, until: Instant) -> Option<String> {
    let parent = path.parent()?;
    if parent.parent().is_none() || !plain_chain(parent).unwrap_or(false) || !is_repository(path) || !roots.allows(parent) {
        return None;
    }
    let id = ident(path);
    repositories(parent, until).any(|sibling| ident(&sibling) != id).then(|| parent.to_string_lossy().into_owned())
}

pub(super) fn parent_for(path: String, roots: ScopeRoots) -> Result<String, String> {
    let path = crate::boundary::absolute(&path)?;
    let (rx, until) = scan(ACTION_SCAN_TIME, move |tx, until| {
        let _ = tx.send(eligible_parent(&path, &roots, until));
    })
    .ok_or("Repository discovery is busy. Try again.")?;
    rx.recv_timeout(until.saturating_duration_since(Instant::now()))
        .map_err(|_| "Repository discovery took too long. Try again.")?
        .ok_or_else(|| "This folder no longer has an eligible parent with other repositories.".into())
}

/// One worker per core limits the cost even if an OS filesystem call stalls.
/// The deadline limits how long the caller waits, independently of the OS.
fn scan<T: Send + 'static>(
    budget: Duration,
    work: impl FnOnce(mpsc::Sender<T>, Instant) + Send + 'static,
) -> Option<(mpsc::Receiver<T>, Instant)> {
    SCANNING.compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed).ok()?;
    let permit = ScanPermit;
    let until = Instant::now() + budget;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("library-folder-scope".into())
        .spawn(move || {
            let _permit = permit;
            if Instant::now() < until {
                work(tx, until);
            }
        })
        .ok()?;
    Some((rx, until))
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FolderScope {
    pub found: bool,
    pub checked: bool,
    pub ignored: bool,
    pub parents_checked: bool,
    pub repositories: Vec<String>,
    pub more_repositories: usize,
    pub scope_parent: Option<String>,
    pub scope_conflicts: Vec<String>,
}

fn inspect(path: &str, roots: &ScopeRoots, until: Instant) -> FolderScope {
    let Ok(path) = crate::boundary::absolute(path) else { return FolderScope::default() };
    match plain_chain(&path) {
        Ok(true) => {}
        // Check an explicitly listed alias without scanning repositories through it.
        Ok(false) => {
            return ScopePath::read(&path).map_or_else(FolderScope::default, |real| FolderScope {
                checked: true,
                found: real.found,
                ..Default::default()
            })
        }
        Err(e) => {
            let checked = matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory);
            return FolderScope { checked, ..Default::default() };
        }
    }
    let mut names: Vec<_> =
        repositories(&path, until).filter_map(|p| p.file_name().map(|name| name.to_string_lossy().into_owned())).collect();
    names.sort_unstable();
    let more_repositories = names.len().saturating_sub(2);
    names.truncate(2);
    let scope_parent = eligible_parent(&path, roots, until);
    FolderScope { found: true, checked: true, repositories: names, more_repositories, scope_parent, ..Default::default() }
}

/// Called once the overview's pass lock has been released, and only for a
/// window reply. Missing hints leave the folder usable as before.
pub(super) fn discover(folders: &mut [FolderInfo]) {
    discover_in(folders, crate::core_volume::root().map(|root| root.join("projects")));
}

fn discover_in(folders: &mut [FolderInfo], projects: Option<PathBuf>) {
    if folders.is_empty() {
        return;
    }
    let paths = Arc::new(folders.iter().map(|f| f.path.clone()).collect::<Vec<_>>());
    let roots = Arc::new(ScopeRoots::for_settings(&crate::settings::get()));
    let project_scope = std::sync::OnceLock::new();
    let until = Instant::now() + SCAN_TIME;
    let rx = scan_overview(paths.len(), until, move |i| {
        let mut scope = inspect(&paths[i], &roots, until);
        let real = ScopePath::read(Path::new(&paths[i]));
        if let (Some(projects), Some(real)) = (&projects, &real) {
            let project_scope = project_scope.get_or_init(|| ScopePath::read(projects)).as_ref().filter(|p| p.found);
            scope.ignored = project_scope.is_some_and(|p| !p.contains(real));
            scope.checked &= project_scope.is_some();
            if scope.ignored {
                scope.scope_parent = None;
            }
        }
        (scope, real)
    });
    let mut resolved_paths = BTreeMap::new();
    while let Ok((i, (scope, real))) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        folders[i].scope = scope;
        if let Some(real) = real {
            resolved_paths.insert(i, real);
        }
    }
    apply_scopes(folders, &resolved_paths);
}

fn apply_scopes(folders: &mut [FolderInfo], resolved_paths: &BTreeMap<usize, ScopePath>) {
    let unknown: BTreeSet<_> =
        folders.iter().enumerate().filter(|(i, _)| !resolved_paths.contains_key(i)).map(|(_, f)| f.path.clone()).collect();
    let parents: Vec<_> = resolved_paths
        .iter()
        .map(|(&i, path)| {
            let mut parents: Vec<_> = resolved_paths
                .iter()
                .filter(|(&j, p)| j != i && !folders[j].scope.ignored && !p.same(path) && p.contains(path))
                .map(|(&j, p)| (p.real.components().count(), folders[j].path.clone()))
                .collect();
            parents
                .extend(folders[i].parents.iter().filter(|p| unknown.contains(*p)).map(|p| (Path::new(p).components().count(), p.clone())));
            parents.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            let conflicts = folders[i].scope.scope_parent.as_ref().map(|_| {
                resolved_paths
                    .iter()
                    .filter(|(&j, p)| j != i && (p.same(path) || path.real.parent().is_some_and(|parent| ident(parent) == ident(&p.real))))
                    .flat_map(|(&j, _)| folders[j].skills.keys())
                    .filter(|&name| folders[i].skills.contains_key(name))
                    .cloned()
                    .collect::<BTreeSet<_>>()
            });
            (i, parents.into_iter().map(|(_, p)| p).collect(), conflicts)
        })
        .collect();
    for (i, parents, conflicts) in parents {
        folders[i].parents = parents;
        folders[i].scope.scope_conflicts = conflicts.into_iter().flatten().collect();
        folders[i].scope.parents_checked = folders[i].scope.checked && unknown.is_empty();
    }
}

fn scan_overview<T: Send + 'static>(
    len: usize,
    until: Instant,
    inspect: impl Fn(usize) -> T + Send + Sync + 'static,
) -> mpsc::Receiver<(usize, T)> {
    struct Worker;
    impl Drop for Worker {
        fn drop(&mut self) {
            OVERVIEW_ACTIVE.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let (tx, rx) = mpsc::channel();
    let work = Arc::new((AtomicUsize::new(0), inspect));
    for _ in 0..len.min(OVERVIEW_WORKERS) {
        let free = |n| (n < OVERVIEW_WORKERS).then_some(n + 1);
        if OVERVIEW_ACTIVE.try_update(Ordering::Relaxed, Ordering::Relaxed, free).is_err() {
            break;
        }
        let worker = Worker;
        let (tx, work) = (tx.clone(), work.clone());
        let _ = std::thread::Builder::new().name("library-folder-overview".into()).spawn(move || {
            let _worker = worker;
            while Instant::now() < until {
                let i = work.0.fetch_add(1, Ordering::Relaxed);
                if i >= len || tx.send((i, (work.1)(i))).is_err() {
                    break;
                }
            }
        });
    }
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(f: &Fixture) -> ScopeRoots {
        ScopeRoots { home: Some(f.base.clone()), data: f.dirs.data.clone(), accounts: Some(f.base.join("accounts")) }
    }

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    #[test]
    fn a_slow_parent_stays_in_the_chain_until_its_identity_is_known() {
        let f = Fixture::new("scope-slow-outer");
        let outer = f.base.join("project");
        let child = outer.join("app");
        fs::create_dir_all(&child).unwrap();
        let outer = outer.to_string_lossy().into_owned();
        let mut list = [
            FolderInfo { path: outer.clone(), scope: FolderScope::default(), skills: skills(&["review"]), parents: Vec::new() },
            FolderInfo {
                path: child.to_string_lossy().into_owned(),
                scope: FolderScope { checked: true, found: true, ..Default::default() },
                skills: BTreeMap::new(),
                parents: vec![outer.clone()],
            },
        ];
        apply_scopes(&mut list, &BTreeMap::from([(1, ScopePath::read(&child).unwrap())]));
        assert_eq!(list[1].parents, [outer]);
        assert!(!list[0].scope.checked && !list[1].scope.parents_checked);
    }

    #[test]
    fn hung_folders_leave_later_starts_their_rules_and_few_threads() {
        let f = Fixture::new("scope-hung");
        let folder = |name: &str| {
            let path = f.base.join(name);
            fs::create_dir_all(&path).unwrap();
            LibraryFolder { path: path.to_string_lossy().into_owned(), skills: skills(&["review"]), ..Default::default() }
        };
        let mut folders: Vec<_> = (0..OVERVIEW_WORKERS * 2).map(|i| folder(&format!("hung-{i}"))).collect();
        let held: Vec<_> = folders.iter().map(|f| hold::path(Path::new(&f.path))).collect();
        folders.push(folder("app"));
        let app = folders.last().unwrap();
        // Several starts: a loaded machine may miss the short wait once.
        let starts: Vec<_> = (0..5).map(|_| ScopeIndex::new(&folders, Some(&app.path), None)).collect();
        assert!(starts.iter().any(|index| index.gives(app)));
        assert!(starts.iter().all(|index| folders[..held.len()].iter().all(|f| index.get(f).is_some() && !index.gives(f))));
        let threads = |path: &str| READING.lock().unwrap().iter().filter(|((_, p), _)| p == path).count();
        assert!(folders[..held.len()].iter().all(|f| (1..=2).contains(&threads(&f.path))));
        drop(held);
        let until = deadline();
        while folders.iter().any(|f| !ScopeIndex::new(&folders, None, None).gives(f)) {
            assert!(Instant::now() < until, "a path that answers again is read again");
        }
    }

    #[test]
    fn an_unchecked_folder_is_said_once_until_it_answers() {
        let mut said = BTreeSet::new();
        let news = [false, false, true, false].map(|checked| unchecked_is_news(&mut said, "/work/app", checked));
        assert_eq!(news, [true, false, false, true]);
    }

    #[cfg(windows)]
    #[test]
    fn a_checked_folder_compares_with_one_as_it_was_typed() {
        for (real, typed) in [(r"\\?\C:\Work\App", "c:/work/app"), (r"\\?\UNC\Host\Share\app", r"\\host\share\app\")] {
            assert_eq!(spelling(Path::new(real)), spelling(Path::new(typed)));
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn placement_marks_a_repointed_guest_alias_as_ignored() {
        let f = Fixture::new("scope-repointed-guest");
        let projects = f.base.join("projects");
        let outside = f.base.join("outside");
        fs::create_dir_all(&projects).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let link = projects.join("alias");
        link_dir(&link, &outside);
        let mut list = [FolderInfo {
            path: link.to_string_lossy().into_owned(),
            scope: FolderScope::default(),
            skills: skills(&["review"]),
            parents: vec![],
        }];
        discover_in(&mut list, Some(projects));
        assert!(list[0].scope.checked && list[0].scope.found && list[0].scope.ignored);
        unlink_dir(&link);
    }

    #[test]
    fn folder_scope_lists_direct_repositories_and_skips_links() {
        let f = Fixture::new("scope-discovery");
        let project = f.base.join("project");
        let app = project.join("asuri-app");
        let landing = project.join("asuri-landing");
        fs::create_dir_all(app.join(".git")).unwrap();
        fs::create_dir_all(&landing).unwrap();
        fs::write(landing.join(".git"), "gitdir: ../elsewhere").unwrap();
        for name in ["asuri-observer", "asuri-wiki", "outer/inner"] {
            fs::create_dir_all(project.join(name).join(".git")).unwrap();
        }
        let other = f.base.join("elsewhere");
        fs::create_dir_all(other.join(".git")).unwrap();
        let linked = project.join("linked");
        let marker = project.join("linked-marker");
        fs::create_dir(&marker).unwrap();
        link_dir(&linked, &other);
        link_dir(&marker.join(".git"), &other.join(".git"));

        let roots = roots(&f);
        let scope = inspect(project.to_str().unwrap(), &roots, deadline());
        assert_eq!(scope.repositories, ["asuri-app", "asuri-landing"]);
        assert_eq!(scope.more_repositories, 2);
        assert!(scope.scope_parent.is_none());
        let scope = inspect(app.to_str().unwrap(), &roots, deadline());
        assert!(scope.repositories.is_empty());
        assert_eq!(scope.scope_parent.as_deref(), project.to_str());
        assert!(inspect(linked.to_str().unwrap(), &roots, deadline()).scope_parent.is_none());
        assert!(!inspect(project.join("gone").to_str().unwrap(), &roots, deadline()).found);
        unlink_dir(&linked);
        unlink_dir(&marker.join(".git"));
    }

    #[test]
    fn folder_scope_does_not_offer_protected_or_single_repository_parents() {
        let f = Fixture::new("scope-protected");
        let parent = f.base.join("project");
        let app = parent.join("app");
        fs::create_dir_all(app.join(".git")).unwrap();
        let mut roots = roots(&f);
        assert!(eligible_parent(&app, &roots, deadline()).is_none());
        fs::create_dir_all(parent.join("sibling/.git")).unwrap();
        assert!(eligible_parent(&app, &roots, deadline()).is_some());
        assert!(!roots.allows(app.ancestors().last().unwrap()));
        roots.home = Some(parent.clone());
        assert!(eligible_parent(&app, &roots, deadline()).is_none());
        roots.home = Some(f.base.clone());
        roots.data = parent.join("luna");
        assert!(eligible_parent(&app, &roots, deadline()).is_none());
        roots.data = f.dirs.data.clone();
        roots.accounts = Some(parent.join("accounts"));
        assert!(eligible_parent(&app, &roots, deadline()).is_none());
    }

    #[test]
    fn folder_scope_bounds_directory_entries_and_wait_time() {
        let f = Fixture::new("scope-bounds");
        let path = f.base.join("project");
        for i in 0..MAX_ENTRIES + 2 {
            fs::create_dir_all(path.join(format!("repo-{i}")).join(".git")).unwrap();
        }
        assert_eq!(repositories(&path, deadline()).count(), MAX_ENTRIES);
        assert_eq!(repositories(&path, Instant::now()).count(), 0);

        let (release, stalled) = mpsc::channel();
        let (started, running) = mpsc::channel();
        let (rx, _) = scan(Duration::from_secs(10), move |tx, _| {
            started.send(()).unwrap();
            if stalled.recv().is_ok() {
                let _ = tx.send(());
            }
        })
        .unwrap();
        running.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(scan(SCAN_TIME, |_: mpsc::Sender<()>, _| unreachable!()).is_none());
        assert_eq!(rx.recv_timeout(SCAN_TIME), Err(mpsc::RecvTimeoutError::Timeout));
        release.send(()).unwrap();
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
    }

    #[test]
    fn folder_scope_a_stalled_first_folder_leaves_other_workers_free() {
        let (release, stalled) = mpsc::channel();
        let stalled = Mutex::new(stalled);
        let results = scan_overview(3, deadline(), move |i| {
            if i == 0 {
                stalled.lock().unwrap().recv().unwrap();
            }
            i
        });
        let first = results.recv_timeout(Duration::from_secs(5)).unwrap();
        let next = results.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(BTreeSet::from([first, next]), BTreeSet::from([(1, 1), (2, 2)]));
        release.send(()).unwrap();
        assert_eq!(results.recv_timeout(Duration::from_secs(5)).unwrap(), (0, 0));
    }
}
