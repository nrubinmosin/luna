use super::{digest, hex, EnvironmentRecord, FLAVOR};
use crate::held::Dir;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub(super) const LEGACY: &str = "This environment was made by an older Luna version. Remove it and create it again.";

pub(crate) const DIRECTORY: &str = "docker-environments";
const REGISTRY: &str = "registry.json";
const LOCK: &str = "registry.lock";
/// How long a journal is tried again while a program holds it open
/// (`persist`), with `registry.lock` held.
const REPLACE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// How long a transaction waits for another's: longer than one may be held up
/// by such a program. No window waits here: each of its requests has a thread
/// of its own in the core.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
/// What the registry may grow to, and what a Luna up to 0.32.0 reads of it.
pub(super) const FULL_AT: u64 = 1 << 20;
/// What new rights, reservations and environments leave free below that, for
/// the journals of updates and removals.
const SPARE: u64 = 64 * 1024;
/// What is read. Only maintenance writes past `FULL_AT`, so that a registry
/// filled to it can still be worked on and emptied.
pub(super) const MAX: u64 = 2 << 20;
pub(super) const FULL: &str = "Docker environment registry is full";
// Older journals could have recorded IDs recovered by name. Do not trust
// those receipts under the create-output-only rule.
const SCHEMA: u32 = 6;
const NEWER: &str = "This Docker environment registry needs a newer version of Luna.";
const FAILURES: &str = "lifecycleFailures";
const GRANTS: &str = "grants";
const REPLACED: &str = "replacedImages";
const REMOVED: &str = "removedEnvironments";
#[cfg(windows)]
const BIND_RESERVATIONS: &str = "hostBindReservations";

#[cfg(windows)]
#[derive(Deserialize, Serialize)]
pub(super) struct BindReservation {
    pub engine: String,
    pub environment: String,
    pub observed: bool,
    pub created: u64,
    pub sources: Vec<luna_docker_proxy::host_bind::Source>,
}

#[cfg(windows)]
pub(super) type BindReservations = std::collections::BTreeMap<String, BindReservation>;

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Grants {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub host_read: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub network_joins: Vec<NetworkGrant>,
    #[serde(flatten)]
    extra: Extra,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NetworkGrant {
    pub engine: String,
    pub id: String,
    pub name: String,
}

type EnvironmentGrants = std::collections::BTreeMap<String, Grants>;

fn grants(extra: &Extra) -> EnvironmentGrants {
    extra
        .get(GRANTS)
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, row)| serde_json::from_value(row.clone()).ok().map(|row| (id.clone(), row)))
        .collect()
}

/// An image an update replaced, until it is cleaned away (update_driver.rs
/// `clean_images`). In the save that replaces it: whatever ends the core after
/// that, the next look finds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ReplacedImage {
    pub engine: String,
    pub id: String,
    pub digest: String,
}

/// An environment removed or forgotten here: what Docker still has of it
/// belongs to no Luna, which the entries alone no longer say.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Removed {
    pub engine: String,
    pub id: String,
}

fn rows<T: serde::de::DeserializeOwned>(extra: &Extra, key: &str) -> Vec<T> {
    let rows = extra.get(key).and_then(serde_json::Value::as_array).into_iter().flatten();
    rows.filter_map(|row| serde_json::from_value(row.clone()).ok()).collect()
}

/// Adds `row` to a list that stays short whatever becomes of its engines: the
/// oldest go first.
fn note<T: Serialize + serde::de::DeserializeOwned + PartialEq>(extra: &mut Extra, key: &str, row: T) -> Result<(), String> {
    let mut all = rows::<T>(extra, key);
    all.retain(|kept| *kept != row);
    all.push(row);
    all.drain(..all.len().saturating_sub(64));
    extra.insert(key.into(), serde_json::to_value(all).map_err(|why| why.to_string())?);
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct LifecycleFailures {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove: Option<String>,
}

type Failures = std::collections::BTreeMap<String, LifecycleFailures>;

fn failures(extra: &Extra) -> Failures {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Previous { removal: bool, message: String },
        Current(LifecycleFailures),
    }
    let rows: std::collections::BTreeMap<String, Stored> =
        extra.get(FAILURES).and_then(|value| serde_json::from_value(value.clone()).ok()).unwrap_or_default();
    rows.into_iter()
        .map(|(id, row)| {
            let mut row = match row {
                Stored::Previous { removal: true, message } => LifecycleFailures { remove: Some(message), ..Default::default() },
                Stored::Previous { removal: false, message } => LifecycleFailures { stop: Some(message), ..Default::default() },
                Stored::Current(row) => row,
            };
            // Earlier builds kept a refusal as work ran, which no longer
            // says how it is.
            for why in [&mut row.stop, &mut row.remove] {
                why.take_if(|why| luna_window::held_by_work(why));
            }
            (id, row)
        })
        .filter(|(_, row)| *row != LifecycleFailures::default())
        .collect()
}

// An additive field must survive another build's checkpoint. Sorted keys
// also keep the serialized receipt stable across independent reads.
pub(super) type Extra = std::collections::BTreeMap<String, serde_json::Value>;

// Keep pre-control receipts readable by the strict schema-5 decoder.
// A receipt requiring control must still fail closed on that build.
pub(super) fn no_seed(version: &u16) -> bool {
    *version == 0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migration: Option<Migration>,
    // Missing only on the original raw-engine layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar: Option<Sidecar>,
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
    #[serde(default, skip_serializing_if = "no_seed")]
    pub seed_version: u16,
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
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Removal {
    pub nonce: String,
    pub phase: RemovalPhase,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(super) enum RemovalPhase {
    RemovingContainers,
    RemovingVolume,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(super) enum RecoveryReason {
    MissingUpdateOriginal,
    MissingSidecarReceipt,
    MissingVolumeReceipt,
    MissingSeedReceipt,
    MissingContainerReceipt,
    NameConflict,
    WrongVolume,
    ReplacedVolume,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sidecar {
    pub version: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_created: Option<String>,
    // Creation stamps for bin, state and socket, in that order.
    pub volumes: Vec<String>,
    pub network: Option<String>,
    pub process: Option<Process>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Process {
    pub id: String,
    pub installer: bool,
    pub image: String,
    pub hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Migration {
    Retiring,
    Archive,
    CopyFrom { id: super::EnvironmentId, stamp: String },
}

impl Sidecar {
    pub fn new() -> Self {
        Self { version: 3, work_created: None, volumes: vec![], network: None, process: None }
    }

    fn valid(&self, e: &Entry) -> bool {
        (match self.version {
            1 => self.work_created.is_none(),
            2 | 3 => self.work_created.as_ref().map_or(e.seed_id.is_none(), |stamp| !stamp.is_empty() && e.volume_created.is_some()),
            _ => false,
        }) && self.volumes.len() <= 3
            && self.volumes.iter().all(|stamp| !stamp.is_empty())
            && (self.volumes.is_empty() || e.seeded)
            && self.network.as_ref().is_none_or(|id| self.volumes.len() == 3 && hex(id, 64))
            && (e.record.container_id.is_none() || self.network.is_some())
            && self.process.as_ref().is_none_or(|p| {
                e.record.container_id.is_some()
                    && hex(&p.id, 64)
                    && digest(&p.image)
                    && hex(&p.hash, 64)
                    && (p.image == e.image_id || e.update.as_ref().is_some_and(|j| j.image_id == p.image))
                    && Some(&p.id) != e.record.container_id.as_ref()
                    && Some(&p.id) != e.seed_id.as_ref()
                    && e.update.as_ref().and_then(|j| j.candidate.as_ref()) != Some(&p.id)
            })
    }
}

impl Entry {
    pub fn layout2(&self) -> bool {
        self.sidecar.as_ref().is_some_and(|s| s.version == 2)
    }
    pub fn layout3(&self) -> bool {
        self.sidecar.as_ref().is_some_and(|s| s.version == 3)
    }
    pub fn separate_projects(&self) -> bool {
        self.layout2() || self.layout3()
    }
    pub fn root(&self) -> String {
        if self.layout3() {
            super::HOME.into()
        } else {
            format!("{}{}/_data", super::VOLUME_PARENT, self.record.name.volume())
        }
    }
    pub fn home(&self) -> String {
        if self.layout3() {
            self.root()
        } else {
            format!("{}/home", self.root())
        }
    }
    pub fn projects(&self) -> String {
        if self.layout3() {
            super::PROJECTS.into()
        } else {
            format!("{}/work", self.root())
        }
    }
    pub fn data(&self) -> String {
        if self.layout3() {
            super::DATA.into()
        } else {
            format!("{}/luna", self.root())
        }
    }
    pub fn archive(&self) -> bool {
        matches!(self.migration, Some(Migration::Archive))
    }
    pub fn source(&self) -> Option<(&super::EnvironmentId, &str)> {
        match &self.migration {
            Some(Migration::CopyFrom { id, stamp }) => Some((id, stamp)),
            _ => None,
        }
    }
    pub fn require_current(&self) -> Result<(), String> {
        if self.layout3() {
            Ok(())
        } else {
            Err(LEGACY.into())
        }
    }

    fn valid_layout(&self, entries: &[Entry]) -> bool {
        let r = &self.record;
        if r.volume != if self.layout2() { r.name.versioned("luna") } else { r.name.volume() } {
            return false;
        }
        match &self.migration {
            Some(Migration::Archive | Migration::Retiring) => {
                !self.separate_projects() && self.ready && self.update.is_none() && (!self.recovery || self.missing_receipt())
            }
            Some(Migration::CopyFrom { id, stamp }) => {
                self.layout2()
                    && !self.seed_removed
                    && !stamp.is_empty()
                    && entries.iter().any(|e| {
                        e.archive()
                            && e.record.id == *id
                            && e.record.name == r.name
                            && e.record.engine_id == r.engine_id
                            && e.volume_created.as_ref() == Some(stamp)
                            && e.removal.is_none()
                    })
            }
            None => true,
        }
    }

    pub fn lost_candidate(&self) -> bool {
        self.recovery_reason == Some(RecoveryReason::NameConflict)
            && self.update.as_ref().is_some_and(|j| j.phase == super::update::Phase::Creating && j.candidate.is_none())
    }

    pub fn failed_copy(&self) -> bool {
        self.source().is_some() && self.recovery && self.recovery_reason.is_some()
    }

    pub fn missing_receipt(&self) -> bool {
        if self.recovery_reason == Some(RecoveryReason::MissingUpdateOriginal) {
            return self.recovery && self.update.as_ref().is_some_and(|j| !j.phase.verified() && j.candidate.is_some());
        }
        if self.lost_candidate() || self.failed_copy() {
            return true;
        }
        if self.recovery_reason == Some(RecoveryReason::MissingSidecarReceipt) {
            return self.recovery && self.sidecar.is_some();
        }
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
    extra: Extra,
}

/// What a refused lock says. A caller that may wait for the target matches it.
pub(super) const BUSY: &str = "another Docker environment operation is in progress";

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
                Err(std::fs::TryLockError::WouldBlock) => return Err(BUSY.into()),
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
struct Registry {
    schema: u32,
    flavor: String,
    entries: Vec<Entry>,
    #[serde(flatten)]
    extra: Extra,
}

enum Loaded {
    Current(Registry),
    Newer,
}

impl Loaded {
    fn empty() -> Self {
        Self::Current(Registry { schema: SCHEMA, flavor: FLAVOR.into(), entries: Vec::new(), extra: Extra::new() })
    }

    fn current(self) -> Result<Registry, String> {
        match self {
            Self::Current(registry) => Ok(registry),
            Self::Newer => Err(NEWER.into()),
        }
    }
}

impl Store {
    #[cfg(windows)]
    pub fn bind_reservations(root: &Path) -> Result<BindReservations, String> {
        Self::read(root)?
            .current()?
            .extra
            .remove(BIND_RESERVATIONS)
            .map(serde_json::from_value)
            .transpose()
            .map(|rows| rows.unwrap_or_default())
            .map_err(|why| why.to_string())
    }

    #[cfg(windows)]
    pub fn write_bind_reservations(root: &Path, rows: BindReservations) -> Result<(), String> {
        let mut store = Self::open(root)?;
        store.extra.insert(BIND_RESERVATIONS.into(), serde_json::to_value(rows).map_err(|why| why.to_string())?);
        store.save()
    }
    pub fn grants(root: &Path) -> Result<EnvironmentGrants, String> {
        Ok(grants(&Self::read(root)?.current()?.extra))
    }

    pub(super) fn host_read_folders(root: &Path, id: &super::EnvironmentId) -> Option<Vec<String>> {
        let registry = Self::read(root).ok()?.current().ok()?;
        if !registry.entries.iter().any(|e| e.record.id == *id && e.removal.is_none()) {
            return None;
        }
        // A missing grant is an empty list. A damaged grant or registry is unknown.
        let Some(rows) = registry.extra.get(GRANTS) else { return Some(Vec::new()) };
        match rows.as_object()?.get(id.as_str()) {
            Some(row) => serde_json::from_value::<Grants>(row.clone()).ok().map(|grant| grant.host_read),
            None => Some(Vec::new()),
        }
    }

    /// Gives an environment a right, where `check` allows it and it is not
    /// being removed.
    pub fn give_grants(
        root: &Path,
        id: &super::EnvironmentId,
        check: impl FnOnce(&Entry) -> bool,
        edit: impl FnOnce(&mut Grants) -> Result<(), String>,
    ) -> Result<(), String> {
        Self::edit_grants(root, id, |entry| entry.removal.is_none() && check(entry), edit)
    }

    /// Changes what an environment may use, where `check` allows it. A right
    /// is taken back from any; one is given by `give_grants`.
    pub fn edit_grants(
        root: &Path,
        id: &super::EnvironmentId,
        check: impl FnOnce(&Entry) -> bool,
        edit: impl FnOnce(&mut Grants) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut store = Self::open(root)?;
        if !store.entries.iter().find(|e| e.record.id == *id).is_some_and(check) {
            return Err("The Docker environment changed. Look at it again in Environments.".into());
        }
        let mut all = grants(&store.extra);
        let grant = all.entry(id.as_str().into()).or_default();
        let previous = grant.host_read.clone();
        edit(grant)?;
        let changed = grant.host_read != previous;
        store.extra.insert(GRANTS.into(), serde_json::to_value(all).map_err(|why| why.to_string())?);
        store.save()?;
        drop(store);
        if changed {
            super::monitor::facts_changed(id);
        }
        Ok(())
    }

    pub(super) fn lifecycle_failures(root: &Path) -> Result<Failures, String> {
        Ok(failures(&Self::read(root)?.current()?.extra))
    }

    pub(super) fn note_lifecycle(root: &Path, id: &super::EnvironmentId, removal: bool, failure: Option<&str>) -> Result<(), String> {
        let failure = failure.map(|message| message.chars().take(500).map(|c| if c.is_control() { ' ' } else { c }).collect());
        Self::edit_failures(root, id, |row| {
            *if removal { &mut row.remove } else { &mut row.stop } = failure;
        })
    }

    pub(super) fn clear_stopped_failure(root: &Path, id: &super::EnvironmentId, observed: &str) -> Result<(), String> {
        Self::edit_failures(root, id, |row| {
            if row.stop.as_deref() == Some(observed) {
                row.stop = None;
            }
        })
    }

    fn edit_failures(root: &Path, id: &super::EnvironmentId, edit: impl FnOnce(&mut LifecycleFailures)) -> Result<(), String> {
        let mut store = Self::open(root)?;
        let mut all = failures(&store.extra);
        let before = all.get(id.as_str()).cloned().unwrap_or_default();
        let mut row = before.clone();
        if store.entries.iter().any(|entry| &entry.record.id == id) {
            edit(&mut row);
        } else {
            row = LifecycleFailures::default();
        }
        if row == before {
            return Ok(());
        }
        if row == LifecycleFailures::default() {
            all.remove(id.as_str());
        } else {
            all.insert(id.as_str().into(), row);
        }
        store.extra.insert(FAILURES.into(), serde_json::to_value(all).map_err(|why| why.to_string())?);
        store.save_maintenance()
    }
    /// The images updates replaced, and the environments removed.
    pub(super) fn leftovers(root: &Path) -> Result<(Vec<ReplacedImage>, Vec<Removed>), String> {
        let extra = Self::read(root)?.current()?.extra;
        let images = rows::<ReplacedImage>(&extra, REPLACED).into_iter().filter(|image| digest(&image.id) && digest(&image.digest));
        Ok((images.collect(), rows(&extra, REMOVED)))
    }

    /// Takes off the lists what is no longer on the engine.
    pub(super) fn cleaned(root: &Path, images: &[ReplacedImage], removed: &[Removed]) -> Result<(), String> {
        if images.is_empty() && removed.is_empty() {
            return Ok(());
        }
        let mut store = Self::open(root)?;
        let mut left = rows::<ReplacedImage>(&store.extra, REPLACED);
        left.retain(|image| !images.contains(image));
        store.extra.insert(REPLACED.into(), serde_json::to_value(left).map_err(|why| why.to_string())?);
        let mut left = rows::<Removed>(&store.extra, REMOVED);
        left.retain(|environment| !removed.contains(environment));
        store.extra.insert(REMOVED.into(), serde_json::to_value(left).map_err(|why| why.to_string())?);
        store.save()
    }

    /// Settings only needs the last committed registry. The writer renames
    /// whole files into place, so an attach holding the lock cannot hide
    /// either the selected target or the route back to This PC.
    pub fn snapshot(root: &Path) -> Result<Vec<Entry>, String> {
        Ok(Self::read(root)?.current()?.entries)
    }

    // Only the compatible core can observe a newer registry. Let it
    // replace us. Missing or corrupt evidence within our schema still
    // holds automatic shutdown.
    pub fn monitored(root: &Path) -> Result<Option<Vec<Entry>>, String> {
        match Self::read(root)? {
            Loaded::Current(registry) => Ok(Some(registry.entries)),
            Loaded::Newer => Ok(None),
        }
    }

    fn read(root: &Path) -> Result<Loaded, String> {
        let root = Dir::open_itself(root).map_err(|e| e.to_string())?;
        let Some(dir) = root.read_child(DIRECTORY).map_err(|e| e.to_string())? else { return Ok(Loaded::empty()) };
        Self::load(&dir)
    }

    pub fn open(root: &Path) -> Result<Self, String> {
        Dir::open_itself(root).map_err(|e| e.to_string())?;
        let path = root.join(DIRECTORY);
        crate::secret::private_dir(&path).map_err(|e| e.to_string())?;
        let dir = Dir::open_itself(&path).map_err(|e| e.to_string())?;
        // Only short registry transactions wait for another commit.
        // Never wait on a target lock while holding registry.lock.
        let lock = StoreLock::acquire(&path.join(LOCK), false, LOCK_WAIT.as_millis() as u64)?;
        let Registry { entries, extra, .. } = Self::load(&dir)?.current()?;
        // Only this registry's interrupted writes, and only while locked.
        dir.sweep_temps(REGISTRY).map_err(|e| e.to_string())?;
        Ok(Self { dir, _lock: lock, root: root.into(), entries, extra })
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

    fn load(dir: &Dir) -> Result<Loaded, String> {
        let Some(file) = dir.open_file(REGISTRY).map_err(|e| e.to_string())? else { return Ok(Loaded::empty()) };
        crate::secret::private_file(&file).map_err(|e| e.to_string())??;
        let mut bytes = Vec::new();
        file.take(MAX + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX {
            return Err("Docker environment registry exceeds its size limit".into());
        }
        // A future schema may also change the shape of entries or
        // introduce unknown enum variants. Read the header independently.
        #[derive(Deserialize)]
        struct Header {
            schema: u32,
            flavor: String,
        }
        let header: Header = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if header.flavor == FLAVOR && header.schema > SCHEMA {
            return Ok(Loaded::Newer);
        }
        if !matches!(header.schema, 3..=SCHEMA) || header.flavor != FLAVOR {
            return Err("wrong Docker environment registry schema or build flavor".into());
        }
        let registry: Registry = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        for (i, entry) in registry.entries.iter().enumerate() {
            let r = &entry.record;
            if (header.schema == 3 && entry.sidecar.is_some())
                || (header.schema < 5 && (entry.migration.is_some() || entry.layout2()))
                || (header.schema < SCHEMA && entry.layout3())
                || entry.sidecar.as_ref().is_some_and(|s| !s.valid(entry))
                || !entry.valid_layout(&registry.entries)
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
                        || (entry.recovery && !entry.missing_receipt())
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
                || registry.entries[..i].iter().any(|e| {
                    e.record.id == r.id || e.record.volume == r.volume || (e.record.name == r.name && !e.archive() && !entry.archive())
                })
            {
                return Err("invalid Docker environment registry entry".into());
            }
        }
        Ok(Loaded::Current(registry))
    }

    /// Saves something new, or something taken away: a registry past the limit
    /// may stay so as long as it does not grow.
    pub fn save(&self) -> Result<(), String> {
        self.write(FULL_AT - SPARE)
    }

    /// Saves what must not fail for want of room: the receipts and journals of
    /// an environment already registered, and its removal.
    pub(super) fn save_maintenance(&self) -> Result<(), String> {
        self.write(MAX)
    }

    fn write(&self, limit: u64) -> Result<(), String> {
        let bytes = serde_json::to_vec(&Registry {
            schema: SCHEMA,
            flavor: FLAVOR.into(),
            entries: self.entries.clone(),
            extra: self.extra.clone(),
        })
        .map_err(|e| e.to_string())?;
        let size = bytes.len() as u64;
        if size > limit {
            let file = self.dir.open_file(REGISTRY).map_err(|e| e.to_string())?;
            let before = file.map_or(Ok(0), |file| file.metadata().map(|meta| meta.len())).map_err(|e| e.to_string())?;
            if size > before.min(MAX) {
                return Err(FULL.into());
            }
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
            persist(|| self.dir.rename(&self.dir, &file, &name, destination, true))?;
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

#[cfg(test)]
thread_local! {
    /// For this test thread: no journal is replaced, as a program that holds
    /// it open for longer than Luna waits refuses it on Windows.
    pub(super) static NO_REPLACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `replace`, tried for `REPLACE_WAIT` while Windows refuses it: it does so
/// while anyone has the file open, however shared, and Luna itself reads the
/// registry without its lock (`snapshot`). A reader holds it for a moment
/// only, and a receipt that is not written leaves an operation in Docker half
/// recorded.
fn persist(mut replace: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    #[cfg(test)]
    if NO_REPLACE.get() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let until = std::time::Instant::now() + REPLACE_WAIT;
    loop {
        match replace() {
            Err(e) if held_open(&e) && std::time::Instant::now() < until => std::thread::sleep(std::time::Duration::from_millis(50)),
            done => return done,
        }
    }
}

/// `ERROR_ACCESS_DENIED`, which a rename onto an open file gets, or
/// `ERROR_SHARING_VIOLATION`.
fn held_open(e: &io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32))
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
        if store
            .entries
            .iter()
            .any(|e| e.record.name == entry.record.name || e.record.volume == entry.record.volume || e.record.id == entry.record.id)
        {
            return Err("The environment was already registered. See it in Environments.".into());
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
        // Never publish a dangling candidate image to the shared registry,
        // even if a future maintenance path forgets to retire its proxy.
        if self.entry.sidecar.as_ref().is_some_and(|s| !s.valid(&self.entry)) {
            return Err("The sidecar receipt does not match this environment.".into());
        }
        let (mut store, i) = self.current()?;
        let before = &store.entries[i];
        // A test build's local image is the developer's.
        if before.ready && before.record.image_digest != self.entry.record.image_digest && before.record.image_version != 0 {
            let (engine, id, digest) = (before.record.engine_id.clone(), before.image_id.clone(), before.record.image_digest.clone());
            note(&mut store.extra, REPLACED, ReplacedImage { engine, id, digest })?;
        }
        store.entries[i] = self.entry.clone();
        store.save_maintenance()?;
        self.committed = serde_json::to_vec(&self.entry).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn remove(self) -> Result<(), String> {
        let (mut store, i) = self.current()?;
        if store.entries.iter().any(|e| e.source().is_some_and(|(id, _)| id == &self.entry.record.id)) {
            return Err("The replacement still needs its source archive.".into());
        }
        let gone = store.entries.remove(i).record;
        note(&mut store.extra, REMOVED, Removed { engine: gone.engine_id, id: gone.id.as_str().into() })?;
        let mut all = failures(&store.extra);
        if all.remove(self.entry.record.id.as_str()).is_some() {
            store.extra.insert(FAILURES.into(), serde_json::to_value(all).map_err(|why| why.to_string())?);
        }
        match store.extra.get_mut(GRANTS) {
            Some(serde_json::Value::Object(all)) => {
                all.remove(self.entry.record.id.as_str());
            }
            Some(_) => {
                store.extra.remove(GRANTS);
            }
            None => {}
        }
        store.save_maintenance()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fills the registry to `size` bytes, as an older Luna may have left it.
    fn filled(root: &Path, size: u64) {
        let mut store = Store::open(root).unwrap();
        store.extra.insert("filler".into(), "".into());
        store.save().unwrap();
        let now = std::fs::metadata(root.join(DIRECTORY).join(REGISTRY)).unwrap().len();
        store.extra.insert("filler".into(), "x".repeat((size - now) as usize).into());
        store.save_maintenance().unwrap();
        assert_eq!(std::fs::metadata(root.join(DIRECTORY).join(REGISTRY)).unwrap().len(), size);
    }

    #[test]
    fn a_full_registry_takes_maintenance_and_nothing_new() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let entry = super::super::driver::test_creation_entry("work");
        let id = entry.record.id.clone();
        drop(Target::insert(root, entry).unwrap());
        let grant = |path: &str| {
            Store::edit_grants(
                root,
                &id,
                |_| true,
                |grants| {
                    grants.host_read = vec![path.into()];
                    Ok(())
                },
            )
        };
        grant(r"E:\fixtures\long").unwrap();
        filled(root, FULL_AT);
        let other = super::super::driver::test_creation_entry("other");
        assert_eq!(Target::insert(root, other).err().unwrap(), FULL);
        assert_eq!(grant(r"E:\fixtures\longer still").unwrap_err(), FULL);
        // Taking away goes on, though the registry stays over what is new.
        grant(r"E:\fixtures").unwrap();
        let mut target = Target::open(root, &id).unwrap();
        target.entry.extra.insert("journal".into(), "j".repeat(4000).into());
        target.save().unwrap();
        assert!(std::fs::metadata(root.join(DIRECTORY).join(REGISTRY)).unwrap().len() > FULL_AT);
        drop(target);
        Store::note_lifecycle(root, &id, true, Some("reason")).unwrap();
        Target::open(root, &id).unwrap().remove().unwrap();
        assert!(Store::snapshot(root).unwrap().is_empty());
        assert!(std::fs::metadata(root.join(DIRECTORY).join(REGISTRY)).unwrap().len() < FULL_AT);
        // What is read has an end too.
        std::fs::write(root.join(DIRECTORY).join(REGISTRY), vec![b' '; MAX as usize + 1]).unwrap();
        assert!(Store::snapshot(root).unwrap_err().contains("size limit"));
    }

    #[test]
    fn host_read_corrupt_grants_do_not_hide_other_rows_or_block_removal() {
        let dir = tempfile::tempdir().unwrap();
        let entry = super::super::driver::test_creation_entry("work");
        let id = entry.record.id.clone();
        drop(Target::insert(dir.path(), entry).unwrap());
        let mut store = Store::open(dir.path()).unwrap();
        store.extra.insert(GRANTS.into(), serde_json::json!({(id.as_str()):{"hostRead":4},"other":{"hostRead":[r"D:\okay"]}}));
        store.save().unwrap();
        drop(store);
        assert_eq!(Store::grants(dir.path()).unwrap()["other"].host_read, [r"D:\okay"]);
        assert_eq!(Store::host_read_folders(dir.path(), &id), None);
        Target::open(dir.path(), &id).unwrap().remove().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert!(store.extra[GRANTS].get(id.as_str()).is_none());
    }

    #[test]
    fn host_read_grants_persist_per_environment_without_changing_lifecycle_receipts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let first = super::super::driver::test_creation_entry("first");
        let second = super::super::driver::test_creation_entry("second");
        let a = first.record.id.clone();
        let b = second.record.id.clone();
        let before = serde_json::to_value(&first).unwrap();
        drop(Target::insert(root, first).unwrap());
        drop(Target::insert(root, second).unwrap());
        assert!(Store::grants(root).unwrap().is_empty());
        Store::edit_grants(
            root,
            &a,
            |_| true,
            |grants| {
                grants.host_read.push(r"E:\fixtures".into());
                grants.extra.insert("futureGrant".into(), serde_json::json!([1]));
                Ok(())
            },
        )
        .unwrap();
        Store::edit_grants(
            root,
            &a,
            |_| true,
            |grants| {
                grants.host_read.push(r"D:\fixtures".into());
                Ok(())
            },
        )
        .unwrap();
        let grants = Store::grants(root).unwrap();
        assert_eq!(grants[a.as_str()].host_read, [r"E:\fixtures", r"D:\fixtures"]);
        assert_eq!(Store::host_read_folders(root, &a).unwrap(), grants[a.as_str()].host_read);
        assert_eq!(Store::host_read_folders(root, &b), Some(vec![]));
        assert_eq!(grants[a.as_str()].extra["futureGrant"], serde_json::json!([1]));
        assert!(!grants.contains_key(b.as_str()));
        let current = Target::open(root, &a).unwrap();
        assert_eq!(serde_json::to_value(&current.entry).unwrap(), before);
        current.remove().unwrap();
        assert!(Store::grants(root).unwrap().is_empty());
        assert!(Store::edit_grants(root, &a, |_| true, |_| Ok(())).is_err());
    }

    #[test]
    fn a_right_is_taken_back_from_an_environment_whose_removal_broke_off() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut entry = super::super::driver::test_creation_entry("work");
        entry.volume_created = Some("then".into());
        entry.removal = Some(Removal { nonce: "a".repeat(32), phase: RemovalPhase::RemovingVolume, extra: Extra::new() });
        let id = entry.record.id.clone();
        drop(Target::insert(root, entry).unwrap());
        let mut store = Store::open(root).unwrap();
        store.extra.insert(GRANTS.into(), serde_json::json!({(id.as_str()):{"hostRead":[r"D:\fixtures"]}}));
        store.save().unwrap();
        drop(store);
        let folder = r"E:\fixtures".to_owned();
        #[cfg(windows)]
        assert!(super::super::host_read::give(root, &id, folder.clone()).is_err(), "no folder is given to it");
        let entry = Store::snapshot(root).unwrap().remove(0);
        assert!(super::super::approvals::keep(root, &entry, vec![], vec![folder]).is_err(), "nor what an approval remembers");
        assert_eq!(Store::grants(root).unwrap()[id.as_str()].host_read, [r"D:\fixtures"]);
        let taken = |grants: &mut Grants| {
            grants.host_read.clear();
            Ok(())
        };
        Store::edit_grants(root, &id, |_| true, taken).unwrap();
        assert!(Store::grants(root).unwrap()[id.as_str()].host_read.is_empty());
    }

    #[test]
    fn lifecycle_failure_survives_reopen_until_its_goal_is_verified() {
        use super::super::{coordinator::record_lifecycle, driver::lifecycle::Action};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let entry = super::super::driver::test_creation_entry("work");
        let id = entry.record.id.clone();
        drop(Target::insert(root, entry).unwrap());
        let refused = record_lifecycle::<()>(root, &id, Action::Remove, || Err("Remove refused".into()));
        assert_eq!(refused.unwrap_err(), "Remove refused");
        let refused = record_lifecycle::<()>(root, &id, Action::Stop, || Err("Stop refused".into()));
        assert_eq!(refused.unwrap_err(), "Stop refused");
        Store::clear_stopped_failure(root, &id, "Earlier refusal").unwrap();
        assert_eq!(Store::lifecycle_failures(root).unwrap()[id.as_str()].stop.as_deref(), Some("Stop refused"));
        record_lifecycle(root, &id, Action::Stop, || Ok(())).unwrap();
        let reopened = Store::open(root).unwrap();
        let remembered = &failures(&reopened.extra)[id.as_str()];
        assert_eq!(remembered.remove.as_deref(), Some("Remove refused"));
        assert_eq!(remembered.stop, None);
        drop(reopened);
        Store::note_lifecycle(root, &id, true, None).unwrap();
        assert!(Store::lifecycle_failures(root).unwrap().is_empty());
        // A refusal as work runs is over with that work, so none is kept.
        let busy = super::super::update::BUSY;
        let refused = record_lifecycle::<()>(root, &id, Action::Stop, || Err(format!("luna relay: maintenance refused: {busy}")));
        assert_eq!(refused.unwrap_err(), busy);
        assert!(Store::lifecycle_failures(root).unwrap().is_empty());
        Store::note_lifecycle(root, &id, false, Some(busy)).unwrap();
        assert!(Store::lifecycle_failures(root).unwrap().is_empty(), "one an earlier build kept");
        Store::note_lifecycle(root, &id, true, Some("Still busy")).unwrap();
        Target::open(root, &id).unwrap().remove().unwrap();
        assert!(Store::lifecycle_failures(root).unwrap().is_empty());
    }

    #[test]
    fn legacy_receipts_omit_new_fields_and_checkpoints_keep_extensions() {
        let mut entry = super::super::driver::test_creation_entry("a");
        entry.control = false;
        entry.seed_version = 0;
        entry.record.container_id = Some("d".repeat(64));
        entry.volume_created = Some("then".into());
        entry.seed_id = Some("e".repeat(64));
        entry.seeded = true;
        entry.seed_removed = true;
        entry.ready = true;
        entry.update = Some(super::super::update::Journal {
            phase: super::super::update::Phase::Planned,
            was_running: true,
            nonce: "f".repeat(32),
            image_id: entry.image_id.clone(),
            digest: entry.record.image_digest.clone(),
            version: 1,
            core_hash: entry.core_hash.clone(),
            candidate: None,
            control: false,
            seed_version: 0,
            extra: Extra::new(),
        });
        let id = entry.record.id.clone();
        let mut other = super::super::driver::test_creation_entry("b");
        other.volume_created = Some("then".into());
        other.removal = Some(Removal { nonce: "a".repeat(32), phase: RemovalPhase::RemovingVolume, extra: Extra::new() });
        let mut doc =
            serde_json::to_value(Registry { schema: SCHEMA, flavor: FLAVOR.into(), entries: vec![entry, other], extra: Extra::new() })
                .unwrap();
        let row = &mut doc["entries"][0];
        for field in ["control", "seed_version"] {
            assert!(row.get(field).is_none());
            assert!(row["update"].get(field).is_none());
        }
        row["future"] = serde_json::json!({"flag":false, "parts":[1, null]});
        row["record"]["future"] = "value".into();
        row["update"]["future"] = 42.into();
        doc["entries"][1]["removal"]["future"] = true.into();
        doc["future"] = serde_json::json!([{}, 2]);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        Store::open(root).unwrap().replace(REGISTRY, &serde_json::to_vec(&doc).unwrap()).unwrap();
        let mut target = Target::open(root, &id).unwrap();
        assert_eq!(target.entry.seed_version, 0);
        let update = target.entry.update.as_mut().unwrap();
        assert_eq!(update.seed_version, 0);
        update.was_running = false;
        target.save().unwrap();
        doc["entries"][0]["update"]["was_running"] = false.into();
        let saved = std::fs::read(root.join(DIRECTORY).join(REGISTRY)).unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&saved).unwrap(), doc);
    }

    #[test]
    fn schema_three_raw_receipts_upgrade_before_any_sidecar_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = Store::open(root).unwrap();
        let mut entry = super::super::driver::test_creation_entry("work");
        let encode = |e: &Entry| serde_json::to_vec(&serde_json::json!({"schema":3,"flavor":FLAVOR,"entries":[e]})).unwrap();
        store.replace(REGISTRY, &encode(&entry)).unwrap();
        drop(store);
        let mut store = Store::open(root).unwrap();
        assert!(store.entries[0].sidecar.is_none());
        entry.sidecar = Some(Sidecar { version: 1, network: None, work_created: None, volumes: vec![], process: None });
        store.replace(REGISTRY, &encode(&entry)).unwrap();
        assert!(Store::snapshot(root).is_err());
        let four = |e: &Entry| serde_json::to_vec(&serde_json::json!({"schema":4,"flavor":FLAVOR,"entries":[e]})).unwrap();
        store.replace(REGISTRY, &four(&entry)).unwrap();
        assert!(Store::snapshot(root).unwrap()[0].require_current().is_err());
        let mut split = entry.clone();
        split.sidecar.as_mut().unwrap().version = 2;
        split.record.volume = split.record.name.versioned("luna");
        store.replace(REGISTRY, &four(&split)).unwrap();
        assert!(Store::snapshot(root).is_err());
        let encode = |schema, e: &Entry| serde_json::to_vec(&serde_json::json!({"schema":schema,"flavor":FLAVOR,"entries":[e]})).unwrap();
        store.replace(REGISTRY, &encode(5, &split)).unwrap();
        assert!(Store::snapshot(root).unwrap()[0].require_current().is_err());
        let mut current = super::super::driver::test_creation_entry("modern");
        current.sidecar = Some(Sidecar::new());
        store.replace(REGISTRY, &encode(5, &current)).unwrap();
        assert!(Store::snapshot(root).is_err(), "layout 3 requires the new schema");
        store.replace(REGISTRY, &encode(SCHEMA, &current)).unwrap();
        assert!(Store::snapshot(root).unwrap()[0].require_current().is_ok());

        store.entries[0] = entry;
        store.save().unwrap();
        let bytes = store.dir.open_file(REGISTRY).unwrap().unwrap();
        let doc: serde_json::Value = serde_json::from_reader(bytes).unwrap();
        assert_eq!(doc["schema"], SCHEMA);
        assert!(Store::snapshot(root).unwrap()[0].sidecar.is_some());
    }

    #[test]
    fn only_a_newer_same_flavor_registry_can_defer_observation_to_a_newer_core() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let store = Store::open(root).unwrap();
        let write = |schema, flavor| {
            let bytes = serde_json::to_vec(&serde_json::json!({"schema":schema,"flavor":flavor,"entries":{"newShape":true}})).unwrap();
            store.replace(REGISTRY, &bytes).unwrap();
        };
        write(SCHEMA, FLAVOR);
        assert!(Store::monitored(root).is_err());
        write(SCHEMA + 1, "other");
        assert!(Store::monitored(root).is_err());
        write(SCHEMA + 1, FLAVOR);
        drop(store);
        assert_eq!(Store::snapshot(root).unwrap_err(), NEWER);
        assert_eq!(Store::open(root).err().unwrap(), NEWER);
        assert!(Store::monitored(root).unwrap().is_none());
    }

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
            migration: None,
            sidecar: None,
            record: EnvironmentRecord {
                id: id.clone(),
                volume: name.volume(),
                name,
                engine_id: "engine".into(),
                image_digest: digest.clone(),
                image_version: 1,
                extra: Extra::new(),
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
            seed_version: 0,
            extra: Extra::new(),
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
        serde_json::to_writer(&mut file, &Registry { schema: 2, flavor: FLAVOR.into(), entries: Vec::new(), extra: Extra::new() }).unwrap();
        drop(file);
        drop(store);
        assert_eq!(Store::open(root.path()).err().unwrap(), "wrong Docker environment registry schema or build flavor");
    }

    /// Any reader keeps Windows from replacing the file, Luna's own among
    /// them (held.rs `open_file` shares all there is).
    #[cfg(windows)]
    #[test]
    fn a_registry_a_program_holds_open_is_written_once_it_lets_go() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).unwrap();
        store.save().unwrap();
        let path = root.path().join(DIRECTORY).join(REGISTRY);
        let before = std::fs::read(&path).unwrap();
        let hold = || store.dir.open_file(REGISTRY).unwrap().unwrap();

        let reader = hold();
        let refused = store.replace(REGISTRY, b"next").unwrap_err();
        assert!(refused.contains("(os error 5)"), "{refused}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "a write that failed changes nothing");
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(left.iter().all(|name| !name.to_string_lossy().ends_with(".tmp")), "{left:?}");
        drop(reader);

        let reader = hold();
        let letting_go = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(reader);
        });
        store.replace(REGISTRY, b"next").unwrap();
        letting_go.join().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"next");
    }

    /// The first operation holds the registry's lock while it tries again; the
    /// second is not refused for that, and neither undoes the other's work.
    #[cfg(windows)]
    #[test]
    fn a_second_operation_outwaits_one_held_up_by_a_reader() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let [mut a, mut b] = ["a", "b"].map(|name| Target::insert(root, super::super::driver::test_creation_entry(name)).unwrap());
        let reader = Dir::open_itself(&root.join(DIRECTORY)).unwrap().open_file(REGISTRY).unwrap().unwrap();
        a.entry.volume_created = Some("first".into());
        b.entry.volume_created = Some("second".into());
        std::thread::scope(|scope| {
            let first = scope.spawn(|| a.save());
            let lock = root.join(DIRECTORY).join(LOCK);
            while StoreLock::take(&lock).is_ok() {
                std::thread::yield_now();
            }
            let second = scope.spawn(|| b.save());
            std::thread::sleep(std::time::Duration::from_millis(1200));
            assert!(!first.is_finished() && !second.is_finished());
            drop(reader);
            first.join().unwrap().unwrap();
            second.join().unwrap().unwrap();
        });
        let saved: Vec<_> = Store::snapshot(root).unwrap().into_iter().map(|e| e.volume_created.unwrap()).collect();
        assert_eq!(saved, ["first", "second"]);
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
