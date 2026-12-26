use super::{
    driver::sidecar::{bind_inventory, BindContainer},
    store::{BindReservation, BindReservations, Entry, Grants, Store, FULL},
    EnvironmentId,
};
use crate::{desktop::volume, held::Dir};
use luna_docker_proxy::host_bind::{self, Action, Bind, Full, Probe, Resolved, Source};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_TRAVERSE,
};

const UNVERIFIED: &str = "Luna could not verify the Windows path.";
const DRIVE_ROOT: &str = "Luna refuses a whole Windows drive because it can contain private files and credentials.";
const TOO_LARGE: &str = "Luna could not check all entries in the Windows folder.";

/// How much of the registry one environment's bind reservations may take. All
/// environments keep them there, beside the journals of updates and removals.
const OWN_ROWS: usize = 512;
const OWN_BYTES: usize = 256 * 1024;
/// How much those of all environments may take, which leaves a quarter of the
/// registry to everything else in it.
const ALL_BYTES: usize = 768 * 1024;

static ADMISSION: Mutex<()> = Mutex::new(());

#[derive(Debug, Default)]
pub(super) struct ProbeFailure {
    pub blocked_by: Option<String>,
    pub full: Option<Full>,
}

impl From<String> for ProbeFailure {
    fn from(why: String) -> Self {
        Self { full: (why == FULL).then_some(Full::Shared), ..Default::default() }
    }
}

pub(super) fn probe(entry: &Entry, probe: &Probe) -> Result<Vec<Resolved>, ProbeFailure> {
    let root = crate::paths::data_dir();
    if matches!(probe.action, Action::Commit | Action::Release) {
        let _admission = ADMISSION.lock().unwrap();
        let mut rows = Store::bind_reservations(&root)?;
        if let Some(row) = rows.get_mut(&probe.id).filter(|row| owns_reservation(entry, row)) {
            if probe.action == Action::Commit || in_inventory(&probe.id, row, &bind_inventory(entry)?) {
                row.observed = true;
            } else {
                rows.remove(&probe.id);
            }
            Store::write_bind_reservations(&root, rows)?;
        }
        return Ok(Vec::new());
    }

    let identities = if probe.action == Action::Verify {
        Vec::new()
    } else {
        let mut grants = Store::grants(&root)?;
        folder_ids(&grants.remove(entry.record.id.as_str()).unwrap_or_default().host_read)
    };
    let mut policy = Policy::current()?;
    let result = policy.resolve_probe_binds(&probe.binds, &identities)?;
    if matches!(probe.action, Action::Check | Action::Reserve) && !result.is_empty() {
        let sources = result.iter().map(|bind| bind.source.clone()).collect::<Vec<_>>();
        let keep = probe.action == Action::Reserve;
        // A check comes before the person is asked. Docker says which rows no
        // longer count, which matters only where they leave no room.
        if keep || room(&Store::bind_reservations(&root)?, &probe.id, &reservation(entry, sources.clone(), now())).is_err() {
            let _admission = ADMISSION.lock().unwrap();
            admit(&root, entry, &probe.id, sources, keep, &bind_inventory(entry)?, now())?;
        }
    }
    Ok(result)
}

/// Whether the registry takes a reservation, and with `keep` puts it there.
/// Rows found to be over are taken out whatever the answer.
fn admit(
    root: &Path,
    entry: &Entry,
    id: &str,
    sources: Vec<Source>,
    keep: bool,
    inventory: &[BindContainer],
    time: u64,
) -> Result<(), ProbeFailure> {
    let entries = Store::snapshot(root)?;
    let removed = |id: &str| !entries.iter().any(|entry| entry.record.id.as_str() == id);
    let mut rows = Store::bind_reservations(root)?;
    let before = rows.len();
    let answer = if keep {
        reserve(&mut rows, entry, id, sources, inventory, removed, time)
    } else {
        retire(&mut rows, &entry.record.engine_id, inventory, removed, time);
        room(&rows, id, &reservation(entry, sources, time))
    };
    if answer.is_ok() && keep {
        Store::write_bind_reservations(root, rows)?;
    } else if rows.len() < before {
        // The answer stands without this.
        let _ = Store::write_bind_reservations(root, rows);
    }
    answer
}

fn reservation(entry: &Entry, sources: Vec<Source>, created: u64) -> BindReservation {
    BindReservation {
        engine: entry.record.engine_id.clone(),
        environment: entry.record.id.as_str().into(),
        observed: false,
        created,
        sources,
    }
}

fn owns_reservation(entry: &Entry, row: &BindReservation) -> bool {
    row.engine == entry.record.engine_id && row.environment == entry.record.id.as_str()
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn in_inventory(id: &str, row: &BindReservation, inventory: &[BindContainer]) -> bool {
    inventory.iter().any(|c| c.labels[host_bind::STAMP] == id && c.labels[host_bind::WORKLOAD] == row.environment)
}

fn expired(row: &BindReservation, time: u64) -> bool {
    time.saturating_sub(row.created) >= host_bind::RESERVATION_GRACE_SECS
}

pub(super) fn reconcile(
    entry: &Entry,
    mut missing: impl FnMut(&[String]) -> Result<Vec<String>, String>,
    current: impl FnOnce() -> Result<bool, String>,
) -> Result<(), String> {
    let root = crate::paths::data_dir();
    let time = now();
    let candidates = Store::bind_reservations(&root)?
        .into_iter()
        .filter_map(|(id, row)| (owns_reservation(entry, &row) && expired(&row, time) && !row.observed).then_some(id))
        .collect::<Vec<_>>();
    let mut absent = BTreeSet::new();
    for batch in candidates.chunks(64) {
        let ids = missing(batch)?;
        if ids.len() > batch.len() || ids.iter().any(|id| !batch.contains(id)) {
            return Err(UNVERIFIED.into());
        }
        absent.extend(ids);
    }
    if absent.is_empty() {
        return Ok(());
    }
    let _admission = ADMISSION.lock().unwrap();
    if !current()? {
        return Ok(());
    }
    let inventory = bind_inventory(entry)?;
    let mut rows = Store::bind_reservations(&root)?;
    if retire_missing(&mut rows, entry, time, &absent, &inventory) {
        Store::write_bind_reservations(&root, rows)?;
    }
    Ok(())
}

fn retire_missing(rows: &mut BindReservations, entry: &Entry, time: u64, absent: &BTreeSet<String>, inventory: &[BindContainer]) -> bool {
    let before = rows.len();
    rows.retain(|id, row| {
        !absent.contains(id) || !owns_reservation(entry, row) || !expired(row, time) || row.observed || in_inventory(id, row, inventory)
    });
    rows.len() != before
}

/// What a row takes of the registry's JSON.
fn row_bytes(id: &str, row: &BindReservation) -> Result<usize, String> {
    // Two quotes, a colon and a comma.
    Ok(serde_json::to_vec(row).map_err(|why| why.to_string())?.len() + id.len() + 4)
}

/// Whether one more row fits. Rows already there stay, however many they are:
/// only a new reservation is held to the limits.
fn room(rows: &BindReservations, id: &str, new: &BindReservation) -> Result<(), ProbeFailure> {
    let (mut count, mut own, mut all) = (1, row_bytes(id, new)?, row_bytes(id, new)?);
    for (id, row) in rows {
        let bytes = row_bytes(id, row)?;
        all += bytes;
        if row.environment == new.environment {
            count += 1;
            own += bytes;
        }
    }
    let full = if count > OWN_ROWS || own > OWN_BYTES {
        Full::Environment
    } else if all > ALL_BYTES {
        Full::Shared
    } else {
        return Ok(());
    };
    Err(ProbeFailure { full: Some(full), ..Default::default() })
}

/// Drops the rows whose container is gone.
fn retire(rows: &mut BindReservations, engine: &str, inventory: &[BindContainer], removed: impl Fn(&str) -> bool, time: u64) {
    rows.retain(|id, row| {
        // Removing the environment can destroy the sidecar's release queue.
        let expired = expired(row, time) && removed(&row.environment);
        if row.engine != engine {
            // A former engine cannot be asked. Should it return, `reserve`
            // checks the mounts of its containers that have no row.
            return !expired;
        }
        let present = in_inventory(id, row, inventory);
        if !present && (row.observed || expired) {
            return false;
        }
        row.observed |= present;
        true
    });
}

fn reserve(
    rows: &mut BindReservations,
    entry: &Entry,
    id: &str,
    sources: Vec<Source>,
    inventory: &[BindContainer],
    removed: impl Fn(&str) -> bool,
    time: u64,
) -> Result<(), ProbeFailure> {
    let engine = &entry.record.engine_id;
    retire(rows, engine, inventory, removed, time);
    let refused = ProbeFailure::default;
    for (i, source) in sources.iter().enumerate() {
        let existing = rows.values().filter(|row| &row.engine == engine).flat_map(|row| &row.sources);
        if sources[..i].iter().chain(existing).any(|old| host_bind::overlaps(source, old)) {
            return Err(refused());
        }
    }
    for container in inventory {
        if container.labels[host_bind::STAMP]
            .as_str()
            .and_then(|id| rows.get(id))
            .is_some_and(|row| &row.engine == engine && container.labels[host_bind::WORKLOAD] == row.environment)
        {
            continue;
        }
        let blocked = || ProbeFailure { blocked_by: Some(container.id.clone()), ..Default::default() };
        for mount in container.mounts.as_array().ok_or_else(blocked)?.iter().filter(|mount| mount["Type"] == "bind") {
            let read_only = !mount["RW"].as_bool().ok_or_else(blocked)?;
            if read_only && sources.iter().all(|source| source.read_only) {
                continue;
            }
            let text = mount["Source"].as_str().and_then(host_bind::windows_source).ok_or_else(blocked)?;
            let file = open(Path::new(&text)).map_err(|_| blocked())?;
            let path = final_path(&file.file).map_err(|_| blocked())?;
            let old = identity(&path, &file, read_only).map_err(|_| blocked())?;
            if sources.iter().any(|source| host_bind::overlaps(source, &old)) {
                return Err(refused());
            }
        }
    }
    if rows.contains_key(id) {
        return Err(refused());
    }
    let row = reservation(entry, sources, time);
    room(rows, id, &row)?;
    rows.insert(id.into(), row);
    Ok(())
}

fn folder_ids(folders: &[String]) -> Vec<String> {
    folders
        .iter()
        .filter_map(|folder| {
            let file = open(Path::new(folder)).ok()?;
            // A saved real path that has become a link cannot grant its target.
            (!file.redirected && file.file.metadata().ok()?.is_dir()).then(|| Dir::file_id(&file.file).ok()).flatten()
        })
        .collect()
}

pub(super) fn edit(id: &EnvironmentId, path: String, add: bool) -> Result<(), String> {
    let root = crate::paths::data_dir();
    if add {
        let folder = Policy::current()?.grant_folder(&path)?;
        give(&root, id, folder)
    } else {
        Store::edit_grants(
            &root,
            id,
            |_| true,
            |grants| {
                grants.host_read.retain(|folder| folder != &path);
                Ok(())
            },
        )
    }
}

pub(super) fn give(root: &Path, id: &EnvironmentId, folder: String) -> Result<(), String> {
    Store::give_grants(root, id, |_| true, |grants| add_folders(grants, [folder]))
}

pub(super) fn verify_folders(folders: &[String]) -> Result<Vec<String>, String> {
    let policy = Policy::current()?;
    folders
        .iter()
        .map(|folder| policy.grant_folder(folder).and_then(|path| if path == *folder { Ok(path) } else { Err(UNVERIFIED.into()) }))
        .collect()
}

pub(super) fn add_folders(grants: &mut Grants, folders: impl IntoIterator<Item = String>) -> Result<(), String> {
    grants.host_read.extend(folders);
    grants.host_read.sort_unstable();
    grants.host_read.dedup();
    if grants.host_read.len() > 128 {
        return Err("This environment already has the maximum of 128 host-read folders.".into());
    }
    Ok(())
}

pub(super) struct Policy {
    protected: Vec<(PathBuf, ProtectedFolder)>,
    deadline: Instant,
    entries_left: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ProtectedFolder {
    Profile,
    LunaData,
    Accounts,
    TestAccounts,
}

impl ProtectedFolder {
    fn reason(self) -> &'static str {
        match self {
            Self::Profile => "Luna protects the Windows user profile because it can contain personal files and credentials.",
            Self::LunaData => "Luna protects its data folder because it holds private settings and session data.",
            Self::Accounts => "Luna protects CLI account folders because they can contain sign-in credentials.",
            Self::TestAccounts => "Luna protects the test build's account folders because they can contain sign-in credentials.",
        }
    }
}

impl Policy {
    // The guest gets a single refusal for path-policy errors. The local
    // folder picker can explain the category through grant_folder.
    fn resolve_probe_binds(&mut self, binds: &[Bind], identities: &[String]) -> Result<Vec<Resolved>, ProbeFailure> {
        binds.iter().map(|bind| self.resolve(bind, identities).map_err(ProbeFailure::from)).collect()
    }

    pub fn current() -> Result<Self, String> {
        let mut policy = Self::new(Vec::new());
        let data = crate::paths::data_dir();
        let account_root = crate::accounts::accounts_root()?;
        let default_root = crate::accounts::default_accounts_root()?;
        let mut protected = vec![
            (dirs::home_dir().ok_or("The Windows user profile is unavailable.")?, ProtectedFolder::Profile),
            (data.clone(), ProtectedFolder::LunaData),
            (data.join("accounts"), ProtectedFolder::Accounts),
        ];
        for root in [account_root, default_root] {
            for provider in crate::provider::Provider::ALL {
                let path = root.join(provider.accounts_dir());
                let parent = match open(&path) {
                    Ok(parent) => parent,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(_) => return Err(UNVERIFIED.into()),
                };
                let path = final_path(&parent.file)?;
                match fs::read_dir(verbatim(&path)) {
                    Ok(entries) => {
                        for entry in entries {
                            policy.step()?;
                            let entry = entry.map_err(|_| UNVERIFIED)?;
                            let meta = entry.metadata().map_err(|_| UNVERIFIED)?;
                            if meta.is_dir() || reparse(&meta) {
                                protected.push((path.join(entry.file_name()), ProtectedFolder::Accounts));
                            }
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => return Err(UNVERIFIED.into()),
                }
            }
            protected.push((root, ProtectedFolder::Accounts));
        }
        protected.extend(
            crate::pty::manager()
                .known_account_paths()
                .into_iter()
                .chain(crate::background::known_account_paths())
                .chain(crate::agents::known_account_paths())
                .map(|path| (path, ProtectedFolder::Accounts)),
        );
        protected.sort_unstable();
        protected.dedup_by(|a, b| a.0 == b.0);
        for (path, folder) in protected {
            policy.step()?;
            policy.protected.push((protection_path(&path)?, folder));
        }
        Ok(policy)
    }

    fn new(protected: Vec<(PathBuf, ProtectedFolder)>) -> Self {
        // The sidecar drops a stalled check. Bound walks before exhausting its
        // heartbeat so an oversized directory cannot take approvals offline.
        Self { protected, deadline: Instant::now() + Duration::from_secs(4), entries_left: 150_000 }
    }

    pub fn grant_folder(&self, source: &str) -> Result<String, String> {
        let (path, file) = self.source(source)?;
        if !file.file.metadata().map_err(|_| UNVERIFIED)?.is_dir() {
            return Err("Choose a Windows folder to grant read access.".into());
        }
        path.into_os_string().into_string().map_err(|_| UNVERIFIED.into())
    }

    pub fn resolve(&mut self, bind: &Bind, folders: &[String]) -> Result<Resolved, String> {
        let (path, file) = self.source(&bind.source)?;
        let directory = file.file.metadata().map_err(|_| UNVERIFIED)?.is_dir();
        let source = identity(&path, &file, bind.read_only)?;
        if directory {
            self.check_tree(&path, file)?;
        } else if !Dir::single_link(&file.file).map_err(|_| UNVERIFIED)? {
            return Err("A host file bind must have only one hard link.".into());
        }
        let granted = bind.read_only && folders.iter().any(|id| id == &source.identity || source.parents.contains(id));
        let remember = if directory { Some(path.as_path()) } else { path.parent() };
        let remember_folder = (bind.read_only && !granted)
            .then(|| remember.and_then(Path::to_str).and_then(|folder| self.grant_folder(folder).ok()))
            .flatten();
        Ok(Resolved { source, granted, remember_folder })
    }

    fn source(&self, source: &str) -> Result<(PathBuf, OpenPath), String> {
        let source =
            host_bind::windows_source(source).ok_or_else(|| if drive_root(Path::new(source)) { DRIVE_ROOT } else { UNVERIFIED })?;
        let source = Path::new(&source);
        self.check_private(source, false)?;
        let file = open(source).map_err(|_| UNVERIFIED)?;
        let path = final_path(&file.file)?;
        if host_bind::windows_source(path.to_str().ok_or(UNVERIFIED)?).is_none() {
            return Err(
                if drive_root(&path) { DRIVE_ROOT } else { "The folder resolves to a Windows path Docker cannot share safely." }.into()
            );
        }
        self.check_private(&path, false)?;
        Ok((path, file))
    }

    fn check_private(&self, path: &Path, include_ancestors: bool) -> Result<(), String> {
        let test_accounts = path
            .iter()
            .zip(path.iter().skip(1))
            .any(|(a, b)| a.eq_ignore_ascii_case(OsStr::new("test-build")) && b.eq_ignore_ascii_case(OsStr::new("accounts")));
        if test_accounts {
            return Err(ProtectedFolder::TestAccounts.reason().into());
        }
        let protected = self
            .protected
            .iter()
            .filter(|(root, _)| below(path, root) || (include_ancestors && below(root, path)))
            .max_by_key(|(root, _)| root.components().count());
        match protected {
            Some((_, folder)) => Err(folder.reason().into()),
            None => Ok(()),
        }
    }

    fn step(&mut self) -> Result<(), String> {
        self.entries_left = self.entries_left.checked_sub(1).ok_or(TOO_LARGE)?;
        if Instant::now() >= self.deadline {
            return Err(TOO_LARGE.into());
        }
        Ok(())
    }

    fn check_tree(&mut self, root: &Path, root_open: OpenPath) -> Result<(), String> {
        self.check_private(root, true)?;
        let mut dirs = vec![root.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            self.step()?;
            let opened = if dir == root { None } else { Some(open(&dir).map_err(|_| UNVERIFIED)?) };
            let held = opened.as_ref().unwrap_or(&root_open);
            if final_path(&held.file)? != dir {
                return Err(UNVERIFIED.into());
            }
            for entry in fs::read_dir(verbatim(&dir)).map_err(|_| UNVERIFIED)? {
                self.step()?;
                let entry = entry.map_err(|_| UNVERIFIED)?;
                let meta = entry.metadata().map_err(|_| UNVERIFIED)?;
                if reparse(&meta) {
                    let name = entry.file_name();
                    let link = Dir::host_path_component(&held.file, name.to_str().ok_or(UNVERIFIED)?, false).map_err(|_| UNVERIFIED)?;
                    if !reparse(&link.metadata().map_err(|_| UNVERIFIED)?) {
                        return Err(UNVERIFIED.into());
                    }
                    let link = local_target(&dir, &fs::read_link(entry.path()).map_err(|_| UNVERIFIED)?).map_err(|_| UNVERIFIED)?;
                    let target = final_path(&open(&link).map_err(|_| UNVERIFIED)?.file)?;
                    self.check_private(&target, true)?;
                    // Inside links reach only entries this same walk checks.
                    if !target.starts_with(root) {
                        return Err("A link inside the bind points outside its Windows folder.".into());
                    }
                } else if meta.is_dir() {
                    let path = dir.join(entry.file_name());
                    if entry.file_name().eq_ignore_ascii_case(OsStr::new("accounts")) {
                        self.check_private(&path, false)?;
                    }
                    dirs.push(path);
                }
            }
        }
        Ok(())
    }
}

fn drive_root(path: &Path) -> bool {
    path.is_absolute()
        && path.parent().is_none()
        && matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

struct OpenPath {
    file: File,
    parents: Vec<File>,
    redirected: bool,
}

fn identity(path: &Path, file: &OpenPath, read_only: bool) -> Result<Source, String> {
    let id = |file: &File| Dir::file_id(file).map_err(|_| UNVERIFIED.to_owned());
    Ok(Source {
        path: path.to_str().ok_or(UNVERIFIED)?.into(),
        read_only,
        identity: id(&file.file)?,
        parents: file.parents.iter().map(id).collect::<Result<_, _>>()?,
    })
}

fn open(path: &Path) -> io::Result<OpenPath> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let path = path.to_str().ok_or_else(invalid)?;
    let mut path = PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(path));
    for hop in 0..=16 {
        if !volume::local_drive(&path) {
            return Err(invalid());
        }
        let root = path.ancestors().last().ok_or_else(invalid)?;
        let drive = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0 | FILE_TRAVERSE.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(root)?;
        let mut parents = vec![drive];
        let mut walked = root.to_path_buf();
        let mut steps = path.strip_prefix(root).map_err(|_| invalid())?.components().peekable();
        let mut redirected = None;
        while let Some(Component::Normal(name)) = steps.next() {
            let parent = parents.last().unwrap();
            let name = name.to_str().ok_or_else(invalid)?;
            let has_child = steps.peek().is_some();
            let file = Dir::host_path_component(parent, name, has_child)?;
            let meta = file.metadata()?;
            if reparse(&meta) {
                // Every parent and the link itself are held against writes
                // and deletion. Read the link without opening its target.
                let link = fs::read_link(verbatim(&walked.join(name)))?;
                let mut target = local_target(&walked, &link)?;
                target.extend(steps);
                redirected = Some(target);
                break;
            }
            if has_child && !meta.is_dir() {
                return Err(invalid());
            }
            walked.push(name);
            // FILE_TRAVERSE means FILE_EXECUTE on a regular file. Only a
            // directory used as the root of further traversal needs it.
            if meta.is_dir() && !has_child {
                parents.push(Dir::host_path_component(parent, name, true)?);
            } else {
                parents.push(file);
            }
        }
        match redirected {
            Some(target) => path = target,
            None if walked == path => return Ok(OpenPath { file: parents.pop().unwrap(), parents, redirected: hop != 0 }),
            None => return Err(invalid()),
        }
    }
    Err(invalid())
}

fn verbatim(path: &Path) -> PathBuf {
    let mut exact = OsString::from(r"\\?\");
    exact.push(path);
    exact.into()
}

fn local_target(parent: &Path, link: &Path) -> io::Result<PathBuf> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let link = match link.components().next() {
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::VerbatimDisk(_)) => {
            Path::new(link.to_str().and_then(|path| path.strip_prefix(r"\\?\")).ok_or_else(invalid)?)
        }
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)) && link.is_absolute() => link,
        Some(Component::Prefix(_) | Component::RootDir) | None => return Err(invalid()),
        _ => link,
    };
    let mut path = if link.is_absolute() { PathBuf::new() } else { parent.to_path_buf() };
    let mut descended = link.is_absolute();
    for step in link.components() {
        match step {
            Component::ParentDir if descended || !path.pop() => return Err(invalid()),
            Component::ParentDir | Component::CurDir => {}
            Component::Normal(name) => {
                if name.to_str().is_none_or(|name| name.ends_with(['.', ' ']) || name.contains(':')) {
                    return Err(invalid());
                }
                descended = true;
                path.push(step);
            }
            _ => path.push(step),
        }
    }
    if !volume::local_drive(&path) {
        return Err(invalid());
    }
    Ok(path)
}

fn final_path(file: &File) -> Result<PathBuf, String> {
    let path = volume::final_path(file).map_err(|_| UNVERIFIED)?;
    let dos = path.strip_prefix(r"\\?\").ok_or(UNVERIFIED)?;
    let path = PathBuf::from(dos);
    if !volume::local_drive(&path) || reparse(&file.metadata().map_err(|_| UNVERIFIED)?) {
        return Err(UNVERIFIED.into());
    }
    Ok(path)
}

fn protection_path(path: &Path) -> Result<PathBuf, String> {
    match open(path) {
        Ok(file) => final_path(&file.file),
        // The default accounts folder may not have been created. Keep its
        // intended location protected even if an existing parent is an alias.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let parent = protection_path(path.parent().ok_or(UNVERIFIED)?)?;
            Ok(parent.join(path.file_name().ok_or(UNVERIFIED)?))
        }
        Err(_) => Err(UNVERIFIED.into()),
    }
}

fn reparse(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

fn below(path: &Path, root: &Path) -> bool {
    let mut parts = path.components();
    root.components().all(|part| {
        parts.next().is_some_and(|candidate| {
            use std::os::windows::ffi::OsStrExt;
            let a: Vec<_> = part.as_os_str().encode_wide().collect();
            let b: Vec<_> = candidate.as_os_str().encode_wide().collect();
            // SAFETY: both UTF-16 slices are live for the duration of the call.
            unsafe { CompareStringOrdinal(&a, &b, true) == CSTR_EQUAL }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_knows_each_refusal_of_a_folder_by_its_words() {
        for folder in [ProtectedFolder::Profile, ProtectedFolder::LunaData, ProtectedFolder::Accounts, ProtectedFolder::TestAccounts] {
            assert!(luna_window::panels::refusal(folder.reason()), "{}", folder.reason());
        }
        assert!(luna_window::panels::refusal(DRIVE_ROOT));
        assert!(!luna_window::panels::refusal(UNVERIFIED), "a check that failed is for someone to look into");
    }

    #[test]
    fn host_read_refusals_name_only_the_protected_folder_category() {
        let mut policy = Policy::new(vec![
            (PathBuf::from(r"E:\fixture\profile"), ProtectedFolder::Profile),
            (PathBuf::from(r"E:\fixture\profile\luna"), ProtectedFolder::LunaData),
        ]);
        for (picked, folder) in [
            (r"E:\fixture\profile\pictures", ProtectedFolder::Profile),
            (r"E:\fixture\profile\luna\settings", ProtectedFolder::LunaData),
            (r"E:\fixture\test-build\accounts", ProtectedFolder::TestAccounts),
        ] {
            assert_eq!(policy.grant_folder(picked).unwrap_err(), folder.reason());
            assert!(policy.resolve_probe_binds(&[bind(Path::new(picked), true)], &[]).unwrap_err().blocked_by.is_none());
        }
        assert_eq!(policy.grant_folder(r"E:\").unwrap_err(), DRIVE_ROOT);
        assert!(policy.resolve_probe_binds(&[bind(Path::new(r"E:\"), true)], &[]).unwrap_err().blocked_by.is_none());
    }

    fn bind(path: &Path, read_only: bool) -> Bind {
        Bind { source: path.to_str().unwrap().into(), read_only }
    }

    fn junction(path: &Path, target: &Path) {
        let output = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(path).arg(target).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }

    #[test]
    fn host_read_refuses_unc_and_device_link_targets_before_opening_them() {
        let parent = Path::new(r"C:\project\here");
        for target in [
            r"\\server\share\folder",
            r"\\?\UNC\server\share\folder",
            r"\\.\PIPE\app",
            r"C:relative",
            r"\rooted",
            r"C:\folder.",
            r"dir\..\other",
        ] {
            assert!(local_target(parent, Path::new(target)).is_err(), "{target}");
        }
    }

    #[test]
    fn host_read_mounts_resolve_junctions_before_matching_and_refuse_protected_paths() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        let work = base.join("Saved Project Folder");
        let private = base.join("Private Account Folder");
        let sibling = base.join("Saved Project Folder - other");
        let test_accounts = base.join(r"test-build\accounts");
        for path in [&work, &private, &sibling, &test_accounts] {
            fs::create_dir_all(path).unwrap();
        }
        let fixture = work.join("fixture.txt");
        fs::write(&fixture, "test").unwrap();
        let private = protection_path(&private).unwrap();
        let work = protection_path(&work).unwrap();
        let saved = folder_ids(&[work.to_str().unwrap().to_ascii_uppercase()]);
        assert_eq!(saved.len(), 1);
        let mut policy = Policy::new(vec![(private.clone(), ProtectedFolder::Accounts)]);

        let alias = base.join("alias");
        junction(&alias, &work);
        let public = policy.resolve(&bind(&alias.join("fixture.txt"), true), &saved).unwrap();
        assert!(public.granted);
        assert_eq!(public.source.path, work.join("fixture.txt").to_str().unwrap());
        assert!(public.remember_folder.is_none());
        if let Some(short) = crate::checkout::short_alias(&work) {
            assert!(policy.resolve(&bind(&short, true), &saved).unwrap().granted);
        }
        assert!(!policy.resolve(&bind(&sibling, true), &saved).unwrap().granted);
        assert!(!policy.resolve(&bind(&fixture, false), &saved).unwrap().granted);
        assert!(policy.resolve(&bind(&fixture, false), &saved).unwrap().remember_folder.is_none());
        assert_eq!(policy.resolve(&bind(&fixture, true), &[]).unwrap().remember_folder.as_deref(), work.to_str());

        fs::remove_dir(&alias).unwrap();
        junction(&alias, &private);
        let reason = policy.grant_folder(alias.to_str().unwrap()).unwrap_err();
        assert_eq!(reason, ProtectedFolder::Accounts.reason());
        assert!(!reason.contains(private.to_str().unwrap()));
        assert!(policy.resolve(&bind(&alias, true), &saved).is_err());
        fs::remove_dir(&alias).unwrap();
        assert!(policy.resolve(&bind(&private, false), &saved).is_err());
        assert!(policy.resolve(&bind(base, true), &saved).is_err());
        assert!(policy.resolve(&bind(&test_accounts, true), &saved).is_err());
        assert!(policy.resolve(&bind(test_accounts.parent().unwrap(), true), &saved).is_err());
        assert!(policy.resolve(&bind(base.ancestors().last().unwrap(), true), &saved).is_err());

        let nested = work.join("secrets");
        junction(&nested, &private);
        assert!(policy.resolve(&bind(&work, true), &saved).is_err());
        fs::remove_dir(&nested).unwrap();
        assert!(policy.resolve(&bind(&work, true), &saved).unwrap().granted);
    }

    #[test]
    fn host_read_refuses_direct_hard_links_but_does_not_scan_for_them_in_directories() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.txt");
        fs::write(&first, "fixture").unwrap();
        let mut policy = Policy::new(Vec::new());
        assert!(policy.resolve(&bind(&first, true), &[]).is_ok());
        let alias = dir.path().join("alias.txt");
        fs::hard_link(&first, &alias).unwrap();
        assert!(policy.resolve(&bind(&first, true), &[]).is_err());
        assert!(policy.resolve(&bind(&alias, false), &[]).is_err());
        assert!(policy.resolve(&bind(dir.path(), true), &[]).is_ok());
    }

    #[test]
    fn host_read_recheck_detects_a_replaced_file_at_its_original_path() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("fixture.txt");
        fs::write(&fixture, "original").unwrap();
        let bind = bind(&fixture, true);
        let check = || Policy::new(Vec::new()).resolve(&bind, &[]).unwrap().source;
        let original = check();
        assert_eq!(check(), original);
        fs::rename(&fixture, dir.path().join("original.txt")).unwrap();
        fs::write(&fixture, "replacement").unwrap();
        let replaced = check();
        assert_eq!(replaced.path, original.path);
        assert_ne!(replaced.identity, original.identity);
    }

    #[test]
    fn host_read_reservations_prevent_overlapping_creates_in_other_environments() {
        let a = super::super::driver::test_creation_entry("first");
        let mut b = super::super::driver::test_creation_entry("second");
        b.record.engine_id = a.record.engine_id.clone();
        let src = |path: &str, id: &str, read_only| Source { path: path.into(), identity: id.into(), parents: vec![], read_only };
        let read = src(r"E:\project\data", "data", true);
        let write = src(r"E:\project", "work", false);
        for (first, second) in [(read.clone(), write.clone()), (write, read)] {
            let mut rows = BindReservations::new();
            reserve(&mut rows, &a, "first", vec![first], &[], |_| false, 1).unwrap();
            assert!(reserve(&mut rows, &b, "second", vec![second.clone()], &[], |_| false, 2).is_err());
            rows.get_mut("first").unwrap().observed = true;
            reserve(&mut rows, &b, "second", vec![second], &[], |_| false, 3).unwrap();
            assert!(!rows.contains_key("first"));
        }
    }

    /// A read-only source whose row takes about `bytes` of the registry.
    fn sized(bytes: usize) -> Vec<Source> {
        vec![Source { path: format!(r"E:\{}", "f".repeat(bytes)), identity: "folder".into(), parents: vec![], read_only: true }]
    }

    /// Reserves for `entry` until it is refused, and says why and how many
    /// rows it got.
    fn fill(rows: &mut BindReservations, entry: &Entry, bytes: usize) -> (Option<Full>, usize) {
        for i in 0.. {
            let id = format!("{}-{i}", entry.record.id.as_str());
            if let Err(why) = reserve(rows, entry, &id, sized(bytes), &[], |_| false, 1) {
                assert!(why.blocked_by.is_none());
                return (why.full, i);
            }
        }
        unreachable!()
    }

    #[test]
    fn host_read_reservations_of_one_environment_are_limited_and_leave_the_others_theirs() {
        let a = super::super::driver::test_creation_entry("first");
        let b = super::super::driver::test_creation_entry("second");
        for bytes in [1, 4000] {
            let mut rows = BindReservations::new();
            let (why, count) = fill(&mut rows, &a, bytes);
            assert_eq!(why, Some(Full::Environment));
            assert_eq!(count == OWN_ROWS, bytes == 1);
            assert!(serde_json::to_vec(&rows).unwrap().len() <= OWN_BYTES + 2);
            // A refusal keeps every row, and the other has its whole share.
            assert_eq!(rows.len(), count);
            assert_eq!(fill(&mut rows, &b, bytes), (Some(Full::Environment), count));
            // One container less is room for one more.
            let id = format!("{}-0", a.record.id.as_str());
            rows.get_mut(&id).unwrap().observed = true;
            reserve(&mut rows, &a, "next", sized(bytes), &[], |_| false, 1).unwrap();
            assert!(!rows.contains_key(&id));
        }
    }

    #[test]
    fn host_read_reservations_of_all_environments_leave_room_for_updates_and_removals() {
        use super::super::store::Target;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let entries = (0..24).map(|i| super::super::driver::test_creation_entry(&format!("env-{i}"))).collect::<Vec<_>>();
        for entry in &entries {
            drop(Target::insert(root, entry.clone()).unwrap());
        }
        let mut rows = BindReservations::new();
        let why = entries.iter().map(|entry| fill(&mut rows, entry, 4000).0).find(|why| *why != Some(Full::Environment));
        assert_eq!(why, Some(Some(Full::Shared)));
        assert!(serde_json::to_vec(&rows).unwrap().len() <= ALL_BYTES + 2);
        Store::write_bind_reservations(root, rows).unwrap();
        for entry in &entries {
            let mut target = Target::open(root, &entry.record.id).unwrap();
            target.entry.core_hash = "e".repeat(64);
            target.save().unwrap();
        }
        Target::open(root, &entries[0].record.id).unwrap().remove().unwrap();
        drop(Target::insert(root, super::super::driver::test_creation_entry("late")).unwrap());
    }

    #[test]
    fn host_read_a_registry_past_the_limits_loads_whole_and_only_shrinks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let a = super::super::driver::test_creation_entry("first");
        let b = super::super::driver::test_creation_entry("second");
        let row = |entry: &Entry| BindReservation {
            engine: entry.record.engine_id.clone(),
            environment: entry.record.id.as_str().into(),
            observed: false,
            created: 1,
            sources: sized(200),
        };
        let mut old = BindReservations::new();
        for i in 0..OWN_ROWS + 100 {
            old.insert(format!("{i:032x}"), row(&a));
        }
        Store::write_bind_reservations(root, old).unwrap();
        let mut rows = Store::bind_reservations(root).unwrap();
        assert_eq!(rows.len(), OWN_ROWS + 100);
        assert_eq!(reserve(&mut rows, &a, "own", sized(1), &[], |_| false, 1).unwrap_err().full, Some(Full::Environment));
        reserve(&mut rows, &b, "other", sized(1), &[], |_| false, 1).unwrap();
        rows.remove(&format!("{:032x}", 0));
        Store::write_bind_reservations(root, rows).unwrap();
        assert_eq!(Store::bind_reservations(root).unwrap().len(), OWN_ROWS + 100);
    }

    #[test]
    fn host_read_rows_of_a_former_engine_go_with_their_environment() {
        let mut old = super::super::driver::test_creation_entry("old");
        old.record.engine_id = "former".into();
        let mut kept = super::super::driver::test_creation_entry("kept");
        kept.record.engine_id = "former".into();
        let new = super::super::driver::test_creation_entry("new");
        let removed = |id: &str| id == old.record.id.as_str();
        let grace = host_bind::RESERVATION_GRACE_SECS;
        let write = Source { path: r"E:\data".into(), identity: "data".into(), parents: vec![], read_only: false };
        let mut rows = BindReservations::new();
        rows.insert("gone".into(), reservation(&old, vec![write.clone()], 1));
        rows.get_mut("gone").unwrap().observed = true;
        rows.insert("kept".into(), reservation(&kept, sized(1), 1));
        reserve(&mut rows, &new, "early", sized(1), &[], removed, grace).unwrap();
        assert!(rows.contains_key("gone"));
        reserve(&mut rows, &new, "late", sized(1), &[], removed, grace + 1).unwrap();
        assert_eq!(rows.keys().map(String::as_str).collect::<Vec<_>>(), ["early", "kept", "late"]);

        // The former engine is back, with the container and without its row.
        let dir = tempfile::tempdir().unwrap();
        let path = final_path(&open(dir.path()).unwrap().file).unwrap();
        let container = [BindContainer {
            id: "c".repeat(64),
            labels: serde_json::json!({(host_bind::STAMP):"gone",(host_bind::WORKLOAD):old.record.id}),
            mounts: serde_json::json!([{"Type":"bind","Source":path.to_str().unwrap(),"RW":true}]),
        }];
        let read = identity(&path, &open(&path).unwrap(), true).unwrap();
        let why = reserve(&mut rows, &kept, "again", vec![read], &container, removed, grace + 1).unwrap_err();
        assert!(why.full.is_none() && why.blocked_by.is_none() && !rows.contains_key("again"));
    }

    #[test]
    fn host_read_a_full_environment_is_told_at_the_check_and_rows_that_are_over_leave_the_registry() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let a = super::super::driver::test_creation_entry("first");
        drop(super::super::store::Target::insert(root, a.clone()).unwrap());
        let mut rows = BindReservations::new();
        let (_, count) = fill(&mut rows, &a, 1);
        let count_now = || Store::bind_reservations(root).unwrap().len();
        Store::write_bind_reservations(root, rows).unwrap();
        for keep in [false, true] {
            assert_eq!(admit(root, &a, "new", sized(1), keep, &[], 1).unwrap_err().full, Some(Full::Environment));
            assert_eq!(count_now(), count);
        }
        // One container is gone. A check takes its row out and adds none.
        let mut rows = Store::bind_reservations(root).unwrap();
        rows.values_mut().next().unwrap().observed = true;
        Store::write_bind_reservations(root, rows).unwrap();
        admit(root, &a, "new", sized(1), false, &[], 1).unwrap();
        assert_eq!(count_now(), count - 1);
        // So does a refused reservation.
        let mut rows = Store::bind_reservations(root).unwrap();
        rows.values_mut().next().unwrap().observed = true;
        Store::write_bind_reservations(root, rows).unwrap();
        let twice = vec![Source { read_only: false, ..sized(1).remove(0) }; 2];
        assert!(admit(root, &a, "new", twice, true, &[], 1).is_err());
        assert_eq!(count_now(), count - 2);
    }

    #[test]
    fn host_read_retires_an_uncertain_bind_from_a_removed_environment_only_if_absent() {
        let a = super::super::driver::test_creation_entry("first");
        let mut b = super::super::driver::test_creation_entry("second");
        b.record.engine_id = a.record.engine_id.clone();
        let mut rows = BindReservations::new();
        let source = Source { path: r"E:\test".into(), identity: "folder".into(), parents: vec![], read_only: false };
        let active = |_: &str| false;
        reserve(&mut rows, &a, "first", vec![source.clone()], &[], active, 1).unwrap();
        let removed = |id: &str| id == a.record.id.as_str();
        let grace = host_bind::RESERVATION_GRACE_SECS;
        assert!(reserve(&mut rows, &b, "second", vec![source.clone()], &[], removed, grace).is_err());
        let started = [BindContainer {
            id: "c".repeat(64),
            labels: serde_json::json!({(host_bind::STAMP):"first",(host_bind::WORKLOAD):a.record.id}),
            mounts: serde_json::json!([]),
        }];
        assert!(reserve(&mut rows, &b, "second", vec![source.clone()], &started, removed, grace + 1).is_err());
        reserve(&mut rows, &b, "second", vec![source], &[], removed, grace + 1).unwrap();
        assert!(!rows.contains_key("first"));
    }

    #[test]
    fn host_read_reconciles_old_missing_receipts_for_only_the_current_sidecar() {
        let a = super::super::driver::test_creation_entry("first");
        let mut b = super::super::driver::test_creation_entry("second");
        b.record.engine_id = a.record.engine_id.clone();
        let mut rows = BindReservations::new();
        for (i, id, entry, created) in
            [(1, "missing", &a, 1), (2, "present", &a, 1), (3, "pending", &a, 1), (4, "young", &a, 2), (5, "foreign", &b, 1)]
        {
            let source = Source { path: format!(r"E:\folder{i}"), identity: i.to_string(), parents: vec![], read_only: true };
            reserve(&mut rows, entry, id, vec![source], &[], |_| false, created).unwrap();
        }
        let present = [BindContainer {
            id: "c".repeat(64),
            labels: serde_json::json!({(host_bind::STAMP):"present",(host_bind::WORKLOAD):a.record.id}),
            mounts: serde_json::json!([]),
        }];
        let absent = ["missing", "present", "young", "foreign"].into_iter().map(str::to_owned).collect();
        assert!(retire_missing(&mut rows, &a, host_bind::RESERVATION_GRACE_SECS + 1, &absent, &present));
        assert_eq!(rows.keys().map(String::as_str).collect::<Vec<_>>(), ["foreign", "pending", "present", "young"]);
    }

    #[test]
    fn host_read_names_the_container_with_an_unverifiable_existing_bind() {
        let entry = super::super::driver::test_creation_entry("test");
        let id = "c".repeat(64);
        let inventory = [BindContainer {
            id: id.clone(),
            labels: serde_json::json!({}),
            mounts: serde_json::json!([{"Type":"bind","Source":"/unmapped","RW":true}]),
        }];
        let source = Source { path: r"E:\test".into(), identity: "fixture".into(), parents: vec![], read_only: true };
        let failure = reserve(&mut BindReservations::new(), &entry, "new", vec![source], &inventory, |_| false, 1).unwrap_err();
        assert_eq!(failure.blocked_by, Some(id));
    }
}
