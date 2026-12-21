//! Both sides use the same schema and path walk. No submitted path is
//! passed to the OS as anything but one checked name on a held parent.
use super::*;

const FILE_LIMIT: &str = "File exceeds the 1 MiB Library limit.";

pub(super) fn folder(dir: &Dir, name: &str, make: bool) -> Result<Option<Dir>> {
    let Some(child) = dir.child_dir(name, make)? else { return Ok(None) };
    if !dir.same_device(&child)? {
        return Err(INVALID.into());
    }
    Ok(Some(child))
}

fn read(dir: &Dir, name: &str, cap: usize) -> Result<Option<Vec<u8>>> {
    let Some(file) = dir.open_file(name)? else { return Ok(None) };
    if !Dir::single_link(&file)? {
        return Err(INVALID.into());
    }
    if file.metadata()?.len() > cap as u64 {
        return Err(FILE_LIMIT.into());
    }
    let modified = file.metadata()?.modified()?;
    let mut bytes = Vec::new();
    (&file).take(cap as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > cap
        || file.metadata()?.modified()? != modified
        || file.metadata()?.len() != bytes.len() as u64
        || Dir::file_id(&dir.open_file(name)?.ok_or(CHANGED)?)? != Dir::file_id(&file)?
    {
        return Err(CHANGED.into());
    }
    Ok(Some(bytes))
}
fn sync(dir: &Dir) -> Result<()> {
    #[cfg(unix)]
    dir.sync()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}
fn create(dir: &Dir, name: &str, bytes: &[u8]) -> Result<std::fs::File> {
    let mut file = dir.create_new(name, true)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(file)
}

pub(super) struct Vault(Dir);
impl Vault {
    #[cfg(target_os = "linux")]
    pub fn for_export(data: &Dir) -> Result<Option<Self>> {
        let Some(dir) = folder(data, "library-conflicts", false)? else { return Ok(None) };
        let vault = Self(dir);
        if vault.has_intent()? {
            return Err(CHANGED.into());
        }
        Ok(Some(vault))
    }
    pub fn existing(dirs: &Dirs) -> Result<Option<Self>> {
        let parent = Dir::open_itself(&dirs.data)?;
        Ok(folder(&parent, "library-conflicts", false)?.map(Self))
    }
    pub fn prune(&self, live: &BTreeSet<&str>) -> Result<()> {
        // Never sweep the two copies needed to finish an interrupted move.
        if self.has_intent()? {
            return Ok(());
        }
        for (name, kind) in self.0.entries()? {
            if kind == EntryKind::File
                && name.strip_suffix(".json").is_some_and(|stem| {
                    ["pending-", "return-"]
                        .iter()
                        .any(|prefix| stem.strip_prefix(prefix).is_some_and(|id| hex(id, 64) && !live.contains(id)))
                })
            {
                self.0.remove_single_file(&name)?;
            }
        }
        Ok(())
    }
    pub fn open(dirs: &Dirs) -> Result<Self> {
        let parent = Dir::open_itself(&dirs.data)?;
        let root = super::super::open_source(dirs, dirs.is_default)?;
        let a = match &root {
            Some(_) => dirs.root.canonicalize()?,
            None => dirs.root.parent().ok_or(INVALID)?.canonicalize()?.join("library"),
        };
        let b = dirs.data.canonicalize()?.join("library-conflicts");
        if super::super::within(&a, &b) || super::super::within(&b, &a) {
            return Err(INVALID.into());
        }
        let d = folder(&parent, "library-conflicts", true)?.ok_or(INVALID)?;
        if root.as_ref().is_some_and(|r| d.same_directory(r)) {
            return Err(INVALID.into());
        }
        Ok(Self(d))
    }
    pub fn get<T: serde::de::DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        match read(&self.0, key, MAX_WIRE)? {
            None => Ok(T::default()),
            Some(bytes) => Ok(serde_json::from_slice(&bytes)?),
        }
    }

    fn has_intent(&self) -> Result<bool> {
        Ok(self.get::<Option<WriteIntent>>(INTENT)?.is_some() || self.get::<Option<WriteIntent>>(ENVIRONMENT_INTENT)?.is_some())
    }

    pub fn put(&self, key: &str, state: &impl Serialize) -> Result<()> {
        let bytes = serde_json::to_vec(state)?;
        if bytes.len() > MAX_WIRE {
            return Err(INVALID.into());
        }
        let tmp = format!(".luna-{}.tmp", crate::secret::random_hex(16));
        let file = create(&self.0, &tmp, &bytes)?;
        self.0.rename(&self.0, &file, &tmp, key, true)?;
        sync(&self.0)?;
        if read(&self.0, key, MAX_WIRE)?.as_ref() != Some(&bytes) {
            return Err(CHANGED.into());
        }
        Ok(())
    }
    // Only uncommitted inbox copies are sweepable. The hash alone
    // names a permanent archive on either side of the exchange.
    pub fn stage(&self, content: Option<&Content>) -> Result<()> {
        self.store("pending-", content)
    }
    pub fn archive(&self, content: Option<&Content>) -> Result<()> {
        self.store("", content)
    }
    fn store(&self, prefix: &str, content: Option<&Content>) -> Result<()> {
        if let Some(value) = content {
            let key = format!("{prefix}{}.json", hash(value));
            if let Some(bytes) = read(&self.0, &key, MAX_WIRE)? {
                if bytes != serde_json::to_vec(value)? {
                    return Err(INVALID.into());
                }
            } else {
                self.put(&key, value)?;
            }
        }
        Ok(())
    }
    pub fn blob(&self, digest: &str) -> Result<Option<Content>> {
        if digest.is_empty() {
            return Ok(None);
        }
        if !hex(digest, 64) {
            return Err(INVALID.into());
        }
        let bytes = match read(&self.0, &format!("{digest}.json"), MAX_WIRE)? {
            Some(bytes) => bytes,
            None => read(&self.0, &format!("pending-{digest}.json"), MAX_WIRE)?.ok_or(INVALID)?,
        };
        let value: Content = serde_json::from_slice(&bytes)?;
        if hash(&value) != digest {
            return Err(INVALID.into());
        }
        Ok(Some(value))
    }
}

#[derive(Default)]
struct Budget {
    bytes: usize,
    files: usize,
    ignored: bool,
    sizes: Option<BTreeMap<String, u64>>,
    reason: Option<&'static str>,
}
impl Budget {
    fn file(&mut self, dir: &Dir, name: &str, path: &str) -> Result<Option<String>> {
        if let Some(sizes) = &mut self.sizes {
            if sizes.len() >= MAX_FILES {
                return Err(INVALID.into());
            }
            let Some(file) = dir.open_file(name)? else { return Ok(None) };
            if !Dir::single_link(&file)? {
                return Err(INVALID.into());
            }
            sizes.insert(path.into(), file.metadata()?.len());
            return Ok(Some(String::new()));
        }
        let Some(bytes) = read(dir, name, MAX_FILE).inspect_err(|e| {
            self.reason =
                Some(if e.to_string() == FILE_LIMIT { FILE_LIMIT } else { "File could not be read as a regular single-link file." });
        })?
        else {
            return Ok(None);
        };
        self.bytes += bytes.len();
        self.files += 1;
        if self.bytes > MAX_SOURCE || self.files > MAX_FILES {
            self.reason = Some("Item exceeds the Library size or file-count limit.");
            return Err(INVALID.into());
        }
        Ok(Some(STANDARD.encode(bytes)))
    }
    fn walk(&mut self, dir: &Dir, prefix: &str, files: &mut Content) -> Result<()> {
        if prefix.len() > MAX_PATH || prefix.split('/').count() > 32 {
            self.reason = Some("Item path exceeds the Library path limit.");
            return Err(INVALID.into());
        }
        let mut names = BTreeSet::new();
        for (name, kind) in dir.entries()? {
            if name.eq_ignore_ascii_case(".git") || name.ends_with(super::super::TMP_SUFFIX) {
                self.ignored = true;
                continue;
            }
            portable(&name).inspect_err(|_| self.reason = Some("Item has a nonportable file or folder name."))?;
            if !names.insert(name.to_uppercase()) {
                self.reason = Some("Item has conflicting file or folder spellings.");
                return Err(INVALID.into());
            }
            let rel = format!("{prefix}{name}");
            match kind {
                EntryKind::Directory => self.walk(&folder(dir, &name, false)?.ok_or(CHANGED)?, &format!("{rel}/"), files)?,
                EntryKind::File => {
                    let value = self.file(dir, &name, &rel)?.ok_or(CHANGED)?;
                    files.0.insert(rel, value);
                }
                EntryKind::Link => {
                    self.reason = Some("Item contains a link.");
                    return Err(INVALID.into());
                }
            }
        }
        Ok(())
    }
    fn one(&mut self, group: &Dir, key: &str) -> Result<Option<Content>> {
        let (kind, name) = item(key).inspect_err(|_| self.reason = Some("Item has an invalid Library name."))?;
        let mut content = Content::default();
        match kind {
            Kind::Skill => {
                let Some(dir) = folder(group, name, false)? else { return Ok(None) };
                self.walk(&dir, "", &mut content)?;
            }
            Kind::Instructions | Kind::System => {
                let text = if kind == Kind::System {
                    let Some(dir) = folder(group, name, false)? else { return Ok(None) };
                    self.file(&dir, "TEXT.md", "")?
                } else {
                    self.file(group, name, "")?
                };
                let Some(bytes) = text else {
                    // A system folder can hold local metadata after its optional override is removed.
                    if kind == Kind::Instructions {
                        self.reason = Some("Item's text file is missing.");
                    }
                    return Ok(None);
                };
                content.0.insert(String::new(), bytes);
            }
        }
        if self.sizes.is_none() {
            if self.bytes > MAX_ITEM {
                self.reason = Some("Item exceeds the 2 MiB Library limit.");
            } else if kind == Kind::Skill && !content.0.contains_key("SKILL.md") {
                self.reason = Some("Skill is missing SKILL.md.");
            }
            content.checked(key).inspect_err(|_| {
                self.reason.get_or_insert("Item's text or paths failed Library validation.");
            })?;
        } else if kind == Kind::Skill {
            let mut names = Names::default();
            for path in content.0.keys() {
                names.check(path)?;
            }
        }
        Ok(Some(content))
    }
}

pub(super) fn file_sizes(root: &Dir, key: &str) -> Result<BTreeMap<String, u64>> {
    let group = folder(root, category(key)?, false)?.ok_or(INVALID)?;
    let mut budget = Budget { sizes: Some(BTreeMap::new()), ..Default::default() };
    budget.one(&group, key)?;
    Ok(budget.sizes.unwrap_or_default())
}

fn category(key: &str) -> Result<&str> {
    item(key)?;
    Ok(key.split_once('/').ok_or(INVALID)?.0)
}
fn read_one(root: &Dir, key: &str) -> Result<Option<Content>> {
    let Some(group) = folder(root, category(key)?, false)? else { return Ok(None) };
    Budget::default().one(&group, key)
}

#[cfg(any(test, target_os = "linux"))]
pub(super) fn empty_skill(root: &Dir, key: &str) -> Result<bool> {
    let (kind, name) = item(key)?;
    if kind != Kind::Skill {
        return Ok(false);
    }
    let Some(group) = folder(root, "skills", false)? else { return Ok(false) };
    let Some(dir) = folder(&group, name, false)? else { return Ok(false) };
    let mut files = Content::default();
    Budget::default().walk(&dir, "", &mut files)?;
    Ok(files.0.is_empty())
}

#[cfg(any(test, target_os = "linux"))]
pub(super) fn move_item(dirs: &Dirs, root: &Dir, from: &str, to: &str, old: &Content, new: &Content) -> Result<()> {
    let (kind, old_name) = item(from)?;
    let (next_kind, name) = item(to)?;
    if kind != next_kind || kind == Kind::System || read_one(root, from)?.as_ref() != Some(old) || !root.same_directory(&dirs.open_root()?)
    {
        return Err(CHANGED.into());
    }
    let parent = folder(root, category(from)?, false)?.ok_or(CHANGED)?;
    if parent.entries()?.iter().any(|(entry, _)| entry != old_name && entry.to_uppercase() == name.to_uppercase()) {
        return Err(CHANGED.into());
    }
    let dir_id = if kind == Kind::Skill { Some(folder(&parent, old_name, false)?.ok_or(CHANGED)?.id()?) } else { None };
    let rename = |from: &str, to: &str| match &dir_id {
        Some(id) => parent.rename_child_dir(from, to, id),
        None => parent.move_file(from, &parent, to),
    };
    if cfg!(windows) && old_name.to_uppercase() == name.to_uppercase() {
        let tmp = format!(".luna-{}{}", crate::secret::random_hex(16), super::super::TMP_SUFFIX);
        rename(old_name, &tmp)?;
        if let Err(error) = rename(&tmp, name) {
            rename(&tmp, old_name)?;
            return Err(error.into());
        }
    } else {
        rename(old_name, name)?;
    }
    sync(&parent)?;
    patch_item(dirs, root, to, Some(old), Some(new), false, || Ok(()))
}

#[cfg(any(test, target_os = "linux"))]
pub(super) fn patch_item(
    dirs: &Dirs,
    root: &Dir,
    key: &str,
    old: Option<&Content>,
    new: Option<&Content>,
    shell: bool,
    before_write: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let (kind, name) = item(key)?;
    let category = category(key)?;
    let group = folder(root, category, false)?;
    if let Some(group) = &group {
        if new.is_some() && group.entries()?.iter().any(|(entry, _)| entry != name && entry.to_uppercase() == name.to_uppercase()) {
            return Err(
                "The old Library item spelling is still on disk. Move the remaining local files before using the new spelling.".into()
            );
        }
    }
    let actual = if shell && empty_skill(root, key)? { None } else { read_one(root, key)? };
    if actual.as_ref() != old || !root.same_directory(&dirs.open_root()?) {
        return Err(CHANGED.into());
    }
    let empty = Content::default();
    let (before, after) = (&old.unwrap_or(&empty).0, &new.unwrap_or(&empty).0);
    let mut removed: Vec<_> = before.keys().filter(|path| !after.contains_key(*path)).collect();
    let mut written: Vec<_> = after.keys().filter(|path| before.get(*path) != after.get(*path)).collect();
    removed.sort_by_key(|path| path.as_str() == "SKILL.md");
    written.sort_by_key(|path| path.as_str() != "SKILL.md");
    let mut emptied = BTreeSet::new();
    let mut renamed = BTreeSet::new();
    let mut modes: BTreeMap<String, std::fs::Permissions> = BTreeMap::new();
    if kind == Kind::Skill {
        for path in &removed {
            let mut prefix = path.as_str();
            while let Some((parent, _)) = prefix.rsplit_once('/') {
                emptied.insert(parent);
                prefix = parent;
            }
        }
        if let Some(dir) = group.as_ref().map(|group| folder(group, name, false)).transpose()?.flatten() {
            let mut check = PatchPaths {
                removed: removed.iter().map(|path| path.as_str()).collect(),
                emptied: &emptied,
                entries: BTreeMap::new(),
                cleared: BTreeSet::new(),
            };
            for path in written.iter().filter(|path| !before.contains_key(**path)) {
                check.check(&dir, path, "")?;
            }
            renamed = check.cleared;
            #[cfg(unix)]
            {
                let destinations: BTreeSet<_> = written.iter().map(|dest| dest.to_uppercase()).collect();
                for path in &removed {
                    let folded = path.to_uppercase();
                    if destinations.contains(&folded) {
                        let (parent, leaf) = path.rsplit_once('/').unwrap_or(("", path));
                        let dir = patch_parent(&dir, parent, false)?.ok_or(CHANGED)?;
                        let file = dir.open_file(leaf)?.ok_or(CHANGED)?;
                        modes.insert(folded, file.metadata()?.permissions());
                    }
                }
            }
        }
    }
    before_write()?;
    let group = match group {
        Some(group) => group,
        None => folder(root, category, new.is_some())?.ok_or(CHANGED)?,
    };
    let sub = match kind {
        Kind::Skill | Kind::System => Some(folder(&group, name, new.is_some())?.ok_or(CHANGED)?),
        Kind::Instructions => None,
    };
    let item_dir = sub.as_ref().unwrap_or(&group);
    let apply = |path: &str, mode| -> Result<()> {
        let (expected, value) = (before.get(path), after.get(path));
        let (parent, leaf) = match kind {
            Kind::Skill => {
                let (parent, leaf) = path.rsplit_once('/').unwrap_or(("", path));
                (patch_parent(item_dir, parent, value.is_some())?.ok_or(CHANGED)?, leaf)
            }
            Kind::Instructions => (item_dir.try_clone()?, name),
            Kind::System => (item_dir.try_clone()?, "TEXT.md"),
        };
        patch_file(&parent, leaf, expected, value, mode)
    };
    for path in removed {
        apply(path, None)?;
    }
    // A child's path sorts after its ancestors. Only the atomic empty-directory
    // operation may remove it, even if a direct writer adds a file during the patch.
    for path in emptied.into_iter().rev() {
        let (parent, leaf) = path.rsplit_once('/').unwrap_or(("", path));
        let parent = patch_parent(item_dir, parent, false)?.ok_or(CHANGED)?;
        if !after.keys().any(|file| file.strip_prefix(path).is_some_and(|s| s.starts_with('/'))) {
            prune_empty(&parent, leaf)?;
        }
    }
    for path in renamed {
        let (parent, leaf) = path.rsplit_once('/').unwrap_or(("", &path));
        if let Some(parent) = patch_parent(item_dir, parent, false)? {
            if parent.entries()?.iter().any(|(name, _)| name == leaf) {
                return Err(
                    "The old Library path spelling is still on disk. Move the remaining local files before using the new spelling.".into(),
                );
            }
        }
    }
    for path in written {
        apply(path, modes.remove(&path.to_uppercase()))?;
    }
    if new.is_none() && sub.is_some() {
        drop(sub);
        prune_empty(&group, name)?;
    }
    Ok(())
}

#[cfg(any(test, target_os = "linux"))]
fn patch_parent(dir: &Dir, path: &str, make: bool) -> Result<Option<Dir>> {
    let mut current = dir.try_clone()?;
    for part in path.split('/').filter(|part| !part.is_empty()) {
        let Some(child) = folder(&current, part, make)? else { return Ok(None) };
        current = child;
    }
    Ok(Some(current))
}

#[cfg(any(test, target_os = "linux"))]
fn prune_empty(parent: &Dir, name: &str) -> Result<()> {
    let Some(child) = folder(parent, name, false)? else { return Ok(()) };
    if child.entries()?.is_empty() {
        let id = child.id()?;
        drop(child);
        parent.remove_empty_child(name, &id)?;
        sync(parent)?;
    }
    Ok(())
}

#[cfg(any(test, target_os = "linux"))]
struct PatchPaths<'a> {
    removed: BTreeSet<&'a str>,
    emptied: &'a BTreeSet<&'a str>,
    entries: BTreeMap<String, BTreeMap<String, (String, EntryKind)>>,
    cleared: BTreeSet<String>,
}

#[cfg(any(test, target_os = "linux"))]
impl PatchPaths<'_> {
    fn check(&mut self, dir: &Dir, path: &str, prefix: &str) -> Result<()> {
        let (part, rest) = path.split_once('/').map_or((path, None), |(head, tail)| (head, Some(tail)));
        if !self.entries.contains_key(prefix) {
            self.entries
                .insert(prefix.into(), dir.entries()?.into_iter().map(|(name, kind)| (name.to_uppercase(), (name, kind))).collect());
        }
        let Some((name, kind)) = self.entries[prefix].get(&part.to_uppercase()).cloned() else { return Ok(()) };
        let old = format!("{prefix}{name}");
        if (kind == EntryKind::Directory) != rest.is_some() || kind == EntryKind::Link {
            return Err("The Library patch changes a file into a folder or a folder into a file. Move it out of the way first.".into());
        }
        if name != part {
            if !self.cleared.contains(&old) {
                let clears = if kind == EntryKind::Directory {
                    self.clears_folder(&folder(dir, &name, false)?.ok_or(CHANGED)?, &old)?
                } else {
                    self.removed.contains(old.as_str())
                };
                if !clears {
                    return Err(
                        "The old Library path spelling still holds local files or folders. Move them before changing its spelling.".into(),
                    );
                }
                self.cleared.insert(old);
            }
        } else if let Some(rest) = rest {
            self.check(&folder(dir, &name, false)?.ok_or(CHANGED)?, rest, &format!("{old}/"))?;
        }
        Ok(())
    }

    fn clears_folder(&self, dir: &Dir, path: &str) -> Result<bool> {
        if !self.emptied.contains(path) {
            return Ok(false);
        }
        for (name, kind) in dir.entries()? {
            let child = format!("{path}/{name}");
            let cleared = match kind {
                EntryKind::Directory => self.clears_folder(&folder(dir, &name, false)?.ok_or(CHANGED)?, &child)?,
                EntryKind::File => self.removed.contains(child.as_str()),
                EntryKind::Link => false,
            };
            if !cleared {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(any(test, target_os = "linux"))]
fn patch_file(
    parent: &Dir,
    leaf: &str,
    expected: Option<&String>,
    value: Option<&String>,
    mode: Option<std::fs::Permissions>,
) -> Result<()> {
    #[cfg(test)]
    if FAIL_PATCH.with(|after| match after.get() {
        Some(0) => {
            after.set(None);
            true
        }
        Some(n) => {
            after.set(Some(n - 1));
            false
        }
        None => false,
    }) {
        return Err("Injected patch failure".into());
    }
    let check = || -> Result<()> {
        if read(parent, leaf, MAX_FILE)?.map(|b| STANDARD.encode(b)).as_ref() != expected {
            return Err(CHANGED.into());
        }
        Ok(())
    };
    check()?;
    let Some(value) = value else {
        parent.remove_single_file(leaf)?;
        if parent.open_file(leaf)?.is_some() {
            return Err(CHANGED.into());
        }
        return sync(parent);
    };
    let tmp = format!(".luna-{}{}", crate::secret::random_hex(16), super::super::TMP_SUFFIX);
    let file = create(parent, &tmp, &STANDARD.decode(value)?)?;
    let publish = || -> Result<()> {
        #[cfg(unix)]
        let mode = mode.or(parent.open_file(leaf)?.map(|old| old.metadata().map(|m| m.permissions())).transpose()?);
        if let Some(mode) = mode {
            file.set_permissions(mode)?;
            file.sync_all()?;
        }
        check()?;
        parent.rename(parent, &file, &tmp, leaf, expected.is_some())?;
        sync(parent)
    };
    let result = publish();
    if result.is_err() {
        parent.remove_file(&file, &tmp);
    }
    result
}

#[cfg(test)]
thread_local! {
    pub(super) static FAIL_PATCH: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

// On a case-insensitive disk looking up either spelling opens the
// same file. Bind a review to the spelling the inventory actually has.
pub(super) fn selected(root: &Dir, source: String, keys: BTreeSet<&str>) -> Result<Manifest> {
    let mut skipped = BTreeSet::new();
    let mut groups = BTreeMap::new();
    let mut items = BTreeMap::new();
    for key in keys {
        let group = category(key)?;
        let name = item(key)?.1;
        if let std::collections::btree_map::Entry::Vacant(slot) = groups.entry(group) {
            let Some(dir) = folder(root, group, false)? else { continue };
            let names = dir.entries()?.into_iter().map(|(name, _)| name).collect::<BTreeSet<_>>();
            slot.insert(names);
        }
        let main = format!("{}.md", crate::settings::FIRST_INSTRUCTIONS);
        if groups[group].contains(name)
            || group == INSTRUCTIONS_DIR && name == main && groups[group].iter().any(|f| f.eq_ignore_ascii_case(&main))
        {
            match read_one(root, key) {
                Ok(Some(value)) => {
                    items.insert(key.to_owned(), value);
                }
                Ok(None) => {}
                Err(_) => {
                    skipped.insert(key.to_owned());
                }
            }
        }
    }
    let mut manifest = Manifest::from_items(source, items);
    manifest.skipped = skipped;
    Ok(manifest)
}

pub(super) fn incarnation(dirs: &Dirs, root: &Dir) -> Result<String> {
    Ok(hash(&(super::super::ident(&dirs.root), root.id()?)))
}

pub(super) fn verified_root(dirs: &Dirs) -> Result<Option<Dir>> {
    let root = super::super::open_source(dirs, dirs.is_default)?;
    if crate::core_volume::root().is_none() {
        let (_, ledger) = super::super::Ledger::read(dirs)?;
        if let Some(root) = &root {
            let id = root.id()?;
            check_inventory(dirs, root, &ledger)?;
            if ledger.source.as_ref().is_some_and(|s| !super::super::source_matches(dirs, &id, s)) {
                return Err(CHANGED.into());
            }
        } else if ledger.source.is_some() {
            return Err(CHANGED.into());
        }
    }
    Ok(root)
}

pub(super) fn absent(dirs: &Dirs) -> Manifest {
    Manifest::from_items(hash(&(super::super::ident(&dirs.root), "absent")), BTreeMap::new())
}

pub(super) fn source(dirs: &Dirs) -> Result<(Dir, Manifest)> {
    let root = match verified_root(dirs)? {
        Some(root) => root,
        None => {
            std::fs::create_dir(&dirs.root)?;
            dirs.open_root()?
        }
    };
    let vault = Vault::open(dirs)?;
    recover(dirs, &root, &vault)?;
    let manifest = scan(&root, incarnation(dirs, &root)?)?;
    if !root.same_directory(&dirs.open_root()?) {
        return Err(CHANGED.into());
    }
    Ok((root, manifest))
}

fn check_inventory(dirs: &Dirs, root: &Dir, ledger: &super::super::Ledger) -> Result<()> {
    for (group, path, required) in
        [("skills", dirs.skills(), ledger.has_skills()), (INSTRUCTIONS_DIR, dirs.instructions(), ledger.has_instructions())]
    {
        super::super::inventory_dir(root, group, &path, required)?;
    }
    if root.open_file(super::super::OLD_INSTRUCTIONS)?.is_some()
        && folder(root, INSTRUCTIONS_DIR, false)?
            .map(|dir| dir.open_file(&format!("{}.md", crate::settings::FIRST_INSTRUCTIONS)))
            .transpose()?
            .flatten()
            .is_none()
    {
        return Err(CHANGED.into());
    }
    Ok(())
}

pub(super) fn scan(root: &Dir, source: String) -> Result<Manifest> {
    inventory(root, source).map(|(manifest, _)| manifest)
}

pub(super) fn inventory(root: &Dir, source: String) -> Result<(Manifest, BTreeMap<String, &'static str>)> {
    let mut items = BTreeMap::new();
    let mut skipped = BTreeMap::new();
    let mut total = 0;
    let mut count = 0;
    let mut wire = 0;
    for group in ["skills", INSTRUCTIONS_DIR, "system"] {
        let Some(dir) = folder(root, group, false)? else { continue };
        let mut entries = dir.entries()?;
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let main = format!("{}.md", crate::settings::FIRST_INSTRUCTIONS);
        let alias = group == INSTRUCTIONS_DIR
            && !entries.iter().any(|(f, _)| f == &main)
            && entries.iter().any(|(f, _)| f.eq_ignore_ascii_case(&main))
            && dir.open_file(&main).is_ok_and(|f| f.is_some());
        let mut folded = BTreeMap::new();
        for (name, _) in &entries {
            *folded.entry(name.to_uppercase()).or_insert(0_u32) += 1;
        }
        for (mut name, kind) in entries {
            if name.starts_with('.') || name.ends_with(super::super::TMP_SUFFIX) {
                continue;
            }
            if group == "system" && system::text_of(&name).is_err() {
                continue;
            }
            if alias && name.eq_ignore_ascii_case(&main) {
                name.clone_from(&main);
            }
            if group == INSTRUCTIONS_DIR && (!name.ends_with(".md") || kind == EntryKind::Directory)
                || group == "skills" && kind == EntryKind::File
            {
                continue;
            }
            let key = format!("{group}/{name}");
            if folded[&name.to_uppercase()] > 1 {
                skipped.insert(key, "Name collides with another Library entry.");
                continue;
            }
            let mut budget = Budget::default();
            let content = if kind == EntryKind::Link {
                budget.reason = Some("Item is a link.");
                None
            } else {
                budget.one(&dir, &key).ok().flatten()
            };
            if let Some(content) = content {
                let size = item_wire_size(&key, &content)?;
                if items.len() < MAX_ITEMS
                    && total + budget.bytes <= MAX_SOURCE
                    && count + budget.files <= MAX_FILES
                    && wire + size <= MAX_INVENTORY_WIRE
                {
                    total += budget.bytes;
                    count += budget.files;
                    wire += size;
                    items.insert(key, content);
                    continue;
                }
                skipped.insert(key, "Library snapshot limit exceeded.");
            } else if group != "system" || budget.reason.is_some() {
                skipped.insert(key, budget.reason.unwrap_or("Item could not be read safely."));
            }
        }
    }
    let mut manifest = Manifest::from_items(source, items);
    manifest.skipped = skipped.keys().cloned().collect();
    manifest.validate()?;
    Ok((manifest, skipped))
}

#[cfg(test)]
thread_local! {
    pub(super) static FAIL_PUBLISH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn publish(parent: &Dir, name: &str, skill: bool, value: &Content) -> Result<()> {
    #[cfg(test)]
    if FAIL_PUBLISH.replace(false) {
        return Err("Injected publish failure".into());
    }
    if !skill {
        let tmp = format!(".luna-{}.tmp", crate::secret::random_hex(16));
        let file = create(parent, &tmp, &STANDARD.decode(value.0.get("").ok_or(INVALID)?)?)?;
        parent.rename(parent, &file, &tmp, name, false)?;
    } else {
        let tmp = format!(".luna-{}.new", crate::secret::random_hex(16));
        let dir = folder(parent, &tmp, true)?.ok_or(INVALID)?;
        for (rel, b64) in &value.0 {
            let mut pieces = rel.split('/');
            let leaf = pieces.next_back().ok_or(INVALID)?;
            let mut nested = None;
            for part in pieces {
                nested = folder(nested.as_ref().unwrap_or(&dir), part, true)?;
            }
            let target = nested.as_ref().unwrap_or(&dir);
            create(target, leaf, &STANDARD.decode(b64)?)?;
            sync(target)?;
        }
        sync(&dir)?;
        let id = dir.id()?;
        drop(dir);
        parent.rename_child_dir(&tmp, name, &id)?;
    }
    sync(parent)
}

// Persist both versions and the exact operation before moving the old
// entry. If the process dies between renames the next scan can finish
// only this replacement, and only while nothing newer is in its place.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteIntent {
    source: String,
    key: String,
    #[serde(default)]
    from: Option<String>,
    old: String,
    new: String,
    backup: String,
}
const INTENT: &str = "install.json";
const ENVIRONMENT_INTENT: &str = "install-environment.json";

pub(super) fn replace(
    dirs: &Dirs,
    root: &Dir,
    vault: &Vault,
    key: &str,
    from: Option<&str>,
    expected: &str,
    value: Option<&Content>,
) -> Result<()> {
    let old = read_one(root, from.unwrap_or(key))?;
    if digest(old.as_ref()) != expected || !root.same_directory(&dirs.open_root()?) {
        return Err(CHANGED.into());
    }
    if from.is_none() && old.as_ref() == value {
        return Ok(());
    }
    if let Some(v) = value {
        v.checked(key)?;
    }
    vault.archive(old.as_ref())?;
    vault.archive(value)?;
    let op = WriteIntent {
        source: incarnation(dirs, root)?,
        key: key.into(),
        from: from.map(String::from),
        old: expected.into(),
        new: digest(value),
        backup: crate::secret::random_hex(16),
    };
    // Older builds can recover the shared intent without knowing this item.
    let intent = if key == ENVIRONMENT_TEXT_KEY { ENVIRONMENT_INTENT } else { INTENT };
    vault.put(intent, &op)?;
    finish(root, vault, intent, op)
}

pub(super) fn recover(dirs: &Dirs, root: &Dir, vault: &Vault) -> Result<()> {
    for intent in [INTENT, ENVIRONMENT_INTENT] {
        if let Some(op) = vault.get::<Option<WriteIntent>>(intent)? {
            if op.source != incarnation(dirs, root)? || intent == ENVIRONMENT_INTENT && op.key != ENVIRONMENT_TEXT_KEY {
                return Err(CHANGED.into());
            }
            finish(root, vault, intent, op)?;
        }
    }
    Ok(())
}

fn finish(root: &Dir, vault: &Vault, intent: &str, op: WriteIntent) -> Result<()> {
    let (kind, name) = item(&op.key)?;
    if !hex(&op.backup, 32) {
        return Err(INVALID.into());
    }
    let next = vault.blob(&op.new)?;
    if let Some(n) = &next {
        n.checked(&op.key)?;
    }
    let group = folder(root, category(&op.key)?, true)?.ok_or(INVALID)?;
    let sub = if kind == Kind::System { folder(&group, name, true)? } else { None };
    let (parent, leaf) = sub.as_ref().map_or((&group, name), |d| (d, "TEXT.md"));
    let backup = format!(".luna-{}.old", op.backup);
    let skill = kind == Kind::Skill;
    let backup_id = |p: &Dir| -> Result<Option<String>> {
        Ok(if skill {
            folder(p, &backup, false)?.map(|d| d.id()).transpose()?
        } else {
            p.open_file(&backup)?.map(|f| Dir::file_id(&f)).transpose()?
        })
    };
    let original = match &op.from {
        Some(from) => {
            let (old_kind, old_name) = item(from)?;
            if old_kind != kind || kind == Kind::System || op.old.is_empty() || next.is_none() {
                return Err(INVALID.into());
            }
            old_name
        }
        None => leaf,
    };
    let cancel = |backup_id: Option<&str>| -> Result<()> {
        if let Some(id) = backup_id {
            if skill {
                parent.rename_child_dir(&backup, original, id)?;
            } else {
                parent.move_file(&backup, parent, original)?;
            }
            sync(parent)?;
        }
        vault.put(intent, &None::<WriteIntent>)
    };
    // A rename has one intent for both names. Before the backup exists
    // even identical bytes (including a case-only move) are still at
    // the old name. After that point recovery checks the destination.
    let saved = backup_id(parent)?;
    let moving = op.from.as_deref().filter(|_| saved.is_none());
    let current = digest(read_one(root, moving.unwrap_or(&op.key))?.as_ref());
    let published = moving.is_none() && current == op.new;
    if !published && current == op.old && !current.is_empty() && saved.is_none() {
        if skill {
            let id = folder(parent, original, false)?.ok_or(CHANGED)?.id()?;
            parent.rename_child_dir(original, &backup, &id)?;
        } else {
            parent.move_file(original, parent, &backup)?;
        }
        sync(parent)?;
    } else if !published && !(current.is_empty() && (op.old.is_empty() || saved.is_some())) {
        cancel(saved.as_deref().filter(|_| op.from.is_some()))?;
        return Err(CHANGED.into());
    }
    // A writer outside Luna could have changed the old name between
    // comparison and rename. Recheck what was actually moved before
    // publishing, and never delete a raced version.
    let mut keep_backup = false;
    if let Some(id) = backup_id(parent)? {
        let mut moved = Content::default();
        let mut budget = Budget::default();
        if skill {
            budget.walk(&folder(parent, &backup, false)?.ok_or(CHANGED)?, "", &mut moved)?;
        } else {
            moved.0.insert(String::new(), budget.file(parent, &backup, "")?.ok_or(CHANGED)?);
        }
        keep_backup = budget.ignored;
        if hash(&moved) != op.old {
            vault.archive(Some(&moved))?;
            cancel((!published || current.is_empty()).then_some(&id))?;
            return Err(CHANGED.into());
        }
    }
    if !published {
        if let Some(n) = next {
            if let Err(error) = publish(parent, leaf, skill, &n) {
                if op.from.is_some() {
                    cancel(backup_id(parent)?.as_deref())?;
                }
                return Err(error);
            }
        }
    }
    if digest(read_one(root, &op.key)?.as_ref()) != op.new {
        return Err(CHANGED.into());
    }
    vault.put(intent, &None::<WriteIntent>)?;
    // A hidden repository or temporary file is not part of the transfer.
    if keep_backup {
        return sync(parent);
    }
    if let Some(id) = backup_id(parent)? {
        if skill {
            parent.remove_tree(&backup, Some(&id))?;
        } else {
            parent.remove_single_file(&backup)?;
        }
    }
    sync(parent)
}
