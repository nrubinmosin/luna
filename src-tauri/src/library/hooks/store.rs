//! `<data>/library-hooks`: the approved versions, each in a folder named by its
//! digest, and the index of approvals, ticks and what stands in which account.
//! Private to this user. All of it is written under the lock on the accounts'
//! settings (`account_settings::editing`), which a rename and a deletion of an
//! account hold too.

use super::version::{HOOK_FILE, HOOK_FILE_MAX};
use super::*;
use crate::account_settings::hook_files::Own;
use crate::held::{Dir, EntryKind};
use luna_window::account_hooks::HookFile;
use std::io::{ErrorKind, Read};

pub(crate) const HOOKS_DIR: &str = "library-hooks";
const INDEX_FILE: &str = "index.json";
const INDEX_MAX: u64 = 4 << 20;
const FORMAT: u32 = 1;
/// How long a version stays after it was last in an account's file: a session
/// started outside Luna may still have its path.
const KEPT: u64 = 90 * 24 * 60 * 60;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Index {
    format: u32,
    /// The approved hooks by name.
    #[serde(default)]
    pub hooks: BTreeMap<String, Item>,
    /// What Luna wrote, by account (`claude/<name>`) and hook. An account that
    /// is not there keeps its record, and so does a hook that is deleted.
    #[serde(default)]
    pub laid: BTreeMap<String, BTreeMap<String, Laid>>,
    #[serde(default)]
    versions: BTreeMap<String, Used>,
    /// Each accounts folder that Luna wrote a hook under. One that Settings no
    /// longer name still has its accounts, and what they run is not swept.
    #[serde(default)]
    pub roots: BTreeSet<PathBuf>,
    /// In an environment the hooks go by their ids here, and this is what This
    /// PC calls each.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Item {
    /// The hook, whatever it is called and in whichever version: what an
    /// environment knows it by when both have changed.
    #[serde(default)]
    pub id: String,
    /// The yes: this version, by this interpreter.
    pub digest: String,
    pub program: String,
    /// The accounts ticked for it.
    #[serde(default)]
    pub accounts: BTreeSet<String>,
    /// The account's own hook that it was shared from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Replaced>,
    /// The accounts ticked in each environment, by its id. Only This PC's index
    /// has any.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub environments: BTreeMap<String, BTreeSet<String>>,
}

/// An entry as last written into an account's file and, while a write is under
/// way, as it is to be: one of the two is there after a crash.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Laid {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<LaidEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<LaidEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct LaidEntry {
    pub file: HookFile,
    pub digest: String,
    /// The interpreter of the yes that it was written by.
    pub program: String,
    pub own: Own,
}

/// When a version was last in an account's file, and in which accounts it was.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Used {
    last: u64,
    #[serde(default)]
    accounts: BTreeSet<String>,
}

/// In an environment, after the id of a hook that has another entry too: one
/// written for a hook whose place it took.
pub(super) const LEFT: char = '/';

impl Index {
    pub fn laid(&self, account: &str, hook: &str) -> Laid {
        self.laid.get(account).and_then(|hooks| hooks.get(hook)).cloned().unwrap_or_default()
    }

    pub fn set_laid(&mut self, account: &str, hook: &str, laid: Laid) {
        let hooks = self.laid.entry(account.into()).or_default();
        if laid == Laid::default() {
            hooks.remove(hook);
        } else {
            hooks.insert(hook.into(), laid);
        }
        self.laid.retain(|_, hooks| !hooks.is_empty());
    }

    /// The hook's name, for a person to read.
    pub fn called<'a>(&'a self, hook: &'a str) -> &'a str {
        self.names.get(hook.trim_end_matches(LEFT)).map_or(hook, String::as_str)
    }

    /// What Luna wrote on the account for other hooks than this one.
    pub fn others<'a>(&'a self, account: &str, hook: &'a str) -> impl Iterator<Item = &'a LaidEntry> {
        let hooks = self.laid.get(account).into_iter().flatten().filter(move |(name, _)| *name != hook);
        hooks.flat_map(|(_, laid)| [&laid.now, &laid.next]).flatten()
    }

    /// A version is one hook's alone: two hooks would have the same entry in an
    /// account, and neither could take it out without the other's. Refused
    /// where another hook has it, by its yes or still in an account. `here`:
    /// whether there is such an account now.
    pub fn free(&self, digest: &str, hook: &str, here: impl Fn(&str) -> bool) -> Result<(), String> {
        if let Some((name, _)) = self.hooks.iter().find(|(name, item)| *name != hook && item.digest == digest) {
            return Err(format!("The hook {name} is the same, script and all. Rename it, or tick more accounts for it."));
        }
        for (account, hooks) in &self.laid {
            let has = |laid: &Laid| [&laid.now, &laid.next].into_iter().flatten().any(|entry| entry.digest == digest);
            if let Some((name, _)) = hooks.iter().find(|(name, laid)| *name != hook && has(laid)) {
                let way = match here(account) {
                    true => "Take it out there first",
                    // Its record waits for it, and the entry with it.
                    false => "That account is not here now. Bring it back, or change the script, if only a comment in it",
                };
                return Err(format!("The hook {name} still has this very script in {account}. {way}."));
            }
        }
        Ok(())
    }

    /// The hook, with all that is noted of it, under another name.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(item) = self.hooks.remove(from) {
            self.hooks.insert(to.into(), item);
        }
        for hooks in self.laid.values_mut() {
            if let Some(laid) = hooks.remove(from) {
                hooks.insert(to.into(), laid);
            }
        }
    }

    /// The accounts that the hook is ticked for, or that Luna wrote it into.
    pub fn accounts_of(&self, hook: &str) -> BTreeSet<String> {
        let ticked = self.hooks.get(hook).into_iter().flat_map(|item| &item.accounts);
        let laid = self.laid.iter().filter(|(_, hooks)| hooks.contains_key(hook)).map(|(account, _)| account);
        ticked.chain(laid).cloned().collect()
    }

    /// Whether anything is noted of a hook of this name.
    pub fn knows(&self, hook: &str) -> bool {
        self.hooks.contains_key(hook) || self.laid.values().any(|hooks| hooks.contains_key(hook))
    }

    pub fn is_empty(&self) -> bool {
        self.hooks.is_empty() && self.laid.is_empty() && self.versions.is_empty()
    }

    /// The hooks that are to be on the account, or that Luna wrote there.
    pub fn names_on(&self, account: &str) -> BTreeSet<String> {
        let ticked = self.hooks.iter().filter(|(_, item)| item.accounts.contains(account)).map(|(name, _)| name);
        ticked.chain(self.laid.get(account).into_iter().flat_map(BTreeMap::keys)).cloned().collect()
    }

    pub fn untick(&mut self, hook: &str, account: &str) {
        if let Some(item) = self.hooks.get_mut(hook) {
            item.accounts.remove(account);
        }
    }

    /// The version is in the account's file now, or was until now.
    pub fn used(&mut self, digest: &str, account: &str, now: u64) {
        let used = self.versions.entry(digest.into()).or_default();
        used.last = used.last.max(now);
        used.accounts.insert(account.into());
    }

    /// An account renamed (`to`) or deleted (None).
    pub fn follow(&mut self, from: &str, to: Option<&str>) -> bool {
        let before = self.clone();
        // What an account of the new name left behind is not this one's.
        if let Some(to) = to {
            for item in self.hooks.values_mut() {
                item.accounts.remove(to);
            }
            self.laid.remove(to);
        }
        let sets = self.hooks.values_mut().map(|item| &mut item.accounts).chain(self.versions.values_mut().map(|used| &mut used.accounts));
        for accounts in sets {
            if accounts.remove(from) {
                accounts.extend(to.map(str::to_owned));
            }
        }
        if let Some((laid, to)) = self.laid.remove(from).zip(to) {
            self.laid.insert(to.into(), laid);
        }
        before != *self
    }

    fn names(&self, digest: &str) -> bool {
        let laid = self.laid.values().flat_map(BTreeMap::values).flat_map(|laid| [&laid.now, &laid.next]).flatten();
        self.hooks.values().any(|item| item.digest == digest) || laid.into_iter().any(|entry| entry.digest == digest)
    }
}

/// Why a version cannot be used.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Bad {
    /// Its files are not those that were approved, or not they alone.
    Wrong(String),
    /// They could not be read now, which says nothing of them.
    Unread(String),
}

impl From<Bad> for String {
    fn from(bad: Bad) -> Self {
        match bad {
            Bad::Wrong(why) | Bad::Unread(why) => why,
        }
    }
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The folder, whether or not it is there yet.
pub(super) struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn of(dirs: &Dirs) -> Self {
        Self { root: dirs.data.join(HOOKS_DIR) }
    }

    fn failed(&self, e: impl std::fmt::Display) -> String {
        format!("{}: {e}", self.root.display())
    }

    pub fn has_index(&self) -> bool {
        self.root.join(INDEX_FILE).exists()
    }

    /// The index. An unreadable one is an error and stays as it is: with an
    /// empty one instead, Luna would take its own entries for the person's.
    pub fn index(&self) -> Result<Index, String> {
        let path = self.root.join(INDEX_FILE);
        let file = path.display().to_string();
        let failed = |why: String| {
            format!(
                "{file} cannot be read: {}. Repair it or put a copy of it back. Until then no account can be created, renamed or \
                 deleted, and no Library hook changed. Deleting the file drops your approvals; the hooks stay in the accounts.",
                why.replace(&file, "it").trim_end_matches('.')
            )
        };
        let Some(bytes) = crate::secret::read_private(&path, INDEX_MAX).map_err(|e| failed(e.to_string()))? else {
            return Ok(Index { format: FORMAT, ..Index::default() });
        };
        // Its format first: the rest is this one's to read only then.
        #[derive(Deserialize)]
        struct Written {
            format: u32,
        }
        let Written { format } = serde_json::from_slice(&bytes).map_err(|e| failed(e.to_string()))?;
        if format != FORMAT {
            return Err(failed("a newer Luna wrote it".into()));
        }
        let mut index: Index = serde_json::from_slice(&bytes).map_err(|e| failed(e.to_string()))?;
        // One from before hooks had an id: the same at each reading, until it
        // is saved.
        for (name, item) in index.hooks.iter_mut().filter(|(_, item)| item.id.is_empty()) {
            item.id = sha256_hex(name.as_bytes())[..32].into();
        }
        Ok(index)
    }

    pub fn save(&self, index: &Index) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(index).expect("the index is plain JSON");
        crate::secret::private_dir(&self.root).map_err(|e| self.failed(e))?;
        crate::secret::write_private_synced_as(&self.root.join(INDEX_FILE), &bytes, TMP_SUFFIX).map_err(|e| self.failed(e))
    }

    pub fn script(&self, digest: &str, name: &str) -> PathBuf {
        self.root.join(digest).join(name)
    }

    /// Writes a version, or its files anew where they were changed.
    pub fn put(&self, version: &Version) -> Result<String, String> {
        let digest = version.digest();
        if self.version(&digest).is_ok_and(|there| there == *version) {
            return Ok(digest);
        }
        let folder = self.root.join(&digest);
        crate::secret::private_dir(&self.root).map_err(|e| self.failed(e))?;
        let failed = |e: std::io::Error| format!("{}: {e}", folder.display());
        let root = Dir::open_itself(&self.root).map_err(|e| self.failed(e))?;
        // Put right where it stands, so that an account's hook that names the
        // script finds one all along. What is no folder, a link included, goes.
        match root.child_dir(&digest, false) {
            Ok(None) => {}
            Ok(Some(there)) => {
                let wanted = |name: &str, kind| kind == EntryKind::File && (name == HOOK_FILE || name == version.form.script);
                for (name, kind) in there.entries().map_err(failed)? {
                    match kind {
                        EntryKind::File if wanted(&name, kind) => {}
                        EntryKind::File => there.remove_single_file(&name).map_err(failed)?,
                        EntryKind::Link => remove_link(&folder.join(&name)).map_err(failed)?,
                        EntryKind::Directory => drop(there.remove_tree(&name, None).map_err(failed)?),
                    }
                }
            }
            Err(_) => remove_link(&folder).or_else(|_| root.remove_tree(&digest, None).map(drop)).map_err(failed)?,
        }
        if self.version(&digest).is_ok() {
            return Ok(digest);
        }
        crate::secret::private_dir(&folder).map_err(failed)?;
        for (name, bytes) in [(version.form.script.as_str(), version.form.text.as_bytes()), (HOOK_FILE, &version.stored())] {
            let path = folder.join(name);
            crate::secret::write_private_synced_as(&path, bytes, TMP_SUFFIX).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(self.version(&digest).map(|_| digest)?)
    }

    /// The version `digest`, read without following a link and held to its name:
    /// the script and its `hook.json`, and nothing else.
    pub fn version(&self, digest: &str) -> Result<Version, Bad> {
        self.read(digest, true)
    }

    /// `alone`: that nothing else is in its folder. What is beside a script can
    /// change what an interpreter runs.
    pub fn read(&self, digest: &str, alone: bool) -> Result<Version, Bad> {
        let at = self.root.join(digest);
        let wrong = |why: &str| Bad::Wrong(format!("{}: {why}", at.display()));
        let unread = |e: std::io::Error| match e.kind() {
            ErrorKind::InvalidData => wrong(&e.to_string()),
            _ => Bad::Unread(format!("{}: {e}", at.display())),
        };
        if !is_digest(digest) {
            return Err(wrong("not a version's name"));
        }
        let root = Dir::open_itself(&self.root).map_err(unread)?;
        let folder = match root.child_dir(digest, false) {
            Ok(folder) => folder.ok_or_else(|| wrong("it is not there"))?,
            // A folder that does not open now, or what is no folder of its own.
            Err(e) => {
                let there = root.entries().map_err(unread)?.into_iter().find(|(name, _)| name == digest);
                return Err(match there {
                    Some((_, EntryKind::Directory)) => unread(e),
                    _ => wrong("it is not a folder of its own"),
                });
            }
        };
        let names = folder.entries().map_err(unread)?;
        let file = |name: &str| names.contains(&(name.to_owned(), EntryKind::File));
        if !file(HOOK_FILE) {
            return Err(wrong("its hook.json is not there"));
        }
        let header = Version::header_of(&read_held(&folder, HOOK_FILE, HOOK_FILE_MAX).map_err(unread)?).map_err(|e| wrong(&e))?;
        if !file(&header.script) || header.script == HOOK_FILE || alone && names.len() != 2 {
            return Err(wrong("it does not hold one script and its hook.json"));
        }
        let text = read_held(&folder, &header.script, MAX_SCRIPT as u64).map_err(unread)?;
        let version = Version::read(header, text).map_err(|e| wrong(&e))?;
        if version.digest() != digest {
            return Err(wrong("its files are not those that were approved"));
        }
        Ok(version)
    }

    /// Takes out each version that nothing names and that was last in an
    /// account 90 days ago. `held`: whether a session that Luna runs on the
    /// account has been running since then, and may have its path. `named`:
    /// whether an account's files have the version, whoever wrote it there. An
    /// error, that this cannot be told, keeps it.
    pub fn sweep(
        &self,
        index: &mut Index,
        now: u64,
        held: impl Fn(&str, u64) -> bool,
        named: impl Fn(&str) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let root = match Dir::open_itself(&self.root) {
            Ok(root) => root,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(self.failed(e)),
        };
        let _ = root.sweep_temps(INDEX_FILE);
        let before = index.versions.clone();
        let mut there = BTreeSet::new();
        for (name, kind) in root.entries().map_err(|e| self.failed(e))? {
            if kind != EntryKind::Directory || !is_digest(&name) {
                continue;
            }
            // One that no index speaks of has its days from now on.
            let used = index.versions.entry(name.clone()).or_insert_with(|| Used { last: now, ..Used::default() }).clone();
            let old = now.saturating_sub(used.last) > KEPT;
            if old && !index.names(&name) && !used.accounts.iter().any(|account| held(account, used.last)) {
                let removed = match named(&name) {
                    Ok(false) => root.remove_tree(&name, None).map_err(|e| e.to_string()),
                    // It is in an account now: its days begin again.
                    Ok(true) => {
                        index.versions.entry(name.clone()).or_default().last = now;
                        there.insert(name);
                        continue;
                    }
                    Err(e) => Err(format!("an account may still run it: {e}")),
                };
                match removed {
                    Ok(_) => {
                        crate::log::info("library", &format!("took out the hook version {name}: in no account for 90 days"));
                        continue;
                    }
                    Err(e) => crate::log::warn("library", &format!("could not take out the hook version {name}: {e}")),
                }
            }
            there.insert(name);
        }
        index.versions.retain(|digest, _| there.contains(digest));
        Ok(index.versions != before)
    }
}

/// The link or file itself, never what it leads to.
fn remove_link(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
}

pub(super) fn is_digest(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A plain file of one name in a held folder, of at most `max` bytes. What is
/// there and is not that is `InvalidData`; any other error says nothing of it.
pub(super) fn read_held(dir: &Dir, name: &str, max: u64) -> std::io::Result<Vec<u8>> {
    let not = |why: String| std::io::Error::new(ErrorKind::InvalidData, why);
    let read = || {
        let file = dir.open_file(name)?.ok_or(ErrorKind::NotFound)?;
        if !Dir::single_link(&file)? {
            return Err(not("it has more than one name".into()));
        }
        let mut bytes = Vec::new();
        file.take(max + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max {
            return Err(not(format!("it is over {max} bytes")));
        }
        Ok(bytes)
    };
    read().map_err(|e: std::io::Error| std::io::Error::new(e.kind(), format!("{name}: {e}")))
}
