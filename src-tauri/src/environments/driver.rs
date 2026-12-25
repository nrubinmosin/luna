use super::{
    artifact::{self, VerifiedCore},
    digest, hex, image,
    process::{Docker, Input, SHORT, WELCOME_MAX},
    store::{Entry, RecoveryReason, Store, Target, DIRECTORY},
    EnvironmentId, EnvironmentName, EnvironmentRecord, ImageDescriptor, FLAVOR, GUEST_ENV, GUEST_VOLUME, SUFFIX, VOLUME_PARENT,
};
use crate::ipc::{self, Hello, Req, Res, Welcome};
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

#[path = "lifecycle_driver.rs"]
pub(crate) mod lifecycle;
#[path = "sidecar.rs"]
pub(super) mod sidecar;
#[path = "update_driver.rs"]
mod update;

const SOCKET: &str = "/var/run/docker.sock";
const SEED: &str = "/luna-seed";
const INITIALIZER: &str = "/usr/local/bin/init-volume.sh";
const RECOVERY: &str = "Docker environment needs recovery: resource origin could not be proved; no automatic adoption";
const WRONG_VOLUME: &str = "the Docker volume is not Luna's local environment volume";
const REPLACED_VOLUME: &str = "the Docker environment volume was replaced";
const OWNER: &str = "io.github.nrubinmosin.luna.environment";
const FLAVOR_LABEL: &str = "io.github.nrubinmosin.luna.flavor";
const LAYOUT_LABEL: &str = "io.github.nrubinmosin.luna.layout";
const ROLE: &str = "io.github.nrubinmosin.luna.role";
const GUARD: &str = "no-new-privileges=true";
const ENTRYPOINT: [&str; 3] = ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"];
const TRANSFER: Duration = Duration::from_secs(120);

fn image_pull_limit(cancelable_create: bool) -> Duration {
    Duration::from_secs(if cancelable_create { 3600 } else { 300 })
}

#[test]
fn only_cancelable_creates_get_the_long_pull_limit() {
    assert_eq!(image_pull_limit(true).as_secs(), 3600);
    assert_eq!(image_pull_limit(false).as_secs(), 300);
}

pub(crate) struct Driver {
    root: PathBuf,
    docker: Docker,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum State {
    Provisioning,
    Recovery,
    Stopped,
    Running,
}

pub(crate) struct Inspection {
    pub record: EnvironmentRecord,
    pub state: State,
}

pub(crate) struct RelayCommand<'a> {
    driver: &'a Driver,
    id: EnvironmentId,
    container: String,
}

#[derive(Debug)]
pub(crate) enum RelayError {
    Changed,
    Unavailable(String),
}

pub(crate) enum OutageRecovery {
    Running(Option<String>),
    Stopped(Option<String>),
}

impl From<String> for RelayError {
    fn from(why: String) -> Self {
        Self::Unavailable(why)
    }
}

/// A failed discovery launch can involve a complete inspect and a new
/// process even when no typed seed refusal reaches the host.
#[derive(Debug)]
pub(super) enum ObserveError {
    Launch(String),
    Control(String),
    EngineUnavailable,
}

pub(super) const OBSERVATION_CHANGED: &str = "The environment changed.";
pub(crate) const ENGINE_UNAVAILABLE: &str = "Docker Desktop Linux engine unavailable:";
pub(super) const INVALID_ENGINE_INFO: &str = "Docker Desktop returned invalid engine information.";
pub(super) const EXPOSED: &str =
    "Docker TCP port 2375 is reachable. Turn off Expose daemon on tcp://localhost:2375 in Docker Desktop before starting an environment.";
pub(super) const PAUSED: &str = "The Docker container is paused or restarting.";
pub(super) const UNSUPPORTED_ENGINE: &str =
    "unsupported Docker engine; use local Docker Desktop Linux x86-64 with its default data directory";

impl From<String> for ObserveError {
    fn from(why: String) -> Self {
        if why.starts_with(ENGINE_UNAVAILABLE) {
            Self::EngineUnavailable
        } else {
            Self::Control(why)
        }
    }
}

impl RelayCommand<'_> {
    fn current(&self) -> Result<Entry, RelayError> {
        let entry = Store::snapshot(&self.driver.root)?
            .into_iter()
            .find(|e| e.record.id == self.id && e.record.container_id.as_ref() == Some(&self.container))
            .ok_or(RelayError::Changed)?;
        ready(&entry)?;
        Ok(entry)
    }

    /// Once the same engine answers again, check the pinned guest without
    /// starting it or attributing its exit to the engine outage.
    pub(crate) fn inspect_after_outage(&self) -> Result<OutageRecovery, RelayError> {
        let entry = self.current()?;
        let engine = Engine::new(&self.driver.docker)?;
        engine.check_entry(&entry)?;
        let _inspection = Store::observing(&self.driver.root, &self.id)?;
        self.current()?;
        if !engine.has_container(&self.container)? {
            return Err(RelayError::Changed);
        }
        let container = engine.inspect("container", &self.container)?;
        if container["Id"] == self.container.as_str() && container["State"]["Status"] == "dead" {
            return Ok(OutageRecovery::Stopped(Some("Docker reports the recorded guest container is dead".into())));
        }
        let state = verify_container(&entry, &self.container, false, &container)?;
        if state != State::Running {
            return Ok(OutageRecovery::Stopped(stopped_relay_fault(&container["State"])));
        }
        engine.existing(&entry)?;
        update::verify_hash(&engine, &entry)?;
        Ok(OutageRecovery::Running(relay_core_fault(engine.core_state(&entry)?).map(str::to_owned)))
    }

    /// The attach-only relay cannot start a core. Inspect the pinned ID
    /// without competing with maintenance for the target lock. Recheck
    /// the committed receipt and journals after slow Docker calls.
    pub(crate) fn start<T>(self, launch: impl FnOnce(Command) -> Result<T, String>) -> Result<T, RelayError> {
        let entry = self.current()?;
        let command = self.driver.relay_at_launch(&entry)?;
        let _launch = Store::relay_gate(&self.driver.root, &self.id, true)?;
        self.current()?;
        Ok(launch(command)?)
    }
}

fn stopped_relay_fault(state: &Value) -> Option<String> {
    if state["OOMKilled"] == true {
        return Some("Docker reports the guest container was killed after running out of memory".into());
    }
    let code = state["ExitCode"].as_i64()?;
    // The pinned entrypoint runs sleep under Tini. During a Desktop outage,
    // TERM and KILL are consistent with the engine shutting down containers.
    (state["Status"] == "exited" && !matches!(code, 0 | 137 | 143)).then(|| format!("the guest container exited with code {code}"))
}

fn relay_core_fault(state: GuestState) -> Option<&'static str> {
    match state {
        GuestState::Idle => Some("no guest core is running"),
        GuestState::Lost | GuestState::QuitPending => Some("the guest core's exit is unconfirmed"),
        GuestState::Live | GuestState::Quit => None,
    }
}

#[test]
fn a_guest_exit_after_an_engine_outage_keeps_its_own_cause() {
    for code in [0, 137, 143] {
        assert_eq!(stopped_relay_fault(&serde_json::json!({"Status":"exited","ExitCode":code})), None);
    }
    assert_eq!(stopped_relay_fault(&serde_json::json!({"Status":"created","ExitCode":1})), None);
    assert_eq!(
        stopped_relay_fault(&serde_json::json!({"Status":"exited","ExitCode":42})).as_deref(),
        Some("the guest container exited with code 42")
    );
    assert!(stopped_relay_fault(&serde_json::json!({"Status":"exited","ExitCode":137,"OOMKilled":true}))
        .unwrap()
        .contains("out of memory"));
    assert_eq!(relay_core_fault(GuestState::Quit), None);
    assert_eq!(relay_core_fault(GuestState::Idle), Some("no guest core is running"));
    assert_eq!(relay_core_fault(GuestState::Lost), Some("the guest core's exit is unconfirmed"));
}

impl Driver {
    pub(crate) fn new() -> Result<Self, String> {
        let root = crate::paths::data_dir();
        let config = root.join(DIRECTORY).join("docker-config");
        let docker = Docker::new(config.clone())?;
        let _store = Store::open(&root)?;
        crate::secret::private_dir(&config).map_err(|e| e.to_string())?;
        Ok(Self { root, docker })
    }

    #[cfg(not(luna_test))]
    pub(crate) fn supported_engine() -> Result<(), String> {
        Self::probe().map(drop)
    }

    pub(crate) fn probe() -> Result<(Self, String), String> {
        let driver = Self::without_registry()?;
        let id = Engine::identify(&driver.docker)?;
        Ok((driver, id))
    }

    fn without_registry() -> Result<Self, String> {
        let root = crate::paths::data_dir();
        let dir = root.join(DIRECTORY);
        let config = dir.join("docker-config");
        let docker = Docker::new(config.clone())?;
        // A probe does not take the registry lock or read its records.
        crate::held::Dir::open_itself(&root).map_err(|e| e.to_string())?;
        for path in [&dir, &config] {
            crate::secret::private_dir(path).map_err(|e| e.to_string())?;
        }
        Ok(Self { root, docker })
    }

    /// The host registry can be listed even with Docker shut down.
    pub(crate) fn list(&self) -> Result<Vec<EnvironmentRecord>, String> {
        Ok(Store::open(&self.root)?.entries.into_iter().map(|e| e.record).collect())
    }

    pub(super) fn attachable(id: &EnvironmentId) -> Result<EnvironmentRecord, String> {
        let entry = Store::snapshot(&crate::paths::data_dir())?.into_iter().find(|e| e.record.id == *id).ok_or("Unknown environment")?;
        entry.require_current()?;
        Ok(entry.record)
    }

    pub(crate) fn registered() -> Result<Vec<EnvironmentRecord>, String> {
        Ok(Store::snapshot(&crate::paths::data_dir())?
            .into_iter()
            .filter(|e| e.removal.is_none() && e.update.is_none())
            .map(|e| e.record)
            .collect())
    }

    pub(crate) fn library_targets() -> Result<std::collections::BTreeSet<String>, String> {
        Ok(Store::snapshot(&crate::paths::data_dir())?.into_iter().map(|e| e.record.id.as_str().to_owned()).collect())
    }

    pub(super) fn create(
        &self,
        name: EnvironmentName,
        image: &ImageDescriptor,
        core: &VerifiedCore,
        work: Option<&super::work::Operation>,
    ) -> Result<EnvironmentRecord, String> {
        self.provision(name, image, work, || core.bytes_for_copy())
    }

    fn provision(
        &self,
        name: EnvironmentName,
        image: &ImageDescriptor,
        work: Option<&super::work::Operation>,
        bytes_for_copy: impl FnOnce() -> Result<Vec<u8>, String>,
    ) -> Result<EnvironmentRecord, String> {
        let engine = Engine::new(&self.docker)?;
        let mut found = Store::snapshot(&self.root)?
            .into_iter()
            .find(|e| e.record.name == name)
            .map(|e| Target::open(&self.root, &e.record.id))
            .transpose()?;
        if let Some(target) = &mut found {
            let e = &target.entry;
            e.require_current()?;
            engine.check_entry(e)?;
            if e.recovery || e.update.is_some() || e.removal.is_some() {
                return Err(RECOVERY.into());
            }
            if e.record.image_digest != image.digest || e.record.image_version != image.image_version {
                return Err("this environment already has a different image; creation does not update it".into());
            }
            if e.ready {
                let _floor = image::pin(&self.root, image)?;
                engine.existing(e)?;
                return Ok(e.record.clone());
            }
        }
        sidecar::preflight(found.as_ref().is_none_or(|t| t.entry.sidecar.is_some()))?;
        let bytes = bytes_for_copy()?;
        let core_hash = format!("{:x}", Sha256::digest(&bytes));
        // A slow pull does not hold up an authenticated offer for another
        // environment. Recheck the floor before creating any resources.
        let (store, _floor) = match found {
            Some(target) => {
                let floor = image::pin(&self.root, image)?;
                if target.entry.core_hash != core_hash {
                    return Err(
                        "The Linux executable differs from the interrupted creation. Create a new environment with a different name."
                            .into(),
                    );
                }
                (target, floor)
            }
            None => {
                let entry = Self::new_entry(&engine, name, image, core_hash, work)?;
                let floor = image::pin(&self.root, image)?;
                (Target::insert(&self.root, entry)?, floor)
            }
        };
        let id = store.entry.record.id.clone();
        if let Some(work) = work {
            work.phase(super::update::Progress::Creating);
            super::monitor::returning(&id);
        }
        let result = Self::complete(&engine, store, image, bytes, work);
        if work.is_some() {
            super::monitor::returned(&id, result.is_ok());
        }
        result
    }

    fn new_entry(
        engine: &Engine<'_>,
        name: EnvironmentName,
        image: &ImageDescriptor,
        core_hash: String,
        work: Option<&super::work::Operation>,
    ) -> Result<Entry, String> {
        let volume = name.volume();
        if engine.volume(&name.projects())?.is_some() {
            return Err("Docker projects volume already exists".into());
        }
        if engine.volume(&volume)?.is_some() || engine.container_named(&volume)?.is_some() {
            return Err(format!("Docker name {volume} is already in use"));
        }
        let image_id = engine.select_image(image, work)?;
        engine.layout_image(&image_id, image.image_version)?;
        let record = EnvironmentRecord {
            extra: Default::default(),
            id: crate::environments::fresh_id(),
            name,
            engine_id: engine.id.clone(),
            volume,
            container_id: None,
            image_digest: image.digest.clone(),
            image_version: image.image_version,
        };
        Ok(Entry {
            migration: None,
            sidecar: Some(super::store::Sidecar::new()),
            extra: super::seed::capabilities(&core_hash),
            record,
            image_id,
            core_hash,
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
            seed_version: super::seed::VERSION,
            update: None,
            removal: None,
        })
    }

    fn complete(
        engine: &Engine<'_>,
        mut store: Target,
        image: &ImageDescriptor,
        bytes: Vec<u8>,
        work: Option<&super::work::Operation>,
    ) -> Result<EnvironmentRecord, String> {
        let mut e = store.entry.clone();
        if e.volume_created.is_none() {
            // Docker's create can return an existing volume's name. If the
            // previous attempt left us without a receipt, labels prove nothing.
            if let Some(volume) = engine.volume(&e.record.volume)? {
                let reason =
                    if verify_volume(&e, &volume).is_ok() { RecoveryReason::MissingVolumeReceipt } else { RecoveryReason::WrongVolume };
                return needs_recovery(&mut store, reason);
            }
            let labels = labels(&e, "volume");
            let nonce = volume_nonce();
            engine.run(&[
                "volume",
                "create",
                "--driver",
                "local",
                "--label",
                &labels[0],
                "--label",
                &labels[1],
                "--label",
                &labels[2],
                "--label",
                &labels[3],
                "--label",
                &nonce,
                &e.record.volume,
            ])?;
            let stamp = engine.owned_volume(&e)?;
            if !matches_nonce(&stamp, &nonce) {
                return needs_recovery(&mut store, RecoveryReason::WrongVolume);
            }
            e.volume_created = Some(stamp);
            checkpoint(&mut store, &e)?;
            interrupt("after-volume")?;
        }
        sidecar::provision_work(engine, &mut store)?;
        e.sidecar.clone_from(&store.entry.sidecar);
        if e.seed_id.is_none() {
            engine.owned_volume(&e)?;
            let holder = match engine.create_unclaimed(&e, image, true)? {
                Claim::Created(id) => id,
                Claim::Blocked(reason) => return needs_recovery(&mut store, reason),
            };
            interrupt("before-seed-receipt")?;
            e.seed_id = Some(holder);
            checkpoint(&mut store, &e)?;
            interrupt("after-seed-create")?;
        }
        let holder = e.seed_id.clone().expect("a seed holder creation receipt was recorded");
        if !e.seeded {
            match engine.initialize(&e, &holder) {
                Err(error) if error == WRONG_VOLUME => return needs_recovery(&mut store, RecoveryReason::WrongVolume),
                Err(error) if error == REPLACED_VOLUME => return needs_recovery(&mut store, RecoveryReason::ReplacedVolume),
                result => result?,
            }
            interrupt("after-initialize")?;
            e.seeded = true;
            checkpoint(&mut store, &e)?;
        }
        sidecar::provision(engine, &mut store)?;
        e.sidecar.clone_from(&store.entry.sidecar);
        if e.record.container_id.is_none() {
            match engine.pinned_volume(&e, &holder, true) {
                Err(error) if error == WRONG_VOLUME => return needs_recovery(&mut store, RecoveryReason::WrongVolume),
                Err(error) if error == REPLACED_VOLUME => return needs_recovery(&mut store, RecoveryReason::ReplacedVolume),
                result => result?,
            };
            let id = match engine.create_unclaimed(&e, image, false)? {
                Claim::Created(id) => id,
                Claim::Blocked(reason) => return needs_recovery(&mut store, reason),
            };
            interrupt("before-guest-receipt")?;
            e.record.container_id = Some(id);
            checkpoint(&mut store, &e)?;
            interrupt("after-create")?;
        }
        let id = e.record.container_id.as_deref().expect("a management container creation receipt was recorded");
        // The management container now holds the mount. Never rediscover a
        // cleanup target by name, even if a crash happened after removal.
        match engine.pinned_volume(&e, id, false) {
            Err(error) if error == WRONG_VOLUME => return needs_recovery(&mut store, RecoveryReason::WrongVolume),
            Err(error) if error == REPLACED_VOLUME => return needs_recovery(&mut store, RecoveryReason::ReplacedVolume),
            result => result?,
        };
        if !e.seed_removed {
            if engine.has_container(&holder)? {
                engine.pinned_volume(&e, &holder, true)?;
                engine.run(&["container", "rm", &holder])?;
            }
            interrupt("after-seed-removal")?;
            e.seed_removed = true;
            checkpoint(&mut store, &e)?;
        }
        if let Some(work) = work {
            work.phase(super::update::Progress::Starting);
        }
        sidecar::start(engine, &mut store, &e)?;
        e.sidecar.clone_from(&store.entry.sidecar);
        let id = e.record.container_id.as_deref().unwrap();
        engine.existing(&e)?;
        engine.call(&["exec", "-i", "-u", "agent", id, "/usr/local/bin/install-core.sh", &e.core_hash], Input::Copy(bytes), TRANSFER)?;
        // A crash before readiness can still leave an inspectable core.
        e.control = true;
        super::seed::record_environment_seed(&mut e);
        checkpoint(&mut store, &e)?;
        interrupt("after-exe-install")?;
        update::verify_hash(engine, &e)?;
        let welcome = engine.welcome(&e)?;
        artifact::check_guest(&welcome)?;
        if super::update::guest_supports(&e.record.id, &welcome) && engine.installer_supported(&e.image_id)? {
            e.maintenance = welcome.maintenance;
        }
        e.ready = true;
        store.entry = e.clone();
        store.save()?;
        Ok(e.record)
    }

    pub(crate) fn inspect(&self, id: &EnvironmentId) -> Result<Inspection, String> {
        let store = Target::open(&self.root, id)?;
        let e = &store.entry;
        if e.recovery || e.update.is_some() || e.removal.is_some() {
            return Ok(Inspection { record: e.record.clone(), state: State::Recovery });
        }
        let engine = Engine::new(&self.docker)?;
        engine.check_entry(e)?;
        let state = if e.ready {
            engine.existing(e)?
        } else {
            if e.volume_created.is_some() {
                engine.owned_volume(e)?;
            }
            if e.record.container_id.is_some() {
                engine.existing(e)?;
            }
            State::Provisioning
        };
        Ok(Inspection { record: e.record.clone(), state })
    }

    #[cfg(all(windows, luna_test))]
    pub(super) fn start_fixture(&self, id: &EnvironmentId) -> Result<(), String> {
        let mut store = Target::open(&self.root, id)?;
        let e = ready(&store.entry)?.clone();
        e.require_current()?;
        sidecar::start(&Engine::new(&self.docker)?, &mut store, &e)
    }

    /// The caller owns the long-lived relay child's streams, deadline and
    /// reaping. Creating a command does not start, install or replace a core.
    pub(crate) fn relay_command(&self, id: &EnvironmentId, container: &str) -> RelayCommand<'_> {
        RelayCommand { driver: self, id: id.clone(), container: container.into() }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(crate) fn open_terminal(
        &self,
        id: &EnvironmentId,
        container: &str,
        admit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.with_terminal_target(id, container, |id| {
            admit()?;
            self.docker.terminal(id)
        })
    }

    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    fn with_terminal_target<T>(
        &self,
        id: &EnvironmentId,
        container: &str,
        launch: impl FnOnce(&str) -> Result<T, String>,
    ) -> Result<T, String> {
        let relay = self.relay_command(id, container);
        let changed = |why| match why {
            RelayError::Changed => "The container changed. Look at it again in Environments.".into(),
            RelayError::Unavailable(why) => why,
        };
        let entry = relay.current().map_err(changed)?;
        self.verify_running(&entry)?;
        let _launch = Store::relay_gate(&self.root, id, true)?;
        relay.current().map_err(changed)?;
        launch(container)
    }

    /// One explicit attachment on a running container may bring up its
    /// guest core. Retries of the UI transport never take this path.
    pub(in crate::environments) fn prepare<G>(
        &self,
        id: &EnvironmentId,
        container: &str,
        admit: impl FnOnce() -> Result<G, String>,
    ) -> Result<Welcome, String> {
        let mut target = Target::open(&self.root, id)?;
        let entry = ready(&target.entry)?;
        entry.require_current()?;
        if entry.record.container_id.as_deref() != Some(container) {
            return Err("The environment attachment changed.".into());
        }
        let engine = Engine::new(&self.docker)?;
        if engine.existing(entry)? != State::Running {
            return Err("The Docker environment is stopped. Start it in Environments first.".into());
        }
        sidecar::preflight(entry.sidecar.is_some())?;
        update::verify_core_file(&engine, entry)?;
        sidecar::resume(&engine, &mut target)?;
        engine.welcome_admitted(&target.entry, false, admit)
    }

    #[cfg(all(luna_test, windows))]
    pub(crate) fn fixture_relay(&self, id: &EnvironmentId, slow: bool) -> Result<Command, String> {
        let inspected = self.inspect(id)?;
        let id = inspected
            .record
            .container_id
            .as_deref()
            .filter(|_| inspected.state == State::Running)
            .ok_or("The fixture container is not running")?;
        let mut args = vec!["exec", "-i", "-u", "agent", id];
        args.extend(if slow { &["/usr/bin/sleep", "12"][..] } else { &["/usr/bin/true"][..] });
        self.docker.command(&args)
    }

    /// Every receipt is observed, including a half-finished swap. A
    /// candidate may be the only running container in the journal.
    pub(super) fn observe(entry: &Entry, discover: bool, running: &mut bool) -> Result<Option<super::control::Link>, ObserveError> {
        *running = false;
        if entry.record.container_id.is_none() && entry.update.is_none() {
            return Ok(None);
        }
        Self::without_registry()?.inspect_control(entry, discover, running)
    }

    #[cfg(test)]
    fn observe_entry(&self, entry: &Entry, discover: bool) -> Result<Option<super::control::Link>, ObserveError> {
        self.inspect_control(entry, discover, &mut false)
    }

    fn inspect_control(&self, entry: &Entry, discover: bool, active: &mut bool) -> Result<Option<super::control::Link>, ObserveError> {
        let engine = Engine::new(&self.docker)?;
        let Some(running) = engine.running_receipt(entry)? else {
            if discover {
                self.retire_inactive(&engine, entry, false)?;
            }
            return Ok(None);
        };
        *active = true;
        let legacy = !entry.layout3();
        if !running.control && !legacy {
            return Err(ObserveError::Control("Guest control needs an update.".into()));
        }
        if engine.existing(&running)? != State::Running {
            return Ok(None);
        }
        let id = &entry.record.id;
        let current = || -> Result<(), String> {
            let before = serde_json::to_vec(entry).map_err(|e| e.to_string())?;
            if !Store::snapshot(&self.root)?.iter().any(|e| e.record.id == *id && serde_json::to_vec(e).ok().as_ref() == Some(&before)) {
                return Err(OBSERVATION_CHANGED.into());
            }
            Ok(())
        };
        // Foreground owners wait on inspection after taking maintenance.
        // Never block a UI retry or hold the relay gate across Docker calls.
        let inspection = Store::observing(&self.root, id)?;
        current()?;
        update::verify_hash(&engine, &running)?;
        let state = engine.core_state(&running)?;
        drop(inspection);
        // Keep the discovery ticket until the observer owns its new
        // control link. Quit queues behind that worker's current poll.
        let _work;
        if state == GuestState::QuitPending {
            return Err(ObserveError::Control(QUIT_PENDING.into()));
        }
        if state != GuestState::Live {
            if legacy {
                return if state == GuestState::Lost { Err(ObserveError::Control(LOST.into())) } else { Ok(None) };
            }
            // An older but cleanly idle guest needs no work ticket. Its
            // inspector still participates in shutdown and maintenance.
            if seed_supported(&running).is_err() {
                return if state == GuestState::Lost {
                    Err(ObserveError::Control("Guest control needs an update.".into()))
                } else {
                    Ok(None)
                };
            }
            if !(discover && ready(entry).is_ok() && super::monitor::should_start(entry, state)?) {
                if discover && state == GuestState::Idle {
                    self.retire_inactive(&engine, entry, true)?;
                }
                return if state == GuestState::Lost { Err(ObserveError::Control(LOST.into())) } else { Ok(None) };
            }
            // Foreground work may win between inspection and admission.
            // Revalidate the exact receipt and never start the container.
            sidecar::preflight(entry.sidecar.is_some())?;
            _work = super::coordinator::starting()?.named(entry.record.name.as_str());
            let mut target = Target::open(&self.root, id)?;
            current()?;
            if engine.existing(entry)? != State::Running {
                return Ok(None);
            }
            update::verify_hash(&engine, entry)?;
            let state = engine.core_state(entry)?;
            if super::monitor::should_start(entry, state)? {
                if sidecar::resume(&engine, &mut target)? {
                    // A new receipt gets its own worker. Do not start a
                    // guest from this worker's stale snapshot.
                    return Ok(None);
                }
                if let Err(why) = engine.welcome_admitted(entry, false, || super::monitor::claim_start(entry, state)) {
                    if why.starts_with(ENGINE_UNAVAILABLE) {
                        return Err(ObserveError::EngineUnavailable);
                    }
                    if super::seed::Failure::reported(&why).is_some() {
                        super::monitor::refused(entry, state);
                    }
                    return Err(ObserveError::Launch(why));
                }
            }
        }
        let command = engine.control_command(&running)?;
        let launch = Store::relay_gate(&self.root, id, true)?;
        current()?;
        let link = super::control::Link::connect(id.clone(), command, Some(launch))?;
        super::monitor::live(&running);
        Ok(Some(link))
    }

    fn retire_inactive(&self, engine: &Engine<'_>, entry: &Entry, running: bool) -> Result<(), String> {
        if ready(entry).is_err() || !sidecar::recorded(entry) {
            return Ok(());
        }
        let _work = super::coordinator::starting()?.named(entry.record.name.as_str());
        let mut target = Target::open(&self.root, &entry.record.id)?;
        if lifecycle::fingerprint(&target.entry) != lifecycle::fingerprint(entry) {
            return Err(RECOVERY.into());
        }
        // A foreground attachment may have won the target lock after the
        // first probe. Do not retire a proxy under a newly live guest.
        if running {
            if engine.existing(entry)? != State::Running || engine.core_state(entry)? != GuestState::Idle {
                return Err(RECOVERY.into());
            }
        } else if engine.running_receipt(entry)?.is_some() {
            return Err(RECOVERY.into());
        }
        sidecar::stop(engine, &mut target)
    }

    fn relay_at_launch(&self, e: &Entry) -> Result<Command, String> {
        self.verify_running(e)?;
        let (id, exe) = relay_target(e)?;
        self.docker.command(&["exec", "-i", "-u", "agent", id, &exe, "relay-ui"])
    }

    fn verify_running(&self, e: &Entry) -> Result<(), String> {
        ready(e)?;
        e.require_current()?;
        let engine = Engine::new(&self.docker)?;
        if engine.existing(e)? != State::Running {
            return Err("the Docker environment is stopped".into());
        }
        engine.check_current()
    }

    #[cfg(all(luna_test, windows))]
    pub(super) fn test_welcome(&self, id: &EnvironmentId) -> Result<Welcome, String> {
        // Exercise the same admission path as a deferred relay launch.
        let store = Target::open(&self.root, id)?;
        self.relay_at_launch(&store.entry)?;
        let engine = Engine::new(&self.docker)?;
        update::verify_core_file(&engine, ready(&store.entry)?)?;
        engine.welcome(&store.entry)
    }

    #[cfg(all(luna_test, windows))]
    pub(super) fn test_stop_idle(&self, id: &EnvironmentId) -> Result<(), String> {
        let mut store = Target::open(&self.root, id)?;
        let engine = Engine::new(&self.docker)?;
        update::stop_old(&engine, ready(&store.entry)?)?;
        sidecar::stop(&engine, &mut store)
    }
}

fn interrupt(_point: &str) -> Result<(), String> {
    #[cfg(test)]
    update::fault(_point)?;
    #[cfg(luna_test)]
    if std::env::var("LUNA_TEST_PROVISION_INTERRUPT").as_deref() == Ok(_point) {
        return Err(format!("interrupted at {_point} checkpoint"));
    }
    Ok(())
}

fn checkpoint(store: &mut Target, entry: &Entry) -> Result<(), String> {
    store.entry = entry.clone();
    store.save()
}

enum Claim {
    Created(String),
    Blocked(RecoveryReason),
}

fn needs_recovery<T>(store: &mut Target, reason: RecoveryReason) -> Result<T, String> {
    store.entry.recovery_reason = Some(reason);
    store.entry.recovery = true;
    store.save()?;
    Err(RECOVERY.into())
}

fn ready(entry: &Entry) -> Result<&Entry, String> {
    if entry.recovery || entry.update.is_some() || entry.removal.is_some() {
        return Err(RECOVERY.into());
    }
    if !entry.ready {
        entry.require_current()?;
        return Err("Docker environment creation is incomplete".into());
    }
    Ok(entry)
}

struct Engine<'a> {
    docker: &'a Docker,
    id: String,
}

impl<'a> Engine<'a> {
    fn new(docker: &'a Docker) -> Result<Self, String> {
        Ok(Self { docker, id: Self::identify(docker)? })
    }

    fn identify(docker: &Docker) -> Result<String, String> {
        let data = docker.run(&["info", "--format", "{{json .}}"], Input::None, SHORT).map_err(|e| format!("{ENGINE_UNAVAILABLE} {e}"))?;
        let info: Value = parse(&data).map_err(|_| INVALID_ENGINE_INFO)?;
        let id = string(&info["ID"]).map_err(|_| INVALID_ENGINE_INFO)?.to_owned();
        // Validate the Desktop engine and volume layout shared by VMM and
        // WSL 2. The daemon name and Linux kernel version are not identities.
        if id.len() > 128
            || info["OperatingSystem"] != "Docker Desktop"
            || info["OSType"] != "linux"
            || info["Architecture"] != "x86_64"
            || info["DockerRootDir"] != VOLUME_PARENT.trim_end_matches("/volumes/")
        {
            return Err(UNSUPPORTED_ENGINE.into());
        }
        Ok(id)
    }

    fn check_entry(&self, e: &Entry) -> Result<(), String> {
        same_engine(&self.id, &e.record.engine_id)
    }

    fn check_current(&self) -> Result<(), String> {
        same_engine(&Self::identify(self.docker)?, &self.id)
    }

    fn call(&self, args: &[&str], input: Input<'_>, within: Duration) -> Result<Vec<u8>, String> {
        self.check_current()?;
        self.docker.run(args, input, within)
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        self.call(args, Input::None, SHORT)
    }

    fn inspect(&self, kind: &str, id: &str) -> Result<Value, String> {
        parse(&self.run(&[kind, "inspect", "--format", "{{json .}}", id])?)
    }

    fn select_image(&self, image: &ImageDescriptor, work: Option<&super::work::Operation>) -> Result<String, String> {
        let reference = image.reference();
        #[cfg(luna_test)]
        let local = image.local;
        #[cfg(not(luna_test))]
        let local = false;
        let found = self.inspect("image", &reference);
        let info = match found {
            Err(_) if !local => {
                // Docker's CLI has no structured byte-progress option.
                // Bound the quiet pull without interpreting its display output.
                let pull = |cancel: Option<&std::sync::atomic::AtomicBool>| {
                    self.call(
                        &["image", "pull", "--quiet", "--platform", image.platform, &reference],
                        Input::Pull(cancel),
                        image_pull_limit(work.is_some()),
                    )
                    .map_err(|error| format!("could not pull the authenticated environment image {reference}: {error}"))
                };
                if let Some(work) = work { work.pull(|cancel| pull(Some(cancel))) } else { pull(None) }?;
                self.inspect("image", &reference)?
            }
            other => other?,
        };
        let id = string(&info["Id"])?;
        if !digest(id)
            || info["Os"] != "linux"
            || info["Architecture"] != "amd64"
            || !empty(&info["Config"]["Volumes"])
            || if local { id != reference } else { !has(&info["RepoDigests"], &reference) }
        {
            return Err("Docker did not resolve the expected Linux environment image".into());
        }
        Ok(id.to_owned())
    }

    fn installer_supported(&self, image_id: &str) -> Result<bool, String> {
        let info = self.inspect("image", image_id)?;
        Ok(info["Id"] == image_id && info["Config"]["Labels"][super::update::INSTALLER_LABEL] == super::update::INSTALLER_VERSION)
    }

    fn volume(&self, name: &str) -> Result<Option<Value>, String> {
        let found = self.run(&["volume", "ls", "--filter", &format!("name=^{name}$"), "--format", "{{.Name}}"])?;
        let found = std::str::from_utf8(&found).map_err(|e| e.to_string())?.trim();
        if found.is_empty() {
            Ok(None)
        } else if found == name {
            self.inspect("volume", name).map(Some)
        } else {
            Err("unexpected volume list from Docker".into())
        }
    }

    fn owned_volume(&self, e: &Entry) -> Result<String, String> {
        self.check_entry(e)?;
        let volume = self.volume(&e.record.volume)?.ok_or("the Docker environment volume is absent")?;
        verify_volume(e, &volume)
    }

    fn container_named(&self, name: &str) -> Result<Option<String>, String> {
        let found = self.run(&["container", "ls", "--all", "--no-trunc", "--filter", &format!("name=^/{name}$"), "--format", "{{.ID}}"])?;
        let found = std::str::from_utf8(&found).map_err(|e| e.to_string())?.trim();
        if found.is_empty() {
            Ok(None)
        } else if hex(found, 64) {
            Ok(Some(found.into()))
        } else {
            Err("unexpected container list from Docker".into())
        }
    }

    fn container(&self, e: &Entry, id: &str, seed: bool) -> Result<State, String> {
        let c = self.inspect("container", id)?;
        verify_container(e, id, seed, &c)
    }

    fn running_receipt(&self, entry: &Entry) -> Result<Option<Entry>, String> {
        self.check_entry(entry)?;
        if let Some(name) = pending_candidate_name(entry) {
            let running = match self.container_named(&name)? {
                Some(id) => self.recorded_running(&id)?,
                None => false,
            };
            if running {
                return Err("An unrecorded update replacement is running. Check Docker Desktop and recover the environment.".into());
            }
        }
        let candidate = entry.update.as_ref().map(|j| update::candidate(entry, j));
        let mut running = None;
        for receipt in std::iter::once(entry).chain(candidate.as_ref()) {
            let Some(id) = receipt.record.container_id.as_deref() else { continue };
            if self.recorded_running(id)? && running.replace(receipt.clone()).is_some() {
                return Err("Multiple containers are running. Finish the update in Environments.".into());
            }
        }
        Ok(running)
    }

    fn recorded_running(&self, id: &str) -> Result<bool, String> {
        let out =
            self.run(&["container", "ls", "--all", "--no-trunc", "--filter", &format!("id={id}"), "--format", "{{.ID}} {{.State}}"])?;
        recorded_running(id, &out)
    }

    fn has_container(&self, id: &str) -> Result<bool, String> {
        let out = self.run(&["container", "ls", "--all", "--no-trunc", "--filter", &format!("id={id}"), "--format", "{{.ID}}"])?;
        match std::str::from_utf8(&out).map_err(|e| e.to_string())?.trim() {
            "" => Ok(false),
            found if found == id => Ok(true),
            _ => Err("unexpected container ID from Docker".into()),
        }
    }

    // The only proof of origin is the full ID returned by our create call.
    // A name lookup may veto creation, but never supplies a receipt.
    fn create_unclaimed(&self, e: &Entry, image: &ImageDescriptor, seed: bool) -> Result<Claim, String> {
        let name = container_name(e, seed);
        if self.container_named(&name)?.is_some() {
            return Ok(Claim::Blocked(RecoveryReason::NameConflict));
        }
        match self.create_container(e, image, seed) {
            Ok(id) => Ok(Claim::Created(id)),
            // A name may have appeared after lookup, or create may have
            // succeeded without returning a receipt (for example on timeout).
            Err(error) => match self.container_named(&name) {
                Ok(Some(_)) => {
                    Ok(Claim::Blocked(if seed { RecoveryReason::MissingSeedReceipt } else { RecoveryReason::MissingContainerReceipt }))
                }
                _ => Err(error),
            },
        }
    }

    fn layout_image(&self, id: &str, version: u32) -> Result<(), String> {
        let v = self.inspect("image", id)?;
        if (version != 0 && version < image::PROXY_IMAGE) || v["Id"] != id || v["Config"]["Labels"][LAYOUT_LABEL] != "3" {
            return Err(format!("This Docker layout requires the env-v{} image or later.", image::PROXY_IMAGE));
        }
        Ok(())
    }

    fn pinned_volume(&self, e: &Entry, id: &str, seed: bool) -> Result<State, String> {
        self.check_entry(e)?;
        self.container(e, id, seed)?;
        self.owned_volume(e)?;
        sidecar::verify_work(self, e, false)?;
        // A stopped container keeps a volume reference too. If it was removed
        // during inspection, do not act on what a new name now points to.
        self.container(e, id, seed)
    }

    fn existing(&self, e: &Entry) -> Result<State, String> {
        let id = e.record.container_id.as_deref().ok_or("the Docker environment container has not been created")?;
        self.pinned_volume(e, id, false)
    }

    fn start(&self, e: &Entry) -> Result<(), String> {
        if self.existing(e)? == State::Stopped {
            self.run(&["container", "start", e.record.container_id.as_deref().unwrap()])?;
            if self.existing(e)? != State::Running {
                return Err("the Docker environment did not stay running".into());
            }
        }
        Ok(())
    }

    fn create_container(&self, e: &Entry, image: &ImageDescriptor, seed: bool) -> Result<String, String> {
        let name = container_name(e, seed);
        let labels = labels(e, if seed { "seed" } else { "container" });
        let root = e.root();
        let volume = format!("type=volume,source={},target={},volume-nocopy", e.record.volume, if seed { SEED } else { &root });
        let mut args = vec![
            "container",
            "create",
            "--pull",
            "never",
            "--platform",
            super::PLATFORM,
            "--name",
            &name,
            "--label",
            &labels[0],
            "--label",
            &labels[1],
            "--label",
            &labels[2],
            "--label",
            &labels[3],
            "--cap-drop",
            "ALL",
            "--security-opt",
            GUARD,
            "--ipc",
            "private",
            "--cgroupns",
            "private",
            "--runtime",
            "runc",
            "--mount",
            &volume,
        ];
        let home = format!("HOME={}", e.home());
        let work = e.projects();
        let guest = format!("{GUEST_ENV}={}", e.record.id.as_str());
        let guest_volume = format!("{GUEST_VOLUME}={root}");
        let socket = if e.sidecar.is_some() { sidecar::guest_mount(e) } else { format!("type=bind,source={SOCKET},target={SOCKET}") };
        let bridge = sidecar::name(e, "bridge");
        let project = sidecar::work_mount(e, if seed { "/luna-work" } else { &work });
        if e.separate_projects() {
            args.extend(["--mount", &project]);
        }
        if !seed && e.separate_projects() {
            args.extend(["--env", "LUNA_DOCKER_PROXY=2"]);
        }
        if seed {
            args.extend([
                "--network",
                "none",
                "--read-only",
                "--entrypoint",
                INITIALIZER,
                "--user",
                "0:0",
                "--cap-add",
                "CHOWN",
                "--cap-add",
                "DAC_OVERRIDE",
            ]);
        } else {
            if e.sidecar.is_none() {
                args.extend(["--group-add", "0"]);
            }
            args.extend([
                "--network",
                if e.sidecar.is_some() { &bridge } else { "bridge" },
                "--user",
                "agent",
                "--env",
                &home,
                "--env",
                &guest,
                "--env",
                &guest_volume,
                "--workdir",
                &work,
                "--mount",
                &socket,
            ]);
            // The test harness keeps the core's startup CLI refresh offline.
            #[cfg(luna_test)]
            if crate::fake_cli::offline_requested() {
                args.extend(["--env", "LUNA_FAKE_CLI=1"]);
            }
        }
        let reference = image.reference();
        args.push(&reference);
        let bytes = self.run(&args)?;
        let id = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?.trim();
        if !hex(id, 64) {
            return Err("Docker did not return a container ID".into());
        }
        Ok(id.into())
    }

    fn initialize(&self, e: &Entry, id: &str) -> Result<(), String> {
        let state = self.pinned_volume(e, id, true)?;
        let before = self.inspect("container", id)?;
        if before["State"]["Status"] == "exited" && before["State"]["ExitCode"] == 0 {
            return Ok(());
        }
        let args: &[&str] = if state == State::Running { &["container", "wait", id] } else { &["container", "start", "-a", id] };
        self.call(args, Input::None, TRANSFER)?;
        self.pinned_volume(e, id, true)?;
        let after = self.inspect("container", id)?;
        if after["State"]["Status"] != "exited" || after["State"]["ExitCode"] != 0 {
            return Err("the Docker environment volume initializer failed".into());
        }
        Ok(())
    }

    fn core_state(&self, entry: &Entry) -> Result<GuestState, String> {
        let (id, exe) = relay_target(entry)?;
        match self.run(&["exec", "-u", "agent", id, &exe, "inspect"])?.as_slice() {
            b"live\n" => Ok(GuestState::Live),
            b"idle\n" => Ok(GuestState::Idle),
            b"quit\n" => Ok(GuestState::Quit),
            b"quit-pending\n" => Ok(GuestState::QuitPending),
            b"lost\n" => Ok(GuestState::Lost),
            _ => Err("Invalid response from guest inspection.".into()),
        }
    }

    fn control_command(&self, entry: &Entry) -> Result<Command, String> {
        let (id, exe) = relay_target(entry)?;
        self.check_current()?;
        self.docker.command(&["exec", "-i", "-u", "agent", id, &exe, "relay-control"])
    }

    fn welcome(&self, e: &Entry) -> Result<Welcome, String> {
        self.welcome_mode(e, false)
    }

    fn welcome_mode(&self, e: &Entry, probe: bool) -> Result<Welcome, String> {
        self.welcome_admitted(e, probe, || Ok(()))
    }

    fn welcome_admitted<G>(&self, e: &Entry, probe: bool, admit: impl FnOnce() -> Result<G, String>) -> Result<Welcome, String> {
        if self.existing(e)? != State::Running {
            return Err("the Docker environment is not running".into());
        }
        let (id, exe) = relay_target(e)?;
        // Discovery and an explicit Attach can bring a guest up under
        // drain. Count the whole seed transaction and pass the drain in
        // the envelope. A final closure refuses even these starts.
        let _launch = if probe {
            None
        } else {
            let entered = crate::power::enter();
            if let Some(why) = entered.shut() {
                return Err(why);
            }
            Some(entered)
        };
        let (start_id, mut bytes) = if probe {
            (String::new(), Vec::new())
        } else {
            seed_supported(e)?;
            super::seed::Envelope::frame(e, &crate::paths::data_dir()).map_err(|why| why.message())?
        };
        let hello = Hello {
            proto: ipc::PROTO,
            role: if probe { "environment-probe" } else { "ctl" }.into(),
            fingerprint: None,
            version: None,
            guest: None,
        };
        let req = Req { id: 1, cmd: "hello".into(), args: serde_json::to_value(hello).map_err(|e| e.to_string())? };
        ipc::send(&mut bytes, ipc::REQ, &req).map_err(|e| e.to_string())?;
        let mut args = relay_args(id, &exe).to_vec();
        let name = format!("{}={}", super::facts::NAME_ENV, e.record.name.as_str());
        if probe {
            args[6] = "relay-check";
        } else {
            args.splice(4..4, ["--env", name.as_str()]);
            args.push(&start_id);
        }
        self.check_current()?;
        let response = self.docker.run_admitted(&args, Input::Hello(bytes), Duration::from_secs(25), || {
            if !probe && !crate::starts::open_to_all() {
                return Err("Guest starts are paused.".into());
            }
            admit()
        })?;
        let mut input = response.as_slice();
        let (kind, body) = ipc::read_frame_within(&mut input, WELCOME_MAX).map_err(|e| e.to_string())?;
        let res: Res = parse(&body)?;
        if kind != ipc::RES || res.id != req.id || res.err.is_some() || !input.is_empty() {
            return Err("the guest relay did not return a valid Welcome".into());
        }
        let welcome: Welcome =
            serde_json::from_value(res.ok.ok_or("the guest relay did not return a Welcome")?).map_err(|e| e.to_string())?;
        if welcome.refused.is_some() {
            return Err("the guest core refused to run as the environment user".into());
        }
        if !probe {
            super::monitor::live(e);
        }
        Ok(welcome)
    }
}

fn seed_supported(e: &Entry) -> Result<(), String> {
    e.require_current()?;
    if !super::seed::supported(e.seed_version) {
        return Err(super::seed::Failure::Refresh.message().into());
    }
    Ok(())
}

fn same_engine(actual: &str, expected: &str) -> Result<(), String> {
    if actual != expected {
        return Err("the Docker Desktop engine changed; refusing to use this environment".into());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GuestState {
    Live,
    Quit,
    QuitPending,
    Idle,
    Lost,
}

pub(super) const QUIT_PENDING: &str = "Quit left unconfirmed guest work. Connect again in Environments to inspect it.";
pub(super) const LOST: &str = "Unexplained loss of the guest core. Connect again in Environments, let any work finish, then try again.";

fn recorded_running(id: &str, out: &[u8]) -> Result<bool, String> {
    let text = std::str::from_utf8(out).map_err(|_| "Invalid container state.")?.trim();
    if text.is_empty() {
        return Ok(false);
    }
    match text.split_once(' ') {
        Some((found, "created" | "exited" | "dead")) if found == id => Ok(false),
        Some((found, "running")) if found == id => Ok(true),
        Some((found, "paused" | "restarting")) if found == id => Err(PAUSED.into()),
        _ => Err("Cannot confirm the recorded container state.".into()),
    }
}

#[test]
fn only_missing_or_confirmed_stopped_containers_clear_the_hold() {
    for output in ["", "id exited", "id created", "id dead"] {
        assert!(!recorded_running("id", output.as_bytes()).unwrap());
    }
    assert!(recorded_running("id", b"id running").unwrap());
    for output in ["other exited", "id paused", "id restarting", "id running\nid exited"] {
        assert!(recorded_running("id", output.as_bytes()).is_err());
    }
}

fn relay_target(e: &Entry) -> Result<(&str, String), String> {
    let exe = if e.named_core { format!("luna-{}", e.core_hash) } else { "luna".into() };
    Ok((e.record.container_id.as_deref().ok_or("missing Docker container ID")?, format!("{}/{exe}", e.data())))
}

fn relay_args<'a>(id: &'a str, exe: &'a str) -> [&'a str; 7] {
    ["exec", "-i", "-u", "agent", id, exe, "relay-seeded"]
}

fn parse<T: DeserializeOwned>(data: &[u8]) -> Result<T, String> {
    serde_json::from_slice(data).map_err(|e| format!("invalid Docker response: {e}"))
}

fn string(value: &Value) -> Result<&str, String> {
    value.as_str().filter(|s| !s.is_empty()).ok_or_else(|| "missing Docker metadata".into())
}

fn empty(v: &Value) -> bool {
    v.is_null() || v.as_array().is_some_and(Vec::is_empty) || v.as_object().is_some_and(serde_json::Map::is_empty)
}

fn has(v: &Value, expected: &str) -> bool {
    v.as_array().is_some_and(|values| values.iter().any(|x| x == expected))
}

fn labels(e: &Entry, role: &str) -> [String; 4] {
    [
        format!("{OWNER}={}", e.record.id.as_str()),
        format!("{FLAVOR_LABEL}={FLAVOR}"),
        format!("{ROLE}={role}"),
        format!(
            "{LAYOUT_LABEL}={}",
            if e.layout3() {
                "3"
            } else if e.layout2() {
                "2"
            } else {
                "1"
            }
        ),
    ]
}

fn owned(e: &Entry, labels: &Value, role: &str) -> bool {
    labels[OWNER] == e.record.id.as_str()
        && labels[FLAVOR_LABEL] == FLAVOR
        && labels[ROLE] == role
        && if e.layout3() {
            labels[LAYOUT_LABEL] == "3"
        } else {
            labels.get(LAYOUT_LABEL).is_none() || labels[LAYOUT_LABEL] == if e.layout2() { "2" } else { "1" }
        }
}

const STAMP: &str = "io.github.nrubinmosin.luna.creation";

fn volume_nonce() -> String {
    format!("{STAMP}={}", crate::secret::random_hex(16))
}

fn matches_nonce(stamp: &str, label: &str) -> bool {
    stamp.rsplit_once('/').is_some_and(|(_, nonce)| label == format!("{STAMP}={nonce}"))
}

// Older receipts only have Docker's second-resolution timestamp.
fn volume_stamp(v: &Value) -> Result<String, String> {
    let created = string(&v["CreatedAt"])?;
    match v["Labels"].get(STAMP) {
        None => Ok(created.into()),
        Some(n) => {
            let nonce = string(n)?;
            if !hex(nonce, 32) {
                return Err(WRONG_VOLUME.into());
            }
            Ok(format!("{created}/{nonce}"))
        }
    }
}

fn verify_volume(e: &Entry, v: &Value) -> Result<String, String> {
    if v["Name"] != e.record.volume
        || !owned(e, &v["Labels"], "volume")
        || v["Driver"] != "local"
        || v["Scope"] != "local"
        || !empty(&v["Options"])
        || v["Mountpoint"] != e.record.mountpoint()
    {
        return Err(WRONG_VOLUME.into());
    }
    let created = volume_stamp(v)?;
    if e.volume_created.as_deref().is_some_and(|expected| created != expected) {
        return Err(REPLACED_VOLUME.into());
    }
    Ok(created)
}

fn container_name(e: &Entry, seed: bool) -> String {
    if seed {
        format!("luna-seed-{}{SUFFIX}", e.record.id.as_str())
    } else if let Some(slot) = &e.slot {
        format!("luna-env-{}{SUFFIX}", slot)
    } else {
        e.record.volume.clone()
    }
}

fn pending_candidate_name(e: &Entry) -> Option<String> {
    let update = e.update.as_ref().filter(|j| j.candidate.is_none())?;
    Some(container_name(&update::candidate(e, update), false))
}

fn initializer_caps(value: &Value) -> bool {
    let Some(caps) = value.as_array().filter(|caps| caps.len() == 2) else { return false };
    ["CHOWN", "DAC_OVERRIDE"]
        .into_iter()
        .all(|need| caps.iter().any(|cap| cap.as_str().is_some_and(|cap| cap.strip_prefix("CAP_").unwrap_or(cap) == need)))
}

fn confined(host: &Value) -> bool {
    host["Privileged"] == false
        && host["CapDrop"] == serde_json::json!(["ALL"])
        && host["SecurityOpt"] == serde_json::json!([GUARD])
        && host["IpcMode"] == "private"
        && host["CgroupnsMode"] == "private"
        && host["Runtime"] == "runc"
        && ["PidMode", "UTSMode", "UsernsMode"].into_iter().all(|k| host[k] == "")
        && ["Binds", "VolumesFrom", "Devices", "DeviceRequests", "DeviceCgroupRules", "PortBindings", "Sysctls"]
            .into_iter()
            .all(|k| empty(&host[k]))
        && host["PublishAllPorts"] == false
        && host["AutoRemove"] == false
        && host["RestartPolicy"]["Name"] == "no"
}

fn engine_mount(m: &Value) -> bool {
    m["Type"] == "bind"
        && matches!(m["Source"].as_str(), Some(SOCKET | "/run/host-services/docker.proxy.sock"))
        && m["Destination"] == SOCKET
        && m["RW"] == true
        && m["Propagation"] == "rprivate"
}

fn verify_container(e: &Entry, id: &str, seed: bool, c: &Value) -> Result<State, String> {
    let cfg = &c["Config"];
    let host = &c["HostConfig"];
    let root = e.root();
    let role = if seed { "seed" } else { "container" };
    let bridge = sidecar::name(e, "bridge");
    let network = if seed {
        "none"
    } else if e.sidecar.is_some() {
        &bridge
    } else {
        "bridge"
    };
    let user = if seed { "0:0" } else { "agent" };
    let entry = if seed { serde_json::json!([INITIALIZER]) } else { serde_json::json!(ENTRYPOINT) };
    let caps_and_groups = if seed {
        initializer_caps(&host["CapAdd"]) && empty(&host["GroupAdd"])
    } else {
        empty(&host["CapAdd"]) && if e.sidecar.is_some() { empty(&host["GroupAdd"]) } else { host["GroupAdd"] == serde_json::json!(["0"]) }
    };
    if c["Id"] != id
        || c["Name"] != format!("/{}", container_name(e, seed))
        || c["Image"] != e.image_id
        || !owned(e, &cfg["Labels"], role)
        || cfg["User"] != user
        || !record_image_reference(e, &cfg["Image"])
        || cfg["Entrypoint"] != entry
        || !empty(&cfg["Cmd"])
        || !empty(&cfg["Volumes"])
        || cfg["Tty"] != false
        || cfg["OpenStdin"] != false
        || !confined(host)
        || !empty(&host["Tmpfs"])
        || !caps_and_groups
        || host["ReadonlyRootfs"] != seed
        || host["NetworkMode"] != network
    {
        return Err("Docker container identity, image or confinement differs from Luna's configuration".into());
    }
    if !seed
        && (cfg["WorkingDir"] != e.projects()
            || !environment(&cfg["Env"], "HOME", &e.home())
            || !environment(&cfg["Env"], GUEST_ENV, e.record.id.as_str())
            || !environment(&cfg["Env"], GUEST_VOLUME, &root))
    {
        return Err("the Docker container's guest workspace differs from Luna's configuration".into());
    }
    let mounts = c["Mounts"].as_array().ok_or("Docker returned no mount list")?;
    let destination = if seed { SEED } else { &root };
    let no_copy = host["Mounts"].as_array().is_some_and(|mounts| {
        mounts.iter().any(|m| {
            m["Type"] == "volume"
                && m["Source"] == e.record.volume
                && m["Target"] == destination
                && m["VolumeOptions"]["NoCopy"] == true
                && m["VolumeOptions"]["Subpath"].as_str().unwrap_or("").is_empty()
        })
    });
    let volume = |m: &Value| {
        m["Type"] == "volume"
            && m["Name"] == e.record.volume
            && m["Driver"] == "local"
            && m["Source"] == e.record.mountpoint()
            && m["Destination"] == destination
            && m["RW"] == true
    };
    let socket = if e.sidecar.is_some() { sidecar::mounted(e, c, "socket", "/run", false) } else { mounts.iter().any(engine_mount) };
    let copy = seed && e.source().is_some();
    let work = e.projects();
    let extra = usize::from(e.separate_projects()) + usize::from(copy);
    if e.separate_projects()
        && (!sidecar::mounted(e, c, "work", if seed { "/luna-work" } else { &work }, true)
            || (!seed && !environment(&cfg["Env"], "LUNA_DOCKER_PROXY", "2")))
        || (copy && (!sidecar::mounted(e, c, "source", "/luna-old", false) || !environment(&cfg["Env"], "LUNA_RECREATE_SOURCE", "1")))
    {
        return Err("The isolated work or migration mount changed.".into());
    }
    if !no_copy || mounts.len() != extra + if seed { 1 } else { 2 } || !mounts.iter().any(volume) || (!seed && !socket) {
        return Err("Docker container mounts differ from Luna's configuration".into());
    }
    container_state(c)
}
const RESTARTING: &str = "The Docker container is restarting.";

fn container_state(c: &Value) -> Result<State, String> {
    let state = &c["State"];
    if state["Restarting"] == true {
        return Err(RESTARTING.into());
    }
    if state["Paused"] == true {
        return Err(PAUSED.into());
    }
    match (state["Status"].as_str(), state["Running"].as_bool()) {
        (Some("created" | "exited"), Some(false)) => Ok(State::Stopped),
        (Some("running"), Some(true)) => Ok(State::Running),
        _ => Err("the Docker environment is not in a startable or running state".into()),
    }
}

fn record_image_reference(e: &Entry, reference: &Value) -> bool {
    let Some(reference) = reference.as_str() else { return false };
    #[cfg(luna_test)]
    if e.record.image_version == 0 {
        return reference == e.image_id;
    }
    pulled_reference(&e.record.image_digest, reference)
}

/// Whether `reference` is the name Luna pulls the image of this digest by.
fn pulled_reference(digest: &str, reference: &str) -> bool {
    #[cfg(luna_test)]
    if let Some((repo, hash)) = reference.split_once('@') {
        if repo.strip_prefix("127.0.0.1:").and_then(|s| s.strip_suffix("/env-luna")).and_then(|s| s.parse::<u16>().ok()).is_some() {
            return hash == digest;
        }
    }
    reference == format!("{}@{digest}", super::REPOSITORY)
}

fn environment(list: &Value, key: &str, value: &str) -> bool {
    let mut matched = list.as_array().into_iter().flatten().filter_map(|s| s.as_str()?.split_once('=')).filter(|(k, _)| *k == key);
    matched.next() == Some((key, value)) && matched.next().is_none()
}

#[cfg(test)]
pub(super) fn test_creation_entry(name: &str) -> Entry {
    tests::entry(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub(super) fn entry(name: &str) -> Entry {
        let name = EnvironmentName::try_from(name.to_owned()).unwrap();
        Entry {
            migration: None,
            sidecar: None,
            extra: Default::default(),
            record: EnvironmentRecord {
                extra: Default::default(),
                id: crate::environments::fresh_id(),
                volume: name.volume(),
                name,
                engine_id: "desktop-1".into(),
                container_id: None,
                image_digest: format!("sha256:{}", "a".repeat(64)),
                image_version: 1,
            },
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
            seed_version: crate::environments::seed::VERSION,
            update: None,
            removal: None,
            image_id: format!("sha256:{}", "b".repeat(64)),
            core_hash: "c".repeat(64),
        }
    }

    pub(super) fn current_fixture(name: &str) -> Entry {
        let mut e = entry(name);
        e.record.image_version = image::PROXY_IMAGE;
        e.sidecar = Some(crate::environments::store::Sidecar::new());
        e
    }

    #[test]
    fn a_recovered_engine_can_confirm_the_pinned_relay_container_is_gone() {
        let tmp = tempfile::tempdir().unwrap();
        let mut entry = current_fixture("work");
        let container = "e".repeat(64);
        entry.record.container_id = Some(container.clone());
        entry.seed_id = Some("d".repeat(64));
        entry.seeded = true;
        entry.seed_removed = true;
        entry.ready = true;
        entry.control = true;
        let id = entry.record.id.clone();
        let engine_id = entry.record.engine_id.clone();
        resume_volume(&mut entry, tmp.path());
        let pinned = container.clone();
        let docker = Docker::scripted(move |args| match args {
            ["info", ..] => Ok(engine_fixture(&engine_id).to_string().into_bytes()),
            ["container", "ls", ..] if args.contains(&format!("id={pinned}").as_str()) => Ok(Vec::new()),
            _ => panic!("a recovery check must use the recorded container: {args:?}"),
        });
        let driver = Driver { root: tmp.path().into(), docker };
        assert!(matches!(driver.relay_command(&id, &container).inspect_after_outage(), Err(RelayError::Changed)));
    }

    #[test]
    fn engine_info_failures_distinguish_unavailability_from_invalid_replies() {
        let info = |answer: Result<Vec<u8>, String>| {
            let docker = Docker::scripted(move |_| answer.clone());
            Engine::new(&docker).map(drop).map_err(ObserveError::from)
        };
        assert!(matches!(info(Err("connection refused".into())), Err(ObserveError::EngineUnavailable)));
        assert!(matches!(info(Ok(b"not JSON".to_vec())), Err(ObserveError::Control(why)) if why == INVALID_ENGINE_INFO));
        let unsupported = serde_json::json!({"ID":"other","OperatingSystem":"Other"});
        assert!(matches!(info(Ok(unsupported.to_string().into_bytes())), Err(ObserveError::Control(why)) if why == UNSUPPORTED_ENGINE));
    }

    pub(super) fn record_fixture_sidecar(e: &mut Entry) {
        if let Some(sidecar) = &mut e.sidecar {
            sidecar.work_created = Some("projects-stamp".into());
            if e.seeded {
                sidecar.volumes = vec!["stamp".into(); 3];
                sidecar.network = Some("f".repeat(64));
            }
        }
    }

    pub(super) fn label_values(e: &Entry, role: &str) -> Value {
        let layout = if e.layout3() {
            "3"
        } else if e.layout2() {
            "2"
        } else {
            "1"
        };
        json!({ (OWNER): e.record.id.as_str(), (FLAVOR_LABEL): FLAVOR, (ROLE): role, (LAYOUT_LABEL): layout })
    }

    pub(super) fn volume(e: &Entry) -> Value {
        json!({
            "Name": e.record.volume, "Labels": label_values(e, "volume"), "Driver": "local", "Scope": "local",
            "Options": null, "Mountpoint": e.record.mountpoint(), "CreatedAt": "2026-12-10T00:00:00Z",
        })
    }

    pub(super) fn container_fixture(e: &Entry, id: &str, seed: bool, running: bool) -> Value {
        let root = e.root();
        let destination = if seed { SEED } else { &root };
        let mut c = json!({
            "Id": id, "Image": e.image_id, "Name": format!("/{}", container_name(e, seed)),
            "Config": { "Image": format!("{}@{}", super::super::REPOSITORY, e.record.image_digest), "Labels": label_values(e, if seed {"seed"} else {"container"}),
                "User": "agent", "Entrypoint": ENTRYPOINT, "Tty": false, "OpenStdin": false,
                "WorkingDir": e.projects(),
                "Env": [format!("HOME={}", e.home()), format!("{GUEST_ENV}={}", e.record.id.as_str()), format!("{GUEST_VOLUME}={root}")] },
            "HostConfig": { "Privileged": false, "CapDrop": ["ALL"], "SecurityOpt": [GUARD], "GroupAdd": ["0"], "NetworkMode": "bridge",
                "IpcMode": "private", "CgroupnsMode": "private", "Runtime": "runc", "PidMode": "", "UTSMode": "", "UsernsMode": "",
                "PublishAllPorts": false, "AutoRemove": false, "RestartPolicy": {"Name": "no"}, "ReadonlyRootfs": seed,
                "Mounts": [{"Type":"volume","Source":e.record.volume,"Target":destination,"VolumeOptions":{"NoCopy":true}}] },
            "Mounts": [
                { "Type": "volume", "Name": e.record.volume, "Driver": "local", "Source": e.record.mountpoint(), "Destination": destination, "RW": true },
            ],
            "State": { "Status": if running {"running"} else {"created"}, "Running": running },
        });
        if seed {
            c["Config"]["User"] = json!("0:0");
            c["Config"]["Entrypoint"] = json!([INITIALIZER]);
            c["HostConfig"]["NetworkMode"] = json!("none");
            c["HostConfig"]["GroupAdd"] = Value::Null;
            c["HostConfig"]["CapAdd"] = json!(["CAP_CHOWN", "CAP_DAC_OVERRIDE"]);
        } else {
            c["Mounts"].as_array_mut().unwrap().push(json!({
                "Type": "bind", "Source": "/run/host-services/docker.proxy.sock", "Destination": SOCKET,
                "RW": true, "Propagation": "rprivate",
            }));
        }
        if e.separate_projects() {
            if !seed {
                c["Mounts"].as_array_mut().unwrap().pop();
                c["HostConfig"]["NetworkMode"] = json!(sidecar::name(e, "bridge"));
                c["HostConfig"]["GroupAdd"] = Value::Null;
                c["Config"]["Env"].as_array_mut().unwrap().push(json!("LUNA_DOCKER_PROXY=2"));
            }
            let work = e.projects();
            let mounts = if seed { vec![("work", "/luna-work")] } else { vec![("work", work.as_str()), ("socket", "/run")] };
            for (role, dest) in mounts {
                let n = sidecar::name(e, role);
                c["Mounts"].as_array_mut().unwrap().push(json!({
                    "Type":"volume","Name":n,"Driver":"local","Source":format!("{VOLUME_PARENT}{n}/_data"),"Destination":dest,"RW":role=="work"
                }));
                c["HostConfig"]["Mounts"].as_array_mut().unwrap().push(json!({
                    "Type":"volume","Source":n,"Target":dest,"VolumeOptions":{"NoCopy":true}
                }));
            }
        }
        c
    }

    pub(super) fn engine_fixture(id: &str) -> Value {
        json!({"ID": id, "OperatingSystem": "Docker Desktop", "OSType": "linux", "Architecture": "x86_64", "DockerRootDir": "/var/lib/docker"})
    }

    #[test]
    fn desktop_linux_engine_pin_is_independent_of_the_backend_kernel_and_hostname() {
        fn identify(info: Value) -> Result<String, String> {
            let docker = Docker::scripted(move |args| {
                assert_eq!(args, ["info", "--format", "{{json .}}"]);
                Ok(info.to_string().into_bytes())
            });
            Engine::new(&docker).map(|engine| engine.id)
        }

        for (id, kernel) in [("vmm-engine", "7.0.14-linuxkit"), ("wsl-engine", "6.18.33.2-microsoft-standard-WSL2")] {
            let mut info = engine_fixture(id);
            info["KernelVersion"] = json!(kernel);
            info["Name"] = json!("docker-desktop");
            assert_eq!(identify(info.clone()).unwrap(), id);
            info["Name"] = json!("different-hostname");
            assert_eq!(identify(info).unwrap(), id);
        }
        for (key, wrong) in [
            ("OperatingSystem", "Debian GNU/Linux"),
            ("OSType", "windows"),
            ("Architecture", "aarch64"),
            ("DockerRootDir", "/other/var/lib/docker"),
            ("ID", ""),
        ] {
            let mut info = engine_fixture("desktop");
            info[key] = json!(wrong);
            assert!(identify(info).is_err(), "{key}");
        }
    }

    #[test]
    fn seed_capabilities_match_the_daemons_canonical_names() {
        assert!(initializer_caps(&json!(["CAP_DAC_OVERRIDE", "CAP_CHOWN"])));
        assert!(initializer_caps(&json!(["CHOWN", "DAC_OVERRIDE"])));
        assert!(!initializer_caps(&json!(["CAP_CHOWN", "CAP_SYS_ADMIN"])));
        assert!(!initializer_caps(&json!(["CAP_CHOWN", "CAP_DAC_OVERRIDE", "CAP_SYS_ADMIN"])));
    }

    #[test]
    fn management_container_requires_both_startup_markers_for_the_same_volume() {
        let e = entry("work");
        let id = "d".repeat(64);
        let config = container_fixture(&e, &id, false, false);
        assert_eq!(verify_container(&e, &id, false, &config), Ok(State::Stopped));
        for key in [GUEST_ENV, GUEST_VOLUME] {
            let mut bad = config.clone();
            let env = bad["Config"]["Env"].as_array_mut().unwrap();
            env.retain(|v| !v.as_str().unwrap().starts_with(&format!("{key}=")));
            assert!(verify_container(&e, &id, false, &bad).is_err());
            bad["Config"]["Env"].as_array_mut().unwrap().push(json!(format!("{key}=/elsewhere")));
            assert!(verify_container(&e, &id, false, &bad).is_err());
        }
    }

    fn resume_volume(e: &mut Entry, root: &std::path::Path) -> ImageDescriptor {
        e.volume_created = Some(verify_volume(e, &volume(e)).unwrap());
        record_fixture_sidecar(e);
        e.core_hash = format!("{:x}", Sha256::digest(b"core"));
        let mut store = Store::open(root).unwrap();
        store.entries.push(e.clone());
        store.save().unwrap();
        ImageDescriptor::from_verified_manifest(
            super::super::REPOSITORY,
            &e.record.image_digest,
            e.record.image_version,
            super::super::PLATFORM,
        )
        .unwrap()
    }

    #[test]
    fn failed_target_lock_and_readiness_checks_consume_the_prepare_claim() {
        let _alone = crate::agents::stops_for_test();
        let tmp = tempfile::tempdir().unwrap();
        let e = current_fixture("work");
        let id = e.record.id.clone();
        let held = Target::insert(tmp.path(), e).unwrap();
        let owner = crate::environments::coordinator::Connection::default();
        let check = |reason: &str| {
            let generation = owner.reserve(&id, "fixture".into()).unwrap();
            let driver = Driver { root: tmp.path().into(), docker: Docker::scripted(|_| panic!("not ready")) };
            assert!(owner.prepare(&id, generation, || Ok(driver)).unwrap_err().contains(reason));
            assert!(owner.prepare(&id, generation, || panic!("consumed claim")).is_err());
        };
        check("in progress");
        drop(held);
        check("incomplete");
    }

    #[test]
    fn interrupted_projects_checkpoint_never_adopts_an_unverified_volume() {
        use sidecar::interruptions::Resources;
        for point in ["before-work-receipt", "after-work-volume"] {
            let tmp = tempfile::tempdir().unwrap();
            let mut e = current_fixture("work");
            e.volume_created = Some(verify_volume(&e, &volume(&e)).unwrap());
            let fixture = e.clone();
            let state = std::sync::Arc::new(std::sync::Mutex::new(Resources::default()));
            let docker_state = state.clone();
            let docker = Docker::scripted(move |args| docker_state.lock().unwrap().call(&fixture, args));
            let engine = Engine::new(&docker).unwrap();
            let id = e.record.id.clone();
            let image = ImageDescriptor::local_test_image(&e.image_id).unwrap();
            let target = Target::insert(tmp.path(), e).unwrap();
            update::tests::interrupt_at(point);
            let crash = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Driver::complete(&engine, target, &image, b"core".to_vec(), None)
            }))
            .unwrap_err();
            assert!(crash.downcast_ref::<String>().unwrap().contains(point));
            let target = Target::open(tmp.path(), &id).unwrap();
            assert_eq!(target.entry.sidecar.as_ref().unwrap().work_created.is_some(), point == "after-work-volume");
            assert!(target.entry.seed_id.is_none());
            if point == "after-work-volume" {
                state.lock().unwrap().replace_projects(&target.entry);
            }
            assert_eq!(Driver::complete(&engine, target, &image, b"core".to_vec(), None).unwrap_err(), RECOVERY);
            assert!(state.lock().unwrap().has_projects(&Store::snapshot(tmp.path()).unwrap()[0]));
        }
    }

    #[test]
    fn discovery_retries_first_contact_but_attempts_only_one_unconfirmed_recovery() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let _turn = crate::agents::stops_for_test();
        let tmp = tempfile::tempdir().unwrap();
        let mut e = current_fixture("work");
        let id = "e".repeat(64);
        e.record.container_id = Some(id.clone());
        e.seed_id = Some("d".repeat(64));
        e.seeded = true;
        e.seed_removed = true;
        e.ready = true;
        e.control = true;
        resume_volume(&mut e, tmp.path());
        let sidecar = std::sync::Mutex::new(sidecar::interruptions::Resources::with_live_proxy(&mut e));
        let mut store = Store::open(tmp.path()).unwrap();
        store.entries[0] = e.clone();
        store.save().unwrap();
        drop(store);
        let fixture = e.clone();
        let calls = Arc::new(AtomicUsize::new(0));
        let launches = Arc::clone(&calls);
        let mode = Arc::new(AtomicUsize::new(0));
        let state = Arc::clone(&mode);
        let docker = Docker::scripted(move |args| match args {
            _ if sidecar::interruptions::Resources::handles(&fixture, args) => sidecar.lock().unwrap().call(&fixture, args),
            ["info", ..] => Ok(engine_fixture(&fixture.record.engine_id).to_string().into_bytes()),
            ["container", "ls", ..] => {
                Ok(format!("{id} {}", if state.load(Ordering::SeqCst) == 0 { "exited" } else { "running" }).into_bytes())
            }
            ["volume", "ls", ..] => Ok(fixture.record.volume.as_bytes().to_vec()),
            ["volume", "inspect", ..] => Ok(volume(&fixture).to_string().into_bytes()),
            ["container", "inspect", ..] => Ok(container_fixture(&fixture, &id, false, true).to_string().into_bytes()),
            ["exec", "-u", "agent", _, "/usr/bin/sha256sum", "--", exe] => Ok(format!("{}  {exe}\n", fixture.core_hash).into_bytes()),
            ["exec", "-u", "agent", _, _, "inspect"] => {
                Ok(if state.load(Ordering::SeqCst) == 2 { b"lost\n".to_vec() } else { b"idle\n".to_vec() })
            }
            ["exec", "-i", "-u", "agent", "--env", name, _, _, "relay-seeded", start] => {
                assert_eq!(*name, format!("LUNA_ENVIRONMENT_NAME={}", fixture.record.name.as_str()));
                assert_eq!(start.len(), 32);
                match launches.fetch_add(1, Ordering::SeqCst) {
                    0 => Err(crate::environments::seed::Failure::Apply.message().into()),
                    2 => Err(crate::environments::seed::Failure::Busy.message().into()),
                    _ => Err("launch attempted".into()),
                }
            }
            _ => panic!("unexpected Docker call {args:?}"),
        });
        let driver = Driver { root: tmp.path().into(), docker };
        assert!(driver.observe_entry(&e, false).unwrap().is_none());
        mode.store(1, Ordering::SeqCst);
        let mut legacy = e.clone();
        legacy.seed_version = 0;
        let save = |receipt: &Entry| {
            let mut store = Store::open(tmp.path()).unwrap();
            store.entries[0] = receipt.clone();
            store.save().unwrap();
        };
        save(&legacy);
        assert!(driver.observe_entry(&legacy, true).unwrap().is_none());
        assert!(driver.observe_entry(&legacy, false).unwrap().is_none());
        save(&e);
        assert!(driver.observe_entry(&e, false).unwrap().is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        for _ in 0..2 {
            assert!(matches!(driver.observe_entry(&e, true), Err(ObserveError::Launch(_))));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        crate::environments::monitor::live(&e);
        assert!(driver.observe_entry(&e, false).unwrap().is_none());
        mode.store(2, Ordering::SeqCst);
        assert!(matches!(driver.observe_entry(&e, true), Err(ObserveError::Launch(e)) if e.contains("busy")));
        assert!(driver.observe_entry(&e, true).is_err());
        assert!(driver.observe_entry(&e, true).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        save(&legacy);
        assert!(matches!(driver.observe_entry(&legacy, true), Err(ObserveError::Control(e)) if e.contains("needs an update")));
        assert_eq!(calls.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn coordinator_detach_during_prepare_inspection_revokes_the_starting_relay() {
        let _alone = crate::agents::stops_for_test();
        let tmp = tempfile::tempdir().unwrap();
        let mut e = current_fixture("work");
        let id = "e".repeat(64);
        e.record.container_id = Some(id.clone());
        e.seed_id = Some("d".repeat(64));
        e.seeded = true;
        e.seed_removed = true;
        e.ready = true;
        resume_volume(&mut e, tmp.path());
        let owner = crate::environments::coordinator::Connection::default();
        let generation = owner.reserve(&e.record.id, id.clone()).unwrap();
        let inspecting = owner.clone();
        let fixture = e.clone();
        let sidecar = std::sync::Mutex::new(sidecar::interruptions::Resources::recorded(&fixture));
        let docker = Docker::scripted(move |args| match args {
            _ if sidecar::interruptions::Resources::handles(&fixture, args) => sidecar.lock().unwrap().call(&fixture, args),
            ["info", ..] => Ok(engine_fixture(&fixture.record.engine_id).to_string().into_bytes()),
            ["volume", "ls", ..] => Ok(fixture.record.volume.as_bytes().to_vec()),
            ["volume", "inspect", ..] => Ok(volume(&fixture).to_string().into_bytes()),
            ["container", "inspect", ..] => {
                inspecting.cancel(&fixture.record.id, generation);
                Ok(container_fixture(&fixture, &id, false, true).to_string().into_bytes())
            }
            ["exec", "-u", "agent", _, "/usr/bin/sha256sum", "--", exe] => Ok(format!("{}  {exe}\n", fixture.core_hash).into_bytes()),
            _ => panic!("a canceled inspection must not send {args:?}"),
        });
        let driver = Driver { root: tmp.path().to_owned(), docker };
        assert!(owner.prepare(&e.record.id, generation, || Ok(driver)).unwrap_err().contains("attachment changed"));
        assert!(owner.prepare(&e.record.id, generation, || panic!("canceled claim")).is_err());
    }

    #[test]
    fn replacement_between_lookup_and_pin_is_never_written() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let tmp = tempfile::tempdir().unwrap();
        let mut e = current_fixture("work");
        let image = resume_volume(&mut e, tmp.path());
        let holder = "d".repeat(64);
        let probes = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&probes);
        let fixture = e.clone();
        let sidecar = std::sync::Mutex::new(sidecar::interruptions::Resources::recorded(&fixture));
        let registry = tmp.path().join(DIRECTORY).join("registry.json");
        let docker = Docker::scripted(move |args| match args {
            _ if sidecar::interruptions::Resources::handles(&fixture, args) => sidecar.lock().unwrap().call(&fixture, args),
            ["info", ..] => Ok(engine_fixture(&fixture.record.engine_id).to_string().into_bytes()),
            ["volume", "ls", ..] => Ok(fixture.record.volume.as_bytes().to_vec()),
            ["volume", "inspect", ..] => {
                let mut v = volume(&fixture);
                if count.fetch_add(1, Ordering::Relaxed) != 0 {
                    v["CreatedAt"] = json!("2026-12-10T00:01:00Z");
                }
                Ok(v.to_string().into_bytes())
            }
            ["container", "ls", ..] => Ok(Vec::new()),
            ["container", "create", ..] => {
                assert!(args.contains(&format!("type=volume,source={},target={SEED},volume-nocopy", fixture.record.volume).as_str()));
                assert!(!args.iter().any(|arg| arg.contains(SOCKET)));
                assert!(!args.iter().any(|arg| arg.starts_with("LUNA_CONTAINER_CREATION")));
                Ok(holder.as_bytes().to_vec())
            }
            ["container", "inspect", ..] => {
                let saved: Value = serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
                assert_eq!(saved["entries"][0]["seed_id"], holder);
                Ok(container_fixture(&fixture, &holder, true, false).to_string().into_bytes())
            }
            _ => panic!("unexpected Docker call, replacement must not be changed: {args:?}"),
        });
        let d = Driver { root: tmp.path().to_owned(), docker };
        assert_eq!(d.provision(e.record.name.clone(), &image, None, || Ok(b"core".to_vec())).unwrap_err(), RECOVERY);
        assert_eq!(Store::snapshot(tmp.path()).unwrap()[0].recovery_reason, Some(RecoveryReason::ReplacedVolume));
        assert_eq!(probes.load(Ordering::Relaxed), 2);
        assert_eq!(d.inspect(&e.record.id).unwrap().state, State::Recovery);
    }

    #[test]
    fn a_lookalike_with_the_replayed_legacy_nonce_is_never_adopted() {
        for seed in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let mut e = current_fixture("work");
            let holder = "d".repeat(64);
            if !seed {
                e.seed_id = Some(holder.clone());
                e.seeded = true;
            }
            let image = resume_volume(&mut e, tmp.path());
            let fixture = e.clone();
            let sidecar = std::sync::Mutex::new(sidecar::interruptions::Resources::recorded(&fixture));
            let lookalike = "e".repeat(64);
            let mut matching = container_fixture(&fixture, &lookalike, seed, false);
            let legacy_nonce = if seed { "1" } else { "2" }.repeat(32);
            matching["Config"]["Env"].as_array_mut().unwrap().push(json!(format!("LUNA_CONTAINER_CREATION={legacy_nonce}")));
            assert_eq!(verify_container(&fixture, &lookalike, seed, &matching).unwrap(), State::Stopped);
            let docker = Docker::scripted(move |args| match args {
                _ if sidecar::interruptions::Resources::handles(&fixture, args) => sidecar.lock().unwrap().call(&fixture, args),
                ["info", ..] => Ok(engine_fixture(&fixture.record.engine_id).to_string().into_bytes()),
                ["volume", "ls", ..] => Ok(fixture.record.volume.as_bytes().to_vec()),
                ["volume", "inspect", ..] => Ok(volume(&fixture).to_string().into_bytes()),
                ["container", "ls", ..] => Ok(lookalike.as_bytes().to_vec()),
                ["container", "inspect", .., id] if *id == holder => {
                    Ok(container_fixture(&fixture, &holder, true, false).to_string().into_bytes())
                }
                _ => panic!("lookalike must not be inspected, started or removed: {args:?}"),
            });
            let d = Driver { root: tmp.path().to_owned(), docker };
            assert_eq!(d.provision(e.record.name.clone(), &image, None, || Ok(b"core".to_vec())).unwrap_err(), RECOVERY);
            assert_eq!(d.inspect(&e.record.id).unwrap().state, State::Recovery);
            let store = Store::open(tmp.path()).unwrap();
            assert_eq!(store.entries[0].recovery_reason, Some(RecoveryReason::NameConflict));
            assert_eq!(store.entries[0].seed_id, e.seed_id);
            assert!(store.entries[0].record.container_id.is_none());
        }
    }

    #[test]
    fn create_receipt_is_durable_before_the_management_container_is_inspected() {
        let tmp = tempfile::tempdir().unwrap();
        let mut e = current_fixture("work");
        let holder = "d".repeat(64);
        let new_id = "e".repeat(64);
        e.seed_id = Some(holder.clone());
        e.seeded = true;
        let image = resume_volume(&mut e, tmp.path());
        let fixture = e.clone();
        let sidecar = std::sync::Mutex::new(sidecar::interruptions::Resources::recorded(&fixture));
        let receipt = new_id.clone();
        let registry = tmp.path().join(DIRECTORY).join("registry.json");
        let docker = Docker::scripted(move |args| match args {
            _ if sidecar::interruptions::Resources::handles(&fixture, args) => sidecar.lock().unwrap().call(&fixture, args),
            ["info", ..] => Ok(engine_fixture(&fixture.record.engine_id).to_string().into_bytes()),
            ["volume", "ls", ..] => Ok(fixture.record.volume.as_bytes().to_vec()),
            ["volume", "inspect", ..] => Ok(volume(&fixture).to_string().into_bytes()),
            ["container", "ls", ..] => Ok(Vec::new()),
            ["container", "create", ..] => Ok(receipt.as_bytes().to_vec()),
            ["container", "inspect", .., id] if *id == holder => {
                Ok(container_fixture(&fixture, &holder, true, false).to_string().into_bytes())
            }
            ["container", "inspect", .., id] if *id == receipt => {
                let saved: Value = serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
                assert_eq!(saved["entries"][0]["record"]["containerId"], receipt);
                Err("stop after verifying the checkpoint order".into())
            }
            _ => panic!("unexpected Docker call: {args:?}"),
        });
        let d = Driver { root: tmp.path().to_owned(), docker };
        assert_eq!(
            d.provision(e.record.name, &image, None, || Ok(b"core".to_vec())).unwrap_err(),
            "stop after verifying the checkpoint order"
        );
        assert_eq!(Store::open(tmp.path()).unwrap().entries[0].record.container_id.as_deref(), Some(new_id.as_str()));
    }

    #[test]
    fn a_named_volume_without_a_creation_receipt_requires_recovery() {
        let tmp = tempfile::tempdir().unwrap();
        let mut e = current_fixture("work");
        e.core_hash = format!("{:x}", Sha256::digest(b"core"));
        let mut store = Store::open(tmp.path()).unwrap();
        store.entries.push(e.clone());
        store.save().unwrap();
        drop(store);
        let image = ImageDescriptor::from_verified_manifest(
            super::super::REPOSITORY,
            &e.record.image_digest,
            e.record.image_version,
            super::super::PLATFORM,
        )
        .unwrap();
        let fixture = e.clone();
        let sidecar = std::sync::Mutex::new(sidecar::interruptions::Resources::recorded(&fixture));
        let docker = Docker::scripted(move |args| match args {
            _ if sidecar::interruptions::Resources::handles(&fixture, args) => sidecar.lock().unwrap().call(&fixture, args),
            ["info", ..] => Ok(engine_fixture(&fixture.record.engine_id).to_string().into_bytes()),
            ["volume", "ls", ..] => Ok(fixture.record.volume.as_bytes().to_vec()),
            ["volume", "inspect", ..] => Ok(volume(&fixture).to_string().into_bytes()),
            _ => panic!("a volume without a receipt must not be used: {args:?}"),
        });
        let d = Driver { root: tmp.path().to_owned(), docker };
        assert_eq!(d.provision(e.record.name.clone(), &image, None, || Ok(b"core".to_vec())).unwrap_err(), RECOVERY);
        assert!(Store::snapshot(tmp.path()).unwrap()[0].missing_receipt());
        assert_eq!(d.inspect(&e.record.id).unwrap().state, State::Recovery);
    }

    #[test]
    fn relay_checks_engine_when_spawned_not_when_requested() {
        let tmp = tempfile::tempdir().unwrap();
        let mut e = current_fixture("work");
        e.seed_id = Some("d".repeat(64));
        e.seeded = true;
        e.seed_removed = true;
        e.record.container_id = Some("e".repeat(64));
        e.ready = true;
        resume_volume(&mut e, tmp.path());
        let docker = Docker::scripted(|args| match args {
            ["info", ..] => Ok(engine_fixture("different-engine").to_string().into_bytes()),
            _ => panic!("a different engine must not receive relay commands"),
        });
        let d = Driver { root: tmp.path().to_owned(), docker };
        let pending = d.relay_command(&e.record.id, e.record.container_id.as_ref().unwrap());
        assert!(
            matches!(pending.start::<()>(|_| panic!("foreign engine reached spawn")), Err(RelayError::Unavailable(why)) if why.contains("engine changed"))
        );
    }

    #[test]
    fn name_fits_socket_path() {
        let name = "a".repeat(EnvironmentName::MAX);
        let e = entry(&name);
        assert_eq!(e.record.name.projects().len(), 255);
        for bad in [format!("{name}a"), "-foo".into(), "8foo".into(), "OTHER".into(), "x.y".into(), "x/y".into(), "".into()] {
            assert!(EnvironmentName::try_from(bad).is_err());
        }
        assert!(EnvironmentId::try_from("--host".to_owned()).is_err());
    }

    #[test]
    fn foreign_volume_is_never_adopted() {
        let mut e = entry("work");
        let v = volume(&e);
        e.volume_created = Some(verify_volume(&e, &v).unwrap());
        for (field, wrong) in [
            ("Labels", json!({})),
            ("Driver", json!("foreign")),
            ("Mountpoint", json!("/elsewhere")),
            ("CreatedAt", json!("2026-12-11T00:00:00Z")),
            ("Options", json!({"device": "another mount"})),
        ] {
            let mut bad = v.clone();
            bad[field] = wrong;
            assert!(verify_volume(&e, &bad).is_err(), "{field}");
        }
        for label in [FLAVOR_LABEL, OWNER, ROLE] {
            let mut bad = v.clone();
            bad["Labels"][label] = json!("foreign");
            assert!(verify_volume(&e, &bad).is_err(), "{label}");
        }
    }

    #[test]
    fn engine_change_aborts() {
        let e = entry("work");
        assert!(same_engine("desktop-1", &e.record.engine_id).is_ok());
        assert!(same_engine("desktop-2", &e.record.engine_id).is_err());
    }

    #[test]
    fn descriptor_rejects_another_repository_tag_version_or_platform() {
        let descriptor = |repo, hash, version, platform| ImageDescriptor::from_verified_manifest(repo, hash, version, platform);
        let hash = format!("sha256:{}", "a".repeat(64));
        let repo = super::super::REPOSITORY;
        let platform = super::super::PLATFORM;
        assert!(descriptor(repo, &hash, 1, platform).is_ok());
        assert!(descriptor("foreign/image", &hash, 1, platform).is_err());
        assert!(descriptor(repo, "latest", 1, platform).is_err());
        assert!(descriptor(repo, &hash, 0, platform).is_err());
        assert!(descriptor(repo, &hash, 1, "linux/arm64").is_err());
    }

    #[test]
    fn image_inspect_requires_the_qualified_digest_even_with_the_right_platform() {
        let e = entry("work");
        let image = ImageDescriptor::from_verified_manifest(
            super::super::REPOSITORY,
            &e.record.image_digest,
            e.record.image_version,
            super::super::PLATFORM,
        )
        .unwrap();
        let wrong = format!("ghcr.io/other/env-luna@{}", e.record.image_digest);
        let expected = image.reference();
        let info = json!({"ID": "desktop-1", "OperatingSystem": "Docker Desktop", "OSType": "linux",
            "Architecture": "x86_64", "DockerRootDir": "/var/lib/docker"});
        let docker = Docker::scripted(move |argv| match argv {
            ["info", ..] => Ok(serde_json::to_vec(&info).unwrap()),
            ["image", "inspect", "--format", _, reference] if *reference == expected => Ok(serde_json::to_vec(&json!({
                "Id": e.image_id, "Os": "linux", "Architecture": "amd64", "RepoDigests": [wrong],
            }))
            .unwrap()),
            _ => panic!("unexpected Docker command {argv:?}"),
        });
        assert!(Engine::new(&docker).unwrap().select_image(&image, None).unwrap_err().contains("expected Linux environment image"));
    }

    #[test]
    fn duplicate_create_converges() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = Store::open(tmp.path()).unwrap();
        let e = entry("work");
        a.entries.push(e.clone());
        a.save().unwrap();
        assert!(Store::open(tmp.path()).is_err(), "a second writer must not race the first");
        drop(a);
        let b = Store::open(tmp.path()).unwrap();
        assert_eq!(b.entries.iter().find(|other| other.record.name == e.record.name).unwrap().record.id, e.record.id);
        assert_eq!(b.entries.len(), 1);
    }

    #[test]
    fn partial_create_resumes() {
        let tmp = tempfile::tempdir().unwrap();
        let mut e = entry("work");
        let v = volume(&e);
        let mut a = Store::open(tmp.path()).unwrap();
        a.entries.push(e.clone());
        a.save().unwrap();
        drop(a);
        let mut b = Store::open(tmp.path()).unwrap();
        let resumed = &b.entries[0];
        assert_eq!(resumed.record, e.record);
        assert!(ready(resumed).is_err());
        b.entries[0].volume_created = Some(verify_volume(resumed, &v).unwrap());
        b.save().unwrap();
        drop(b);
        e.volume_created = verify_volume(&e, &v).ok();
        let c = Store::open(tmp.path()).unwrap();
        assert_eq!(c.entries[0].volume_created, e.volume_created);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_copy_preserves_previous_exe() {
        use std::{io::Write, process::Stdio};
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join(".luna");
        std::fs::create_dir(&data).unwrap();
        let exe = data.join("luna");
        let install = |bytes: &[u8], hash: &str| {
            let mut child = Command::new("/bin/sh")
                .env("HOME", tmp.path())
                .args(["-c", include_str!("../../../docker/env-luna/install-core.sh"), "install-core", hash])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            let _ = child.stdin.take().unwrap().write_all(bytes);
            child.wait().unwrap().success()
        };
        let good = b"good";
        let hash = format!("{:x}", Sha256::digest(good));
        assert!(!install(b"short", &hash));
        assert!(!exe.exists());
        assert!(install(good, &hash));
        assert!(install(good, &hash));
        assert!(!install(b"short", &hash));
        assert_eq!(std::fs::read(exe).unwrap(), good);
        assert_eq!(std::fs::read_dir(data).unwrap().count(), 1);
    }

    #[test]
    fn relay_argv_has_no_tty() {
        let mut e = entry("work");
        let container = "a".repeat(64);
        e.record.container_id = Some(container.clone());
        let (id, exe) = relay_target(&e).unwrap();
        assert_eq!(id, container);
        assert_eq!(relay_args(id, &exe), ["exec", "-i", "-u", "agent", id, &exe, "relay-seeded"]);
        assert_eq!(exe, format!("{}/luna", e.data()));
    }

    #[test]
    fn foreign_container_and_unexpected_host_mounts_are_refused() {
        let e = entry("work");
        let id = "d".repeat(64);
        let c = container_fixture(&e, &id, false, true);
        assert_eq!(verify_container(&e, &id, false, &c), Ok(State::Running));
        assert!(verify_container(&e, &"e".repeat(64), false, &c).is_err());
        assert!(verify_container(&e, &id, true, &c).is_err());
        for (field, wrong) in [
            ("Image", json!("other")),
            ("Config/Image", json!(e.image_id)),
            ("HostConfig/Privileged", json!(true)),
            ("HostConfig/NetworkMode", json!("host")),
            ("Config/User", json!("root")),
            ("Config/Labels", json!({})),
            ("Mounts/1/Source", json!("/host/home/user")),
            ("Mounts/1/Propagation", json!("shared")),
            ("Mounts/0/Destination", json!("/work")),
        ] {
            let mut bad = c.clone();
            *bad.pointer_mut(&format!("/{field}")).unwrap() = wrong;
            assert!(verify_container(&e, &id, false, &bad).is_err(), "{field}");
        }
        let mut bad = c.clone();
        bad["Mounts"].as_array_mut().unwrap().push(json!({"Type": "bind", "Source": "/another"}));
        assert!(verify_container(&e, &id, false, &bad).is_err());
    }
}
