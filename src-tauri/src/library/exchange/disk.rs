//! Both sides use the same schema and path walk. No submitted path is
//! passed to the OS as anything but one checked name on a held parent.
use super::*;
use serde_json::Value;

const FILE_LIMIT: &str = "File exceeds the 1 MiB Library limit.";
/// Why an item has no room beside those before it.
pub(super) const OVER_LIMITS: &str = "Library snapshot limit exceeded.";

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
pub(super) fn sync(dir: &Dir) -> Result<()> {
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

const DAY: u64 = 24 * 60 * 60 * 1000;
/// How long, in milliseconds, an archived version is kept from the first look
/// that found the edit it is of decided. A day over the 30 the person is told:
/// one look may add up to `LOOK` that never passed, the clock having been set.
pub(super) const KEPT: u64 = 31 * DAY;
/// The most a look adds, however far the clock went since the one before. A
/// core that was off for weeks looked at nothing in them, and a clock put
/// forward makes nothing old.
pub(super) const LOOK: u64 = DAY;
/// What the looks have counted (`Counts`).
pub(super) const EXPIRY: &str = "expiry.json";

/// How long each archive and batch folder has been seen settled. Counted here
/// and not taken from the file's age: a file is as old as its edit, which may
/// have waited for the person, or been cut short, for months.
#[derive(Default, Serialize, Deserialize)]
struct Counts {
    /// When the last look was, by the clock.
    looked: u64,
    entries: BTreeMap<String, Count>,
}

#[derive(Serialize, Deserialize)]
struct Count {
    /// When an archive was written: archived again, it begins again. 0 for a
    /// batch folder.
    written: u64,
    kept: u64,
}

fn clock(at: std::time::SystemTime) -> u64 {
    at.duration_since(std::time::UNIX_EPOCH).map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}
/// The journals of an unfinished Review batch (batch.rs) and of an
/// environment's unfinished delivery (guest.rs).
pub(super) const BATCH: &str = "batch.json";
pub(super) const INSTALL: &str = "pending-bases.json";

const BATCH_FOLDER: &str = "Review batch ";

/// A batch's own folder, first of its second or `n`th.
pub(super) fn batch_folder(stamp: &jiff::ZonedDateTime, n: u32) -> String {
    let stamp = stamp.strftime("%Y-%m-%d %H-%M-%S");
    if n < 2 {
        format!("{BATCH_FOLDER}{stamp}")
    } else {
        format!("{BATCH_FOLDER}{stamp} ({n})")
    }
}

/// Whether `batch_folder` made the name: one the person gave a folder there,
/// a copy or a renamed batch, is theirs.
pub(super) fn is_batch(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(BATCH_FOLDER) else { return false };
    let Some((stamp, n)) = rest.split_at_checked(19) else { return false };
    let dated = stamp.bytes().zip(*b"0000-00-00 00-00-00").all(|(c, form)| if form == b'0' { c.is_ascii_digit() } else { c == form });
    let number = |n: &str| !n.is_empty() && n.len() < 3 && n.bytes().all(|c| c.is_ascii_digit());
    dated && (n.is_empty() || n.strip_prefix(" (").and_then(|n| n.strip_suffix(')')).is_some_and(number))
}

pub(super) struct Vault(pub(super) Dir);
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
        let d = parent.own_child_dir("library-conflicts")?;
        if !parent.same_device(&d)? {
            return Err(INVALID.into());
        }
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
    // Uncommitted inbox copies go as soon as no row names them (`prune`).
    // The hash alone names an archive on either side of the exchange, which
    // stays `KEPT` past the last time it was archived (`expire`): it is written
    // again though it is there, for its count to begin again.
    pub fn stage(&self, content: Option<&Content>) -> Result<()> {
        self.store("pending-", content, false)
    }
    pub fn archive(&self, content: Option<&Content>) -> Result<()> {
        self.store("", content, true)
    }
    fn store(&self, prefix: &str, content: Option<&Content>, renew: bool) -> Result<()> {
        if let Some(value) = content {
            let key = format!("{prefix}{}.json", hash(value));
            let there = read(&self.0, &key, MAX_WIRE)?;
            if there.as_ref().is_some_and(|bytes| serde_json::to_vec(value).ok().as_ref() != Some(bytes)) {
                return Err(INVALID.into());
            }
            if there.is_none() || renew {
                self.put(&key, value)?;
            }
        }
        Ok(())
    }
    /// What the looks before counted. A record that makes no sense counts for
    /// nothing: all begins again, and nothing goes on its word.
    fn counts(&self) -> Result<Counts> {
        let Some(bytes) = read(&self.0, EXPIRY, MAX_WIRE)? else { return Ok(Counts::default()) };
        match serde_json::from_slice::<Counts>(&bytes) {
            Ok(counts) if counts.entries.values().all(|entry| entry.kept <= KEPT) => Ok(counts),
            _ => {
                crate::log::warn("library", "library-conflicts/expiry.json is damaged: the 30 days of what is kept there begin again");
                Ok(Counts::default())
            }
        }
    }
    /// When a settled archive or batch folder was written; None for anything
    /// that does not go by itself.
    fn expires(&self, name: &str, kind: EntryKind, waiting: &BTreeSet<&str>) -> Result<Option<u64>> {
        let archive = name.strip_suffix(".json").filter(|stem| hex(stem, 64));
        Ok(match kind {
            EntryKind::File if archive.is_some_and(|digest| !waiting.contains(digest)) => {
                self.0.open_file(name)?.map(|file| file.metadata()?.modified()).transpose()?.map(clock)
            }
            // Written once, under a name of its own. Its date moves as a
            // removal that breaks off takes the first of it.
            EntryKind::Directory if is_batch(name) => folder(&self.0, name, false)?.map(|_| 0),
            _ => None,
        })
    }
    fn discard(&self, name: &str) -> Result<()> {
        if is_batch(name) {
            let id = folder(&self.0, name, false)?.ok_or(CHANGED)?.id()?;
            self.0.remove_tree(name, Some(&id))?;
        } else {
            self.0.remove_single_file(name)?;
            // The delete itself says nothing of how it went.
            if self.0.open_file(name)?.is_some() {
                return Err("the file is still there".into());
            }
        }
        Ok(())
    }
    /// Removes the archives and the `Review batch` folders found settled for
    /// `KEPT`, names each in the log and returns the names. What `waiting`
    /// names, the versions of edits nobody has decided, stays however old and
    /// counts nothing, and so does all of it while a write or a batch is
    /// unfinished: recovery reads them.
    pub(super) fn expire(&self, waiting: &BTreeSet<&str>, now: std::time::SystemTime) -> Result<Vec<String>> {
        let unfinished = |journal: &str| Ok::<_, Box<dyn std::error::Error + Send + Sync>>(self.get::<Option<Value>>(journal)?.is_some());
        if self.has_intent()? || unfinished(BATCH)? || unfinished(INSTALL)? {
            return Ok(Vec::new());
        }
        let mut before = self.counts()?;
        let mut after = Counts { looked: clock(now), entries: BTreeMap::new() };
        let passed = after.looked.saturating_sub(before.looked).min(LOOK);
        let mut over = Vec::new();
        for (name, kind) in self.0.entries()? {
            let counted = before.entries.remove(&name);
            let count = match self.expires(&name, kind, waiting) {
                Ok(None) => continue,
                Ok(Some(written)) => {
                    let kept = counted.filter(|c| c.written == written).map_or(0, |c| (c.kept + passed).min(KEPT));
                    if kept == KEPT {
                        over.push(name.clone());
                    }
                    Some(Count { written, kept })
                }
                // One held open is looked at again, and holds up no other.
                Err(error) => {
                    crate::log::warn("library", &format!("Cannot read library-conflicts/{name}: {error}"));
                    counted
                }
            };
            after.entries.extend(count.map(|count| (name, count)));
        }
        self.put(EXPIRY, &after)?;
        over.retain(|name| match self.discard(name) {
            Ok(()) => {
                crate::log::info("library", &format!("removed library-conflicts/{name}, settled 30 days ago"));
                true
            }
            Err(error) => {
                crate::log::warn("library", &format!("Cannot remove library-conflicts/{name} yet: {error}"));
                false
            }
        });
        Ok(over)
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
pub(super) struct Budget {
    bytes: usize,
    files: usize,
    ignored: bool,
    sizes: Option<BTreeMap<String, u64>>,
    pub(super) reason: Option<&'static str>,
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
    pub(super) fn one(&mut self, group: &Dir, key: &str) -> Result<Option<Content>> {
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

pub(super) fn category(key: &str) -> Result<&str> {
    item(key)?;
    Ok(key.split_once('/').ok_or(INVALID)?.0)
}
pub(super) fn read_one(root: &Dir, key: &str) -> Result<Option<Content>> {
    let Some(group) = folder(root, category(key)?, false)? else { return Ok(None) };
    Budget::default().one(&group, key)
}

/// Whether an edit is in the Library: `key` there under that very spelling
/// with the content `new` is the digest of (or gone, where it is empty), and
/// the name it was moved from gone. A disk that folds case opens either
/// spelling, so a name is looked up in its folder's listing.
pub(super) fn installed(root: &Dir, key: &str, from: Option<&str>, new: &str) -> Result<bool> {
    let spelled = |key: &str| -> Result<bool> {
        let name = item(key)?.1;
        Ok(folder(root, category(key)?, false)?.map(|dir| dir.entries()).transpose()?.is_some_and(|all| all.iter().any(|(n, _)| n == name)))
    };
    if from.map(spelled).transpose()? == Some(true) || !new.is_empty() && !spelled(key)? {
        return Ok(false);
    }
    Ok(digest(read_one(root, key)?.as_ref()) == new)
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

/// The source, where it is the one the ledger is bound to, before anything in
/// it is judged; with the ledger, which an environment's core does not go by.
fn confirmed_root(dirs: &Dirs) -> Result<Option<(Dir, Option<super::super::Ledger>)>> {
    let root = super::super::open_source(dirs, dirs.is_default)?;
    if crate::core_volume::root().is_some() {
        return Ok(root.map(|root| (root, None)));
    }
    let (_, ledger) = super::super::Ledger::read(dirs)?;
    let Some(root) = root else {
        return if ledger.source.is_some() { Err(CHANGED.into()) } else { Ok(None) };
    };
    let id = root.id()?;
    if ledger.source.as_ref().is_some_and(|s| !super::super::source_matches(dirs, &id, s)) {
        return Err(CHANGED.into());
    }
    Ok(Some((root, Some(ledger))))
}

fn checked(dirs: &Dirs, found: Option<(Dir, Option<super::super::Ledger>)>) -> Result<Option<Dir>> {
    let Some((root, ledger)) = found else { return Ok(None) };
    if let Some(ledger) = &ledger {
        check_inventory(dirs, &root, ledger)?;
    }
    Ok(Some(root))
}

/// The source with its inventory as the ledger expects it, for a look.
pub(super) fn verified_root(dirs: &Dirs) -> Result<Option<Dir>> {
    checked(dirs, confirmed_root(dirs)?)
}

/// The same for what writes, under the Library lock. A write that was cut
/// short is finished first: its item may be all the inventory lacks.
pub(super) fn recovered_root(dirs: &Dirs) -> Result<Option<Dir>> {
    let found = confirmed_root(dirs)?;
    if let Some((root, _)) = &found {
        if let Some(vault) = Vault::existing(dirs)? {
            recover(dirs, root, &vault).map_err(|error| unfinished(dirs).map_or(error, Into::into))?;
        }
    }
    checked(dirs, found)
}

pub(super) fn absent(dirs: &Dirs) -> Manifest {
    Manifest::from_items(hash(&(super::super::ident(&dirs.root), "absent")), BTreeMap::new())
}

pub(super) fn source(dirs: &Dirs) -> Result<(Dir, Manifest)> {
    source_inventory(dirs).map(|(root, manifest, _)| (root, manifest))
}

/// The source, as `source` reads it, with why each skipped item was left out.
pub(super) fn source_inventory(dirs: &Dirs) -> Result<(Dir, Manifest, BTreeMap<String, &'static str>)> {
    let root = match recovered_root(dirs)? {
        Some(root) => root,
        None => {
            dirs.make_root()?;
            dirs.open_root()?
        }
    };
    Vault::open(dirs)?;
    let (manifest, reasons) = inventory(&root, incarnation(dirs, &root)?)?;
    if !root.same_directory(&dirs.open_root()?) {
        return Err(CHANGED.into());
    }
    Ok((root, manifest, reasons))
}

/// Writes `bytes` at `path` (checked names joined by `/`) under `dir`, making
/// its folders: a copy for the operator to read, never read back by Luna.
pub(super) fn save_file(dir: &Dir, path: &str, bytes: &[u8]) -> Result<()> {
    let mut parts = path.split('/');
    let leaf = parts.next_back().ok_or(INVALID)?;
    let mut nested: Option<Dir> = None;
    for part in parts {
        portable(part)?;
        nested = Some(folder(nested.as_ref().unwrap_or(dir), part, true)?.ok_or(INVALID)?);
    }
    portable(leaf)?;
    let target = nested.as_ref().unwrap_or(dir);
    create(target, leaf, bytes)?;
    sync(target)
}

/// Writes `bytes` as `name` in `dir`, in place of any file of the name.
pub(super) fn save_over(dir: &Dir, name: &str, bytes: &[u8]) -> Result<()> {
    let tmp = format!(".luna-{}.tmp", crate::secret::random_hex(16));
    let file = create(dir, &tmp, bytes)?;
    dir.rename(dir, &file, &tmp, name, true)?;
    sync(dir)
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

#[cfg(target_os = "linux")]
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
                skipped.insert(key, OVER_LIMITS);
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
type Countdown = std::thread::LocalKey<std::cell::Cell<Option<usize>>>;

/// A failure a test asked for, once its countdown is out.
#[cfg(test)]
pub(super) fn failing(after: &'static Countdown, error: &str) -> Result<()> {
    let left = after.get();
    after.set(left.and_then(|n| n.checked_sub(1)));
    if left == Some(0) {
        return Err(error.into());
    }
    Ok(())
}
#[cfg(test)]
thread_local! {
    /// Fails the publish after this many more succeed.
    pub(super) static FAIL_PUBLISH: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Fails the recovery of a write that was cut short after this many more
    /// succeed.
    pub(super) static FAIL_RECOVERY: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

pub(super) fn publish(parent: &Dir, name: &str, skill: bool, value: &Content) -> Result<()> {
    #[cfg(test)]
    failing(&FAIL_PUBLISH, "Injected publish failure")?;
    if !skill {
        let tmp = format!(".luna-{}.tmp", crate::secret::random_hex(16));
        let file = create(parent, &tmp, &STANDARD.decode(value.0.get("").ok_or(INVALID)?)?)?;
        parent.rename(parent, &file, &tmp, name, false).inspect_err(|_| parent.remove_file(&file, &tmp))?;
    } else {
        let tmp = format!(".luna-{}.new", crate::secret::random_hex(16));
        // One that fails is tried again on each pass: it leaves nothing behind.
        publish_skill(parent, &tmp, name, value).inspect_err(|_| {
            let _ = parent.remove_tree(&tmp, None);
        })?;
    }
    sync(parent)
}

fn publish_skill(parent: &Dir, tmp: &str, name: &str, value: &Content) -> Result<()> {
    let dir = folder(parent, tmp, true)?.ok_or(INVALID)?;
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
    parent.rename_child_dir(tmp, name, &id)?;
    Ok(())
}

// Persist both versions and the exact operation before moving the old
// entry. If the process dies between renames the next scan can finish
// only this replacement, and only while nothing newer is in its place.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WriteIntent {
    pub(super) source: String,
    pub(super) key: String,
    #[serde(default)]
    pub(super) from: Option<String>,
    pub(super) old: String,
    pub(super) new: String,
    pub(super) backup: String,
}
pub(super) const INTENT: &str = "install.json";
pub(super) const ENVIRONMENT_INTENT: &str = "install-environment.json";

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
    // One that failed with nothing moved aside is over: it stays in Review.
    finish(root, vault, intent, &op).inspect_err(|_| {
        let _ = abandon(root, vault, intent, &op);
    })
}

pub(super) fn finish(root: &Dir, vault: &Vault, intent: &str, op: &WriteIntent) -> Result<()> {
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
    let backup = backup_name(op);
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
        // Something newer has the item's name, and stays. A rename's own
        // version goes back to the old name unless that is taken too.
        cancel(saved.as_deref().filter(|_| op.from.is_some() && !taken(parent, original).unwrap_or(true)))?;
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
