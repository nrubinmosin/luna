use super::{
    driver::lifecycle::fingerprint,
    store::{Entry, Grants, Store},
    EnvironmentId,
};
use crate::{desktop::volume, held::Dir};
use luna_docker_proxy::host_bind::{self, Bind, Resolved};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::{Duration, Instant};
use windows::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_TRAVERSE,
};

const PRIVATE: &str = "The bind would expose a private Windows folder.";
const UNVERIFIED: &str = "Luna could not verify the Windows path.";
const TOO_LARGE: &str = "Luna could not check all entries in the Windows folder.";

pub(super) fn probe(id: &EnvironmentId, binds: &[Bind]) -> Result<Vec<Resolved>, String> {
    let mut grants = Store::grants(&crate::paths::data_dir())?;
    let folders = grants.remove(id.as_str()).unwrap_or_default().host_read;
    let mut policy = Policy::current()?;
    binds.iter().map(|bind| policy.resolve(bind, &folders)).collect()
}

pub(super) fn edit(id: &EnvironmentId, path: String, add: bool) -> Result<(), String> {
    let root = crate::paths::data_dir();
    if add {
        let folder = Policy::current()?.grant_folder(&path)?;
        Store::edit_grants(&root, id, |_| true, |grants| add_folders(grants, [folder]))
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

pub(super) fn remember(entry: &Entry, folders: &[String]) -> Result<(), String> {
    let policy = Policy::current()?;
    let folders = folders
        .iter()
        .map(|folder| policy.grant_folder(folder).and_then(|path| if path == *folder { Ok(path) } else { Err(UNVERIFIED.into()) }))
        .collect::<Result<Vec<_>, _>>()?;
    let receipt = fingerprint(entry);
    Store::edit_grants(
        &crate::paths::data_dir(),
        &entry.record.id,
        |current| fingerprint(current) == receipt,
        |grants| add_folders(grants, folders),
    )
}

fn add_folders(grants: &mut Grants, folders: impl IntoIterator<Item = String>) -> Result<(), String> {
    grants.host_read.extend(folders);
    grants.host_read.sort_unstable();
    grants.host_read.dedup();
    if grants.host_read.len() > 128 {
        return Err("This environment already has the maximum of 128 host-read folders.".into());
    }
    Ok(())
}

pub(super) struct Policy {
    protected: Vec<PathBuf>,
    deadline: Instant,
    entries_left: usize,
}

impl Policy {
    pub fn current() -> Result<Self, String> {
        let mut policy = Self::new(Vec::new());
        let data = crate::paths::data_dir();
        let account_root = crate::accounts::accounts_root()?;
        let default_root = crate::accounts::default_accounts_root()?;
        let mut protected = vec![dirs::home_dir().ok_or("The Windows user profile is unavailable.")?, data.clone(), data.join("accounts")];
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
                                protected.push(path.join(entry.file_name()));
                            }
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => return Err(UNVERIFIED.into()),
                }
            }
            protected.push(root);
        }
        protected.extend(crate::pty::manager().known_account_paths());
        protected.extend(crate::background::known_account_paths());
        protected.extend(crate::agents::known_account_paths());
        protected.sort_unstable();
        protected.dedup();
        for path in protected {
            policy.step()?;
            policy.protected.push(protection_path(&path)?);
        }
        Ok(policy)
    }

    fn new(protected: Vec<PathBuf>) -> Self {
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
        if directory {
            self.check_tree(&path, file)?;
        }
        let granted = bind.read_only && folders.iter().any(|folder| path.starts_with(folder));
        let remember = if directory { Some(path.as_path()) } else { path.parent() };
        let remember_folder = (bind.read_only && !granted)
            .then(|| remember.and_then(Path::to_str).and_then(|folder| self.grant_folder(folder).ok()))
            .flatten();
        Ok(Resolved { path: path.into_os_string().into_string().map_err(|_| UNVERIFIED)?, granted, remember_folder })
    }

    fn source(&self, source: &str) -> Result<(PathBuf, OpenPath), String> {
        let source = host_bind::windows_source(source).ok_or(UNVERIFIED)?;
        let source = Path::new(&source);
        self.check_private(source, false)?;
        let file = open(source).map_err(|_| UNVERIFIED)?;
        let path = final_path(&file.file)?;
        if host_bind::windows_source(path.to_str().ok_or(UNVERIFIED)?).is_none() {
            return Err(PRIVATE.into());
        }
        self.check_private(&path, false)?;
        Ok((path, file))
    }

    fn check_private(&self, path: &Path, include_ancestors: bool) -> Result<(), String> {
        let test_accounts = path
            .iter()
            .zip(path.iter().skip(1))
            .any(|(a, b)| a.eq_ignore_ascii_case(OsStr::new("test-build")) && b.eq_ignore_ascii_case(OsStr::new("accounts")));
        if test_accounts || self.protected.iter().any(|root| below(path, root) || (include_ancestors && below(root, path))) {
            Err(PRIVATE.into())
        } else {
            Ok(())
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

struct OpenPath {
    file: File,
    _parents: Vec<File>,
}

fn open(path: &Path) -> io::Result<OpenPath> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let path = path.to_str().ok_or_else(invalid)?;
    let mut path = PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(path));
    for _ in 0..=16 {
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
            None if walked == path => return Ok(OpenPath { file: parents.pop().unwrap(), _parents: parents }),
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
        let saved = vec![work.to_str().unwrap().to_owned()];
        let mut policy = Policy::new(vec![private.clone()]);

        let alias = base.join("alias");
        junction(&alias, &work);
        let public = policy.resolve(&bind(&alias.join("fixture.txt"), true), &saved).unwrap();
        assert!(public.granted);
        assert_eq!(public.path, work.join("fixture.txt").to_str().unwrap());
        assert!(public.remember_folder.is_none());
        if let Some(short) = crate::checkout::short_alias(&work) {
            assert!(policy.resolve(&bind(&short, true), &saved).unwrap().granted);
        }
        assert!(!policy.resolve(&bind(&sibling, true), &saved).unwrap().granted);
        assert!(!policy.resolve(&bind(&fixture, false), &saved).unwrap().granted);
        assert!(policy.resolve(&bind(&fixture, false), &saved).unwrap().remember_folder.is_none());
        assert_eq!(policy.resolve(&bind(&fixture, true), &[]).unwrap().remember_folder, Some(saved[0].clone()));

        fs::remove_dir(&alias).unwrap();
        junction(&alias, &private);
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
}
