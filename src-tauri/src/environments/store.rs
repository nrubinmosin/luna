use super::{digest, hex, EnvironmentRecord, FLAVOR};
use crate::held::Dir;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub(crate) const DIRECTORY: &str = "docker-environments";
const REGISTRY: &str = "registry.json";
const LOCK: &str = "registry.lock";
const MAX: u64 = 1 << 20;
// Older journals could have recorded IDs recovered by name. Do not trust
// those receipts under the create-output-only rule.
const SCHEMA: u32 = 3;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub record: EnvironmentRecord,
    pub image_id: String,
    pub core_hash: String,
    pub volume_created: Option<String>,
    pub seed_id: Option<String>,
    pub seeded: bool,
    pub seed_removed: bool,
    pub ready: bool,
    #[serde(default)]
    pub maintenance: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub control: bool,
    pub recovery: bool,
    // Schema 3 also has entries that predate recording why creation stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_reason: Option<RecoveryReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub named_core: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<super::update::Journal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removal: Option<Removal>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Removal {
    pub nonce: String,
    pub phase: RemovalPhase,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(super) enum RemovalPhase {
    RemovingContainers,
    RemovingVolume,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(super) enum RecoveryReason {
    MissingVolumeReceipt,
    MissingSeedReceipt,
    MissingContainerReceipt,
    NameConflict,
    WrongVolume,
    ReplacedVolume,
}

impl Entry {
    pub fn missing_receipt(&self) -> bool {
        self.recovery
            && !self.ready
            && self.record.container_id.is_none()
            && match self.recovery_reason {
                // A conflicting volume can surface before Luna has any creation receipt.
                Some(RecoveryReason::MissingVolumeReceipt | RecoveryReason::WrongVolume) => self.volume_created.is_none(),
                Some(RecoveryReason::MissingSeedReceipt) => self.volume_created.is_some() && self.seed_id.is_none(),
                Some(RecoveryReason::MissingContainerReceipt) => self.seeded,
                _ => false,
            }
    }
}

pub(super) struct Store {
    pub(super) dir: Dir,
    _lock: StoreLock,
    root: PathBuf,
    pub entries: Vec<Entry>,
}

pub(super) struct StoreLock(File);

impl StoreLock {
    fn take(path: &Path) -> Result<Self, String> {
        Self::acquire(path, false, 0)
    }

    fn acquire(path: &Path, shared: bool, wait_ms: u64) -> Result<Self, String> {
        let lock = crate::secret::open_private(path).map_err(|e| e.to_string())?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
        loop {
            let result = if shared { lock.try_lock_shared() } else { lock.try_lock() };
            match result {
                Ok(()) => return Ok(Self(lock)),
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(std::fs::TryLockError::WouldBlock) => return Err("another Docker environment operation is in progress".into()),
                Err(std::fs::TryLockError::Error(e)) => return Err(e.to_string()),
            }
        }
    }
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        // On Unix a child briefly inherits the file description between
        // fork and close-on-exec. End the lock here, not when that last
        // description closes, so a finished operation cannot look busy.
        let _ = self.0.unlock();
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    schema: u32,
    flavor: String,
    entries: Vec<Entry>,
}

impl Store {
    /// Settings only needs the last committed registry. The writer renames
    /// whole files into place, so an attach holding the lock cannot hide
    /// either the selected target or the route back to This PC.
    pub fn snapshot(root: &Path) -> Result<Vec<Entry>, String> {
        let root = Dir::open_itself(root).map_err(|e| e.to_string())?;
        let Some(dir) = root.read_child(DIRECTORY).map_err(|e| e.to_string())? else { return Ok(Vec::new()) };
        Self::load(&dir)
    }

    pub fn open(root: &Path) -> Result<Self, String> {
        Dir::open_itself(root).map_err(|e| e.to_string())?;
        let path = root.join(DIRECTORY);
        crate::secret::private_dir(&path).map_err(|e| e.to_string())?;
        let dir = Dir::open_itself(&path).map_err(|e| e.to_string())?;
        // Only short registry transactions wait for another commit.
        // Never wait on a target lock while holding registry.lock.
        let lock = StoreLock::acquire(&path.join(LOCK), false, 300)?;
        let entries = Self::load(&dir)?;
        // Only this registry's interrupted writes, and only while locked.
        dir.sweep_temps(REGISTRY).map_err(|e| e.to_string())?;
        Ok(Self { dir, _lock: lock, root: root.into(), entries })
    }

    pub(super) fn maintenance(root: &Path, id: &super::EnvironmentId) -> Result<StoreLock, String> {
        StoreLock::take(&root.join(DIRECTORY).join(format!("maintenance-{}.lock", id.as_str())))
    }

    /// An observer never waits for foreground work. A foreground owner
    /// waits only for the inspection already in the guest, without
    /// holding the registry or letting a second observer cut in line.
    pub(super) fn observing(root: &Path, id: &super::EnvironmentId) -> Result<StoreLock, String> {
        // Serialize the nonblocking ownership check with Target::claim.
        // Never hold maintenance when a foreground actor can try to claim.
        let _registry = Store::open(root)?;
        let inspection = Self::inspection(root, id, false)?;
        drop(Self::maintenance(root, id)?);
        Ok(inspection)
    }

    fn inspection(root: &Path, id: &super::EnvironmentId, foreground: bool) -> Result<StoreLock, String> {
        StoreLock::acquire(&root.join(DIRECTORY).join(format!("inspect-{}.lock", id.as_str())), false, if foreground { 5000 } else { 0 })
    }

    /// A retry shares only the final launch gate. Maintenance closes it
    /// after taking the target lock and before inspecting the PID namespace.
    pub(super) fn relay_gate(root: &Path, id: &super::EnvironmentId, shared: bool) -> Result<StoreLock, String> {
        StoreLock::acquire(&root.join(DIRECTORY).join(format!("relay-{}.lock", id.as_str())), shared, if shared { 0 } else { 3000 })
    }

    // A pull or swap must not hold registry.lock. Only advancing the
    // signed image floor conflicts with creates, which can run together.
    pub(super) fn image_lock(&self, shared: bool) -> Result<StoreLock, String> {
        StoreLock::acquire(&self.root.join(DIRECTORY).join("image-floor.lock"), shared, 0)
    }

    fn load(dir: &Dir) -> Result<Vec<Entry>, String> {
        let Some(file) = dir.open_file(REGISTRY).map_err(|e| e.to_string())? else { return Ok(Vec::new()) };
        crate::secret::private_file(&file).map_err(|e| e.to_string())??;
        let mut bytes = Vec::new();
        file.take(MAX + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX {
            return Err("Docker environment registry exceeds its size limit".into());
        }
        let registry: Registry = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if registry.schema != SCHEMA || registry.flavor != FLAVOR {
            return Err("wrong Docker environment registry schema or build flavor".into());
        }
        for (i, entry) in registry.entries.iter().enumerate() {
            let r = &entry.record;
            if r.volume != r.name.volume()
                || !digest(&r.image_digest)
                || (!cfg!(luna_test) && r.image_version == 0)
                || !digest(&entry.image_id)
                || !hex(&entry.core_hash, 64)
                || r.engine_id.is_empty()
                || r.container_id.as_ref().is_some_and(|id| !hex(id, 64) || !entry.seeded)
                || entry.seed_id.as_ref().is_some_and(|id| !hex(id, 64) || entry.volume_created.is_none())
                || (entry.seeded && entry.seed_id.is_none())
                || (entry.seed_removed && r.container_id.is_none())
                || (entry.ready && !entry.seed_removed)
                || entry.slot.as_ref().is_some_and(|slot| !hex(slot, 32) || !entry.ready)
                || (entry.recovery_reason.is_some() && !entry.recovery)
                || entry.removal.as_ref().is_some_and(|j| {
                    entry.update.is_some()
                        || entry.recovery
                        || !hex(&j.nonce, 32)
                        || entry.volume_created.as_ref().is_none_or(String::is_empty)
                        || (j.phase == RemovalPhase::RemovingContainers && entry.seed_id.is_none())
                })
                || entry.update.as_ref().is_some_and(|update| {
                    !entry.ready
                        || entry.volume_created.is_none()
                        || !update.valid()
                        || entry.slot.as_ref() == Some(&update.nonce)
                        || (update.candidate.is_some() && update.candidate == r.container_id)
                })
                || registry.entries[..i].iter().any(|e| e.record.id == r.id || e.record.name == r.name)
            {
                return Err("invalid Docker environment registry entry".into());
            }
        }
        Ok(registry.entries)
    }

    pub fn save(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec(&Registry { schema: SCHEMA, flavor: FLAVOR.into(), entries: self.entries.clone() })
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX {
            return Err("Docker environment registry is full".into());
        }
        self.replace(REGISTRY, &bytes)
    }

    // Both journals use the same cross-process lock and publish complete records.
    pub(super) fn replace(&self, destination: &str, bytes: &[u8]) -> Result<(), String> {
        self.dir.sweep_temps(destination).map_err(|e| e.to_string())?;
        let name = format!("{destination}.{}.tmp", crate::secret::random_hex(16));
        let mut file = self.dir.create_new(&name, true).map_err(|e| e.to_string())?;
        let result = (|| -> io::Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            self.dir.rename(&self.dir, &file, &name, destination, true)?;
            #[cfg(unix)]
            self.dir.sync()?;
            Ok(())
        })();
        if result.is_err() {
            self.dir.remove_file(&file, &name);
        }
        result.map_err(|e| e.to_string())
    }
}

/// Long operations keep just one receipt and its maintenance lock. Each
/// checkpoint reloads the latest registry and edits only that receipt.
/// A stale writer must never restore a deleted row or undo a sibling's work.
pub(super) struct Target {
    pub(super) root: PathBuf,
    _maintenance: StoreLock,
    committed: Vec<u8>,
    pub entry: Entry,
}

impl Target {
    pub fn open(root: &Path, id: &super::EnvironmentId) -> Result<Self, String> {
        let target = Self::claim(root, id)?;
        drop(Store::inspection(root, id, true)?);
        Ok(target)
    }

    fn claim(root: &Path, id: &super::EnvironmentId) -> Result<Self, String> {
        let store = Store::open(root)?;
        let entry = store.entries.iter().find(|e| e.record.id == *id).ok_or("Unknown Docker environment")?;
        Self::lock(root, entry.clone())
    }

    pub fn insert(root: &Path, entry: Entry) -> Result<Self, String> {
        let mut store = Store::open(root)?;
        if store.entries.iter().any(|e| e.record.name == entry.record.name || e.record.id == entry.record.id) {
            return Err("The environment was already registered. Check Settings again.".into());
        }
        let target = Self::lock(root, entry)?;
        store.entries.push(target.entry.clone());
        store.save()?;
        Ok(target)
    }

    fn lock(root: &Path, entry: Entry) -> Result<Self, String> {
        let maintenance = Store::maintenance(root, &entry.record.id)?;
        let committed = serde_json::to_vec(&entry).map_err(|e| e.to_string())?;
        Ok(Self { root: root.into(), _maintenance: maintenance, committed, entry })
    }

    fn current(&self) -> Result<(Store, usize), String> {
        let store = Store::open(&self.root)?;
        let i = store.entries.iter().position(|e| e.record.id == self.entry.record.id).ok_or("The environment disappeared")?;
        if serde_json::to_vec(&store.entries[i]).map_err(|e| e.to_string())? != self.committed {
            return Err("The environment changed during maintenance.".into());
        }
        Ok((store, i))
    }

    pub fn save(&mut self) -> Result<(), String> {
        let (mut store, i) = self.current()?;
        store.entries[i] = self.entry.clone();
        store.save()?;
        self.committed = serde_json::to_vec(&self.entry).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn remove(self) -> Result<(), String> {
        let (mut store, i) = self.current()?;
        store.entries.remove(i);
        store.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoints_merge_across_targets_even_after_a_removal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let a = Target::insert(root, super::super::driver::test_creation_entry("a")).unwrap();
        let mut b = Target::insert(root, super::super::driver::test_creation_entry("b")).unwrap();
        assert!(Target::open(root, &a.entry.record.id).is_err());
        assert!(Target::insert(root, super::super::driver::test_creation_entry("a")).is_err());
        a.remove().unwrap();
        b.entry.volume_created = Some("time".into());
        b.save().unwrap();
        let snapshot = Store::snapshot(root).unwrap();
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot[0].record.id, b.entry.record.id);
        assert_eq!(snapshot[0].volume_created.as_deref(), Some("time"));
    }

    #[test]
    fn foreground_waits_for_observation_without_holding_the_registry() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let id = Target::insert(root, super::super::driver::test_creation_entry("a")).unwrap().entry.record.id;
        let active = Store::observing(root, &id).unwrap();
        let target = Target::claim(root, &id).unwrap();
        assert!(Store::observing(root, &id).is_err());
        std::thread::scope(|scope| {
            let preparing = scope.spawn(|| Store::inspection(root, &id, true));
            assert!(Store::open(root).is_ok());
            assert!(!preparing.is_finished());
            drop(active);
            assert!(preparing.join().unwrap().is_ok());
            assert!(Store::observing(root, &id).is_err());
            drop(target);
            assert!(Store::observing(root, &id).is_ok());
        });
    }

    #[test]
    fn maintenance_closes_only_its_own_relay_gate() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let a = Target::insert(root, super::super::driver::test_creation_entry("a")).unwrap();
        let b = Target::insert(root, super::super::driver::test_creation_entry("b")).unwrap();
        let gate = Store::relay_gate(root, &a.entry.record.id, false).unwrap();
        assert!(Store::relay_gate(root, &a.entry.record.id, true).is_err());
        assert!(Store::relay_gate(root, &b.entry.record.id, true).is_ok());
        drop(gate);
        let _ui = Store::relay_gate(root, &a.entry.record.id, true).unwrap();
        assert!(Store::relay_gate(root, &a.entry.record.id, true).is_ok());
    }

    #[test]
    fn changed_receipt_is_never_overwritten_or_removed() {
        let dir = tempfile::tempdir().unwrap();
        let mut target = Target::insert(dir.path(), super::super::driver::test_creation_entry("work")).unwrap();
        let mut other = Store::open(dir.path()).unwrap();
        other.entries[0].core_hash = "e".repeat(64);
        other.save().unwrap();
        drop(other);
        assert!(target.save().is_err());
        assert!(target.remove().is_err());
        assert_eq!(Store::snapshot(dir.path()).unwrap()[0].core_hash, "e".repeat(64));
    }

    #[test]
    fn concurrent_creates_pin_the_floor_without_holding_the_registry() {
        let dir = tempfile::tempdir().unwrap();
        let first = Store::open(dir.path()).unwrap().image_lock(true).unwrap();
        let second = Store::open(dir.path()).unwrap().image_lock(true).unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert!(store.image_lock(false).is_err());
        drop(first);
        assert!(store.image_lock(false).is_err());
        drop(second);
        assert!(store.image_lock(false).is_ok());
    }

    #[test]
    fn settings_can_read_the_committed_registry_while_attach_holds_the_lock() {
        let root = tempfile::tempdir().unwrap();
        assert!(Store::snapshot(root.path()).unwrap().is_empty());
        let mut writer = Store::open(root.path()).unwrap();
        let name = super::super::EnvironmentName::try_from("work".to_owned()).unwrap();
        let id = super::super::fresh_id();
        let digest = format!("sha256:{}", "a".repeat(64));
        writer.entries.push(Entry {
            record: EnvironmentRecord {
                id: id.clone(),
                volume: name.volume(),
                name,
                engine_id: "engine".into(),
                image_digest: digest.clone(),
                image_version: 1,
                container_id: None,
            },
            image_id: digest,
            core_hash: "b".repeat(64),
            volume_created: None,
            seed_id: None,
            seeded: false,
            seed_removed: false,
            ready: false,
            recovery: false,
            recovery_reason: None,
            slot: None,
            named_core: false,
            maintenance: 0,
            control: false,
            update: None,
            removal: None,
        });
        assert!(Store::snapshot(root.path()).unwrap().is_empty());
        writer.save().unwrap();
        assert_eq!(Store::snapshot(root.path()).unwrap()[0].record.id, id);
        assert!(Store::open(root.path()).is_err());
    }

    #[test]
    fn a_registry_from_the_name_recovery_schema_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).unwrap();
        let mut file = store.dir.create_new(REGISTRY, true).unwrap();
        serde_json::to_writer(&mut file, &Registry { schema: 2, flavor: FLAVOR.into(), entries: Vec::new() }).unwrap();
        drop(file);
        drop(store);
        assert_eq!(Store::open(root.path()).err().unwrap(), "wrong Docker environment registry schema or build flavor");
    }

    #[cfg(unix)]
    #[test]
    fn a_finished_operation_releases_the_lock_even_with_an_inherited_descriptor() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).unwrap();
        let inherited = store._lock.0.try_clone().unwrap();
        assert!(Store::open(root.path()).is_err());
        drop(store);
        assert!(Store::open(root.path()).is_ok());
        drop(inherited);
    }
}
