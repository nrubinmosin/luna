use super::*;
use crate::environments::said::in_words;
use crate::environments::store::{Removed, ReplacedImage};
use crate::environments::update::{self as logic, Journal, Phase, Progress, Provisioning, Recover, RecoveryOffer, Request, Row};
use crate::environments::{control, seed};
use crate::ipc::GuestIdentity;
use std::collections::BTreeSet;
use std::path::Path;

fn needs_core_refresh(e: &Entry) -> bool {
    !seed::environment_seed(e) || !seed::has_this_builds_core(e)
}

fn settings_row(e: Entry, image_usable: bool) -> Row {
    let fingerprint = lifecycle::fingerprint(&e);
    let legacy = e.require_current().is_err();
    let supported = !legacy && e.maintenance == logic::MAINTENANCE_VERSION;
    let needs_core_refresh = needs_core_refresh(&e);
    let provisioning = if legacy {
        Some(Provisioning::LegacyLayout)
    } else if e.recovery {
        Some(match e.recovery_reason {
            _ if e.missing_receipt() => Provisioning::MissingReceipt,
            Some(RecoveryReason::NameConflict) => Provisioning::NameConflict,
            Some(RecoveryReason::WrongVolume) => Provisioning::WrongVolume,
            Some(RecoveryReason::ReplacedVolume) => Provisioning::ReplacedVolume,
            _ => Provisioning::UnknownRecovery,
        })
    } else if !e.ready {
        Some(if image_usable { Provisioning::RetryCreation } else { Provisioning::ImageUnavailable })
    } else {
        None
    };
    let recovery = if legacy || (e.missing_receipt() && !e.lost_candidate()) { None } else { e.update }
        .map(|j| RecoveryOffer { nonce: j.nonce, candidate_digest: j.digest });
    Row {
        record: e.record,
        supported,
        needs_core_refresh,
        recovery,
        provisioning,
        fingerprint,
        removing: e.removal.is_some(),
        status: "Checking",
        probe_error: None,
        removable: false,
        forget_resources: None,
    }
}

#[cfg(test)]
#[test]
fn settings_rows_distinguish_incomplete_creation_from_a_missing_receipt() {
    let mut entry = super::tests::entry("work");
    entry.ready = false;
    assert_eq!(settings_row(entry.clone(), true).provisioning, Some(Provisioning::LegacyLayout));
    entry.sidecar = Some(super::super::store::Sidecar::new());
    assert_eq!(settings_row(entry.clone(), false).provisioning, Some(Provisioning::ImageUnavailable));
    entry.recovery = true;
    assert_eq!(settings_row(entry.clone(), true).provisioning, Some(Provisioning::UnknownRecovery));
    entry.recovery_reason = Some(RecoveryReason::MissingVolumeReceipt);
    assert_eq!(settings_row(entry.clone(), true).provisioning, Some(Provisioning::MissingReceipt));
    entry.ready = true;
    assert_eq!(settings_row(entry.clone(), false).provisioning, Some(Provisioning::UnknownRecovery));
    entry.recovery_reason = None;
    entry.recovery = false;
    assert_eq!(settings_row(entry, true).provisioning, None);
}

/// Nothing runs in a stopped one that could tell of its version: what put the
/// core in decides whether the same image is offered for its core alone.
#[cfg(test)]
#[test]
fn a_stopped_environment_with_another_builds_core_needs_a_refresh() {
    let mut entry = super::tests::entry("work");
    entry.extra = seed::capabilities(&entry.core_hash);
    seed::record_environment_seed(&mut entry);
    assert!(!settings_row(entry.clone(), true).needs_core_refresh);
    entry.extra.clear();
    seed::record_environment_seed(&mut entry);
    assert!(settings_row(entry, true).needs_core_refresh, "put in by a Luna from before the mark");
}

impl Driver {
    #[cfg(all(luna_test, windows))]
    pub(in crate::environments) fn test_refresh(&self, id: &EnvironmentId) -> Result<EnvironmentRecord, String> {
        let target = Target::open(&self.root, id)?;
        let record = &target.entry.record;
        let digest = record.image_digest.clone();
        let container = record.container_id.clone().ok_or(RECOVERY)?;
        let offer = image::update_offer()?;
        if offer.digest != digest || offer.image_version != record.image_version {
            return Err("The fixture did not offer the installed image.".into());
        }
        let request = Request {
            id: id.clone(),
            expected_revision: 0,
            expected_container_id: container,
            expected_digest: digest.clone(),
            offered_digest: digest,
        };
        self.update(target, &request, |_| {})
    }

    pub(crate) fn update_rows(probe: Option<&(Self, String)>, checking: bool, only: Option<&EnvironmentId>) -> Result<Vec<Row>, String> {
        let root = probe.map_or_else(crate::paths::data_dir, |(driver, _)| driver.root.clone());
        let entries = Store::snapshot(&root)?;
        let resume = (!cfg!(luna_test) && entries.iter().any(|e| !e.ready && !e.recovery))
            .then(|| image::ResumeImages::compiled(&root).ok())
            .flatten();
        let engine = probe.map(|(driver, id)| Engine { docker: &driver.docker, id: id.clone() });
        let pinned = entries.iter().filter_map(|e| e.source().map(|(id, _)| id.clone())).collect::<Vec<_>>();
        Ok(entries
            .into_iter()
            .filter(|e| if checking { only == Some(&e.record.id) } else { only.is_none_or(|id| id == &e.record.id) })
            .map(|e| {
                let image_usable = cfg!(luna_test) || resume.as_ref().is_some_and(|images| images.recorded(&e.record).is_ok());
                let ((status, removable, forgettable), probe_error) = lifecycle::status_with_probe_error(&engine, &e, checking);
                let pinned = pinned.contains(&e.record.id);
                let status = if pinned { "Archived source in use" } else { status };
                Row {
                    status,
                    probe_error,
                    removable: removable && !pinned,
                    forget_resources: (forgettable && !pinned).then(|| lifecycle::resource_names(&e)),
                    ..settings_row(e, image_usable)
                }
            })
            .collect())
    }

    pub(in crate::environments) fn update(
        &self,
        target: Target,
        request: &Request,
        progress: impl Fn(Progress),
    ) -> Result<EnvironmentRecord, String> {
        target.entry.require_current()?;
        request.check(&target.entry.record)?;
        check_new_update(&target.entry)?;
        progress(Progress::Downloading);
        let offer = image::update_offer()?;
        let bytes = || artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?.bytes_for_copy();
        self.update_with(target, request, &offer, bytes, progress)
    }

    pub(in crate::environments) fn recover_update(
        &self,
        mut store: Target,
        request: &Recover,
        progress: impl Fn(Progress),
    ) -> Result<EnvironmentRecord, String> {
        let old = &store.entry;
        old.require_current()?;
        if old.update.as_ref().is_none_or(|j| j.nonce != request.nonce || j.digest != request.candidate_digest) {
            return Err("The update changed meanwhile. Look at it again in Environments.".into());
        }
        if old.maintenance != logic::MAINTENANCE_VERSION {
            return Err(logic::RECREATE.into());
        }
        let engine = Engine::new(&self.docker)?;
        engine.check_entry(old)?;
        progress(Progress::Restoring);
        reconcile(&engine, &mut store)
    }

    /// Removes the images updates have replaced, gigabytes that nothing would
    /// read again. No environment waits for it, and what goes wrong is only
    /// logged: one that stays is looked at again the next time.
    pub(in crate::environments) fn clean_images(&self) -> Result<(), String> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let (images, removed) = Store::leftovers(&self.root)?;
        if images.is_empty() {
            return Ok(());
        }
        let engine = Engine::new(&self.docker)?;
        let removed: Vec<_> = removed.into_iter().filter(|e| e.engine == engine.id).collect();
        let mut gone = Vec::new();
        for image in images.into_iter().filter(|image| image.engine == engine.id) {
            let cleaned = replaced_image(&engine, &self.root, &image, &removed).and_then(|names| {
                // By Luna's own name for it and never forced: a tag somebody
                // gave the image keeps it, and Docker refuses what a container
                // made since the look holds.
                names.iter().try_for_each(|name| engine.call(&["image", "rm", name], Input::None, TRANSFER).map(drop))?;
                Ok(!names.is_empty())
            });
            let digest = &image.digest;
            match cleaned {
                Ok(true) => crate::log::info("environments", &format!("removed the previous environment image {digest}")),
                Ok(false) => crate::log::info("environments", &format!("the previous environment image {digest} is gone already")),
                Err(why) => {
                    crate::log::info("environments", &format!("kept the previous environment image {digest}: {why}"));
                    continue;
                }
            }
            gone.push(image);
        }
        // Read after the images, which its volumes may have held.
        let left = volume_owners(&engine)?;
        let removed: Vec<_> = removed.into_iter().filter(|e| !left.contains(&e.id)).collect();
        Store::cleaned(&self.root, &gone, &removed)
    }

    fn update_with(
        &self,
        mut store: Target,
        request: &Request,
        image: &ImageDescriptor,
        verified_bytes: impl FnOnce() -> Result<Vec<u8>, String>,
        progress: impl Fn(Progress),
    ) -> Result<EnvironmentRecord, String> {
        let old = store.entry.clone();
        request.check(&old.record)?;
        check_new_update(&old)?;
        if image.digest != request.offered_digest {
            return Err("The authenticated offer changed. Check for an update again.".into());
        }
        if !logic::installer_advertised(image) {
            return Err("The offered environment image does not advertise installer contract 1.".into());
        }
        let engine = Engine::new(&self.docker)?;
        engine.check_entry(&old)?;
        ready(&store.entry)?;
        image::check_for_create(&Store::open(&self.root)?, image)?;
        sidecar::preflight(old.sidecar.is_some())?;
        let bytes = verified_bytes()?;
        let core_hash = format!("{:x}", Sha256::digest(&bytes));
        let core_refresh =
            image.digest == old.record.image_digest && image.image_version == old.record.image_version && core_hash != old.core_hash;
        if !(logic::advances(&old.record, image) || core_refresh) {
            // An older Luna that finished an update of ours kept the core and
            // dropped the record of it, so it was offered again. The core is
            // this one: only the record is to be written.
            if image.digest == old.record.image_digest && image.image_version == old.record.image_version && core_hash == old.core_hash {
                let mut known = old.clone();
                known.extra.extend(seed::capabilities(&core_hash));
                if needs_core_refresh(&old) && !needs_core_refresh(&known) {
                    store.entry = known;
                    store.save()?;
                    return Ok(old.record);
                }
            }
            return Err("There is no newer environment image or Linux executable to install.".into());
        }
        progress(Progress::Downloading);
        let image_id = engine.select_image(image, None)?;
        if old.layout3() {
            engine.layout_image(&image_id, image.image_version)?;
        }
        if !engine.installer_supported(&image_id)? {
            return Err("The offered environment image does not declare installer contract 1.".into());
        }
        let state = engine.existing(&old)?;
        let _floor = image::pin(&self.root, image)?;
        store.entry.update = Some(Journal {
            extra: seed::capabilities(&core_hash),
            phase: Phase::Planned,
            was_running: state == State::Running,
            nonce: crate::secret::random_hex(16),
            image_id,
            digest: image.digest.clone(),
            version: image.image_version,
            core_hash,
            candidate: None,
            control: true,
            seed_version: seed::VERSION,
        });
        fault("before-journal")?;
        store.save()?;
        fault("after-journal")?;
        match replace(&engine, &mut store, image, bytes, &progress) {
            Ok(record) => Ok(record),
            Err(error) if store.entry.update.as_ref().is_some_and(|j| j.phase.verified()) => {
                Err(format!("{} Choose Finish the update in Environments.", sentence(&in_words(error))))
            }
            Err(error) => {
                progress(Progress::Restoring);
                match reconcile(&engine, &mut store) {
                    Ok(_) => Err(error),
                    Err(restore) => Err(format!("{} Recovery is required: {}", sentence(&in_words(error)), in_words(restore))),
                }
            }
        }
    }
}

/// `why` with one period at its end, whether it brings its own or not.
fn sentence(why: &str) -> String {
    format!("{}.", why.trim_end().trim_end_matches('.'))
}

fn check_new_update(old: &Entry) -> Result<(), String> {
    if old.removal.is_some() {
        return Err("Finish removing it in Environments first.".into());
    }
    if old.update.is_some() {
        return Err("An update broke off before. Choose Finish the update in Environments.".into());
    }
    if old.maintenance != logic::MAINTENANCE_VERSION {
        return Err(logic::RECREATE.into());
    }
    Ok(())
}

pub(super) fn candidate(old: &Entry, journal: &Journal) -> Entry {
    let mut next = old.clone();
    next.record.container_id = journal.candidate.clone();
    next.record.image_digest.clone_from(&journal.digest);
    next.record.image_version = journal.version;
    next.image_id.clone_from(&journal.image_id);
    next.named_core |= next.core_hash != journal.core_hash;
    next.core_hash.clone_from(&journal.core_hash);
    next.slot = Some(journal.nonce.clone());
    next.control = journal.control;
    next.seed_version = journal.seed_version;
    for kept in seed::OF_THE_CORE {
        next.extra.remove(kept);
        if let Some(value) = journal.extra.get(kept) {
            next.extra.insert(kept.into(), value.clone());
        }
    }
    if seed::environment_seed(&next) {
        seed::record_environment_seed(&mut next);
    }
    next.update = None;
    next
}

fn replace(
    engine: &Engine<'_>,
    store: &mut Target,
    image: &ImageDescriptor,
    bytes: Vec<u8>,
    progress: &impl Fn(Progress),
) -> Result<EnvironmentRecord, String> {
    let old = store.entry.clone();
    let journal = old.update.as_ref().unwrap();
    // An inspector staged for recovery already lives in the candidate's
    // shared volume. Verify it there instead of copying the binary twice.
    let mut install = Some(bytes);
    progress(Progress::CheckingActivity);
    if engine.existing(&old)? == State::Running {
        verify_core_file(engine, &old)?;
        if let Err(why) = stop_after(
            engine,
            &old,
            || Ok(install.take().expect("single inspector request")),
            || {
                // Discovery, control admission and sealing can all fail before
                // any stop was sent. Keep those failures safe to retry.
                store.entry.update.as_mut().unwrap().phase = Phase::Stopping;
                if let Err(e) = store.save() {
                    store.entry.update.as_mut().unwrap().phase = Phase::Planned;
                    return Err(e);
                }
                Ok(())
            },
        ) {
            if control::maintenance_refused(&why) {
                // Where this cannot be written, `reconcile` drops the journal
                // or says why not: the refusal stays what is reported.
                store.entry.update.as_mut().unwrap().phase = Phase::Planned;
                let _ = store.save();
            }
            return Err(why);
        }
    }
    fault("after-stop")?;
    progress(Progress::Replacing);
    let mut next = candidate(&old, journal);
    store.entry.update.as_mut().unwrap().phase = Phase::Creating;
    store.save()?;
    stopped(engine, &old)?;
    let Claim::Created(receipt) = engine.create_unclaimed(&next, image, false)? else { return Err(RECOVERY.into()) };
    fault("before-candidate-receipt")?;
    next.record.container_id = Some(receipt.clone());
    let journal = store.entry.update.as_mut().unwrap();
    journal.candidate = Some(receipt);
    journal.phase = Phase::Probing;
    store.save()?;
    fault("after-create")?;
    stopped(engine, &old)?;
    sidecar::start(engine, store, &next)?;
    if let Some(bytes) = install.filter(|_| next.named_core && old.core_hash != next.core_hash) {
        let (id, _) = relay_target(&next)?;
        engine.existing(&next)?;
        engine.call(
            &["exec", "-i", "-u", "agent", id, "/usr/local/bin/install-core.sh", &next.core_hash, "--named"],
            Input::Copy(bytes),
            TRANSFER,
        )?;
    }
    progress(Progress::CheckingReplacement);
    verify_core_file(engine, &next)?;
    let welcome = engine.welcome_mode(&next, true)?;
    if !valid_candidate(&next, &welcome) {
        return Err("The replacement relay did not match this environment and Luna build.".into());
    }
    fault("failed-handshake")?;
    // Read back the fixed account root and work directory, without importing
    // guest pathnames or filenames into the window.
    readback(engine, &next)?;
    store.entry.update.as_mut().unwrap().phase = Phase::Verified;
    store.save()?;
    finish(engine, store)
}

fn readback(engine: &Engine<'_>, next: &Entry) -> Result<(), String> {
    let (id, exe) = relay_target(next)?;
    engine.existing(next)?;
    if !engine.run(&["exec", "-u", "agent", id, &exe, "relay-readback"]).is_ok_and(|stamp| stamp == b"ok\n") {
        return Err("The replacement cannot read its own accounts and work directory.".into());
    }
    Ok(())
}

fn valid_candidate(next: &Entry, welcome: &Welcome) -> bool {
    welcome.maintenance == logic::MAINTENANCE_VERSION && GuestIdentity::expected(next.record.id.clone().into()).accepts(welcome)
}

// Return the ID of an unverified candidate that has lost its rollback
// target. Neither recovery nor removal may destroy the only unverified container.
pub(super) fn discard_candidate(engine: &Engine<'_>, old: &Entry, journal: &Journal) -> Result<Option<String>, String> {
    let mut next = candidate(old, journal);
    if let Some(id) = &journal.candidate {
        if engine.has_container(id)? {
            // Explicit removal can follow a verified update past removal and even
            // rename. Only an exact full-ID lookup can prove absence.
            if engine.has_container(old.record.container_id.as_deref().ok_or(RECOVERY)?)? {
                stopped(engine, old)?;
            } else if !journal.phase.verified() {
                return Ok(Some(id.clone()));
            } else if journal.phase == Phase::Renaming && engine.container_named(&old.record.volume)?.as_ref() == Some(id) {
                next.slot = None;
            }
            if engine.existing(&next)? == State::Running {
                // This receipt has never been published to a regular relay.
                // Only the probe core (which does not accept commands or
                // restore work) may have started on it.
                probe_processes_only(engine, &next)?;
                engine.existing(&next)?;
                engine.run(&["container", "stop", "--time", "2", id])?;
            }
            stopped(engine, &next)?;
            engine.run(&["container", "rm", id])?;
        }
    }
    Ok(None)
}

fn reconcile(engine: &Engine<'_>, store: &mut Target) -> Result<EnvironmentRecord, String> {
    let old = store.entry.clone();
    let journal = old.update.as_ref().ok_or("There is no environment update to recover")?;
    if journal.phase.verified() {
        return finish(engine, store);
    }
    let next = candidate(&old, journal);
    if journal.phase == Phase::Stopping {
        // Nothing was made or removed yet, and a guest stops only while it is
        // sealed and idle. So an original that still runs after a stop's own
        // time was refused it, and only the journal has to go. One that stops
        // meanwhile is started again below.
        stops(engine, &old, || false)?;
    }
    if let Some(id) = discard_candidate(engine, &old, journal)? {
        store.entry.recovery = true;
        store.entry.recovery_reason = Some(RecoveryReason::MissingUpdateOriginal);
        store.save()?;
        return Err(format!(
            "The original container is missing. Luna kept the unverified replacement {id}. Check Docker Desktop before choosing Forget."
        ));
    }
    if journal.candidate.is_none() && journal.phase == Phase::Creating {
        let mut retained = Vec::new();
        lifecycle::cleanup_unrecorded(engine, &next, false, &mut retained)?;
        if !retained.is_empty() {
            store.entry.recovery = true;
            store.entry.recovery_reason = Some(RecoveryReason::NameConflict);
            store.save()?;
            return Err(format!(
                "Update candidate name conflict. {} remains. Resolve it in Docker Desktop and choose Finish the update, or forget the environment.",
                retained.join(", ")
            ));
        }
        if old.lost_candidate() {
            store.entry.recovery = false;
            store.entry.recovery_reason = None;
            store.save()?;
        }
    }
    let original = engine.existing(&old)?;
    if journal.was_running && original == State::Stopped {
        // Distinguish an interrupted restart from an unconfirmed stop,
        // even when we had not received a candidate receipt yet.
        store.entry.update.as_mut().unwrap().phase = Phase::RollingBack;
        store.save()?;
        sidecar::start(engine, store, &old)?;
    } else if original == State::Stopped {
        sidecar::stop(engine, store)?;
    }
    // An earlier attempt may have restored the guest before it persisted
    // the proxy receipt. Never detach the journal from a candidate image.
    if store.entry.sidecar.as_ref().and_then(|s| s.process.as_ref()).is_some_and(|p| p.image != old.image_id) {
        sidecar::stop(engine, store)?;
        if original == State::Running {
            sidecar::start(engine, store, &old)?;
        }
    }
    fault("after-rollback-start")?;
    store.entry.update = None;
    if let Err(why) = store.save() {
        store.entry = old;
        return Err(why);
    }
    Ok(store.entry.record.clone())
}

/// Luna's names for an image an update replaced, where nothing can still need
/// it, or none where the image is gone; Err says what may need it, or what
/// could not be told. Docker alone would not do: it refuses to remove an image
/// a container uses, but knows nothing of an environment whose container is
/// gone or not made yet, and its image stores differ in what they refuse.
fn replaced_image(engine: &Engine<'_>, root: &Path, old: &ReplacedImage, removed: &[Removed]) -> Result<Vec<String>, String> {
    let (id, digest) = (&old.id, &old.digest);
    // This Luna's own, on every engine: another context can be another way to
    // this same one. A proxy is of its environment's image or its update's
    // (store.rs `Sidecar::valid`).
    let entries = Store::snapshot(root)?;
    let names = |e: &Entry| {
        e.image_id == *id || e.record.image_digest == *digest || e.update.as_ref().is_some_and(|j| j.image_id == *id || j.digest == *digest)
    };
    if let Some(e) = entries.iter().find(|e| names(e)) {
        return Err(format!("{} uses it", e.record.name.as_str()));
    }
    // Every container there, stopped ones and other people's too.
    let ids = lines(engine.run(&["container", "ls", "--all", "--quiet", "--no-trunc"])?)?;
    if ids.iter().any(|id| !hex(id, 64)) {
        return Err("unexpected container list from Docker".into());
    }
    let mut housed = BTreeSet::new();
    const DETAILS: &str = "[{{json .Image}},{{json .Config.Image}},{{json .Config.Labels}}]";
    for some in ids.chunks(100) {
        let mut args = vec!["container", "inspect", "--format", DETAILS];
        args.extend(some.iter().map(String::as_str));
        let found = lines(engine.run(&args)?)?;
        if found.len() != some.len() {
            return Err("unexpected container details from Docker".into());
        }
        for line in found {
            let (image, reference, labels): (String, String, Value) = parse(line.as_bytes())?;
            if image == *id || reference == *id || reference.contains(digest.as_str()) {
                return Err("a container uses it".into());
            }
            let Some(owner) = labels[OWNER].as_str() else { continue };
            housed.insert(owner.to_owned());
        }
    }
    // Another Luna on this engine, a test build or one with a data folder of
    // its own, has environments this one's list lacks. One with a container was
    // answered for above; one with volumes alone may be made of any image,
    // unless it was removed or forgotten here, which nothing starts again.
    let ours = |owner: &String| entries.iter().any(|e| e.record.id.as_str() == owner) || removed.iter().any(|e| e.id == *owner);
    if let Some(owner) = volume_owners(engine)?.iter().find(|owner| !housed.contains(*owner) && !ours(owner)) {
        return Err(format!(
            "volumes labeled {OWNER}={owner} have no container to tell by: they are another Luna's, or were left by a Forget \
             before Luna kept note of those, and hold it until they are removed"
        ));
    }
    let info = match engine.inspect("image", id) {
        Err(why) if why.to_ascii_lowercase().contains("no such image") => return Ok(Vec::new()),
        info => info?,
    };
    if info["Id"] != *id {
        return Err("unexpected image details from Docker".into());
    }
    let named = info["RepoDigests"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let named: Vec<_> = named.filter(|name| pulled_reference(digest, name)).map(str::to_owned).collect();
    if named.is_empty() {
        return Err("it does not carry the name Luna pulled it by".into());
    }
    Ok(named)
}

/// The environments, anyone's, that have a volume on the engine.
fn volume_owners(engine: &Engine<'_>) -> Result<BTreeSet<String>, String> {
    let format = format!("{{{{.Label \"{OWNER}\"}}}}");
    Ok(lines(engine.run(&["volume", "ls", "--filter", &format!("label={OWNER}"), "--format", &format])?)?.into_iter().collect())
}

fn lines(output: Vec<u8>) -> Result<Vec<String>, String> {
    let text = String::from_utf8(output).map_err(|e| e.to_string())?;
    Ok(text.lines().map(str::trim_end).filter(|line| !line.is_empty()).map(str::to_owned).collect())
}

fn finish(engine: &Engine<'_>, store: &mut Target) -> Result<EnvironmentRecord, String> {
    let old = store.entry.clone();
    let journal = old.update.as_ref().ok_or("There is no verified update")?;
    let mut next = candidate(&old, journal);
    let next_id = next.record.container_id.clone().ok_or("Missing replacement container receipt")?;
    let old_id = old.record.container_id.as_deref().ok_or("Missing original container receipt")?;
    let retained = engine.has_container(old_id)?;
    let canonical = engine.container_named(&old.record.volume)?;
    let renamed = journal.phase == Phase::Renaming && !retained && canonical.as_deref() == Some(&next_id);
    if canonical.as_deref().is_some_and(|id| !(renamed || retained && id == old_id)) {
        return Err("The canonical environment container name is occupied. No replacement was renamed.".into());
    }
    if renamed {
        next.slot = None;
    }
    if retained {
        stopped(engine, &old)?;
    }
    let state = engine.existing(&next)?;
    if state == State::Stopped {
        sidecar::start(engine, store, &next)?;
        verify_core_file(engine, &next)?;
        let welcome = engine.welcome_mode(&next, true)?;
        if !valid_candidate(&next, &welcome) {
            return Err("The restarted replacement did not match this environment and Luna build.".into());
        }
    }
    verify_core_file(engine, &next)?;
    readback(engine, &next)?;
    if retained {
        stopped(engine, &old)?;
        engine.run(&["container", "rm", old_id])?;
    }
    fault("after-remove")?;
    if !renamed {
        store.entry.update.as_mut().unwrap().phase = Phase::Renaming;
        store.save()?;
        if engine.container_named(&old.record.volume)?.is_some() {
            return Err("The canonical environment container name is occupied. No replacement was renamed.".into());
        }
        engine.existing(&next)?;
        engine.run(&["container", "rename", &next_id, &old.record.volume])?;
        fault("after-rename")?;
        next.slot = None;
    }
    engine.existing(&next)?;
    next.sidecar.clone_from(&store.entry.sidecar);
    let record = next.record.clone();
    let previous = std::mem::replace(&mut store.entry, next);
    if let Err(why) = store.save() {
        store.entry = previous;
        return Err(why);
    }
    Ok(record)
}

pub(super) fn verify_core_file(engine: &Engine<'_>, entry: &Entry) -> Result<(), String> {
    engine.existing(entry)?;
    verify_hash(engine, entry)
}

pub(super) fn verify_hash(engine: &Engine<'_>, entry: &Entry) -> Result<(), String> {
    let (id, exe) = relay_target(entry)?;
    let out = engine.run(&["exec", "-u", "agent", id, "/usr/bin/sha256sum", "--", &exe])?;
    if out != format!("{}  {exe}\n", entry.core_hash).as_bytes() {
        return Err("The guest executable differs from Luna's recorded artifact.".into());
    }
    Ok(())
}

pub(super) fn stop_old(engine: &Engine<'_>, entry: &Entry) -> Result<(), String> {
    stop_after(engine, entry, || artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?.bytes_for_copy(), || Ok(()))
}

// A pre-seed inspector treats stale discovery as a live-work veto even
// under both locks. Stage the verified current inspector side by side.
// Keep the registered executable intact until replacement commits.
fn recovery_inspector(engine: &Engine<'_>, entry: &Entry, bytes: Vec<u8>) -> Result<String, String> {
    if !engine.installer_supported(&entry.image_id)? {
        return Err(logic::RECREATE.into());
    }
    let mut inspector = entry.clone();
    inspector.named_core = true;
    inspector.core_hash = format!("{:x}", Sha256::digest(&bytes));
    let (id, exe) = relay_target(&inspector)?;
    engine.existing(entry)?;
    engine.call(
        &["exec", "-i", "-u", "agent", id, "/usr/local/bin/install-core.sh", &inspector.core_hash, "--named"],
        Input::Copy(bytes),
        TRANSFER,
    )?;
    verify_core_file(engine, &inspector)?;
    Ok(exe)
}

fn stop_after(
    engine: &Engine<'_>,
    entry: &Entry,
    inspector: impl FnOnce() -> Result<Vec<u8>, String>,
    checkpoint: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let (id, exe) = relay_target(entry)?;
    engine.existing(entry)?;
    let state = entry.control.then(|| engine.core_state(entry)).transpose()?;
    let admitted = if !entry.control {
        // Only receipts predating guest control can use the old guest's
        // fixed stop verb. Never downgrade a failed control exchange.
        checkpoint()?;
        engine.call(&["exec", "-u", "agent", id, &exe, "relay-maintenance"], Input::None, Duration::from_secs(30)).map(drop)
    } else if state == Some(GuestState::Live) {
        let command = engine.control_command(entry)?;
        let sealed = control::Link::connect(entry.record.id.clone(), command, None)?.seal_for_stop()?;
        checkpoint()?;
        sealed.stop()
    } else {
        // The first inspection cannot authorize a stop. The second holds
        // both locks through namespace exit and checks processes again.
        let (inspector, mode) = if state == Some(GuestState::Lost) && (!entry.layout3() || seed_supported(entry).is_err()) {
            let staged = recovery_inspector(engine, entry, inspector()?)?;
            // Refresh reuses the staged executable in the replacement.
            // Stop and Remove need it only until the namespace exits.
            let mode = if !entry.layout3() {
                "--stop-legacy-temporary"
            } else if entry.update.is_none() && staged != exe {
                "--stop-temporary"
            } else {
                "--stop"
            };
            (staged, mode)
        } else {
            (exe, "--stop")
        };
        checkpoint()?;
        engine.call(&["exec", "-u", "agent", id, &inspector, "inspect", mode], Input::None, Duration::from_secs(12)).map(drop)
    };
    // The verified guest init can close docker exec's connection before it
    // writes an answer. Its observed exit is authoritative, not CLI EOF.
    if stops(engine, entry, || admitted.as_ref().is_err_and(|e| control::maintenance_refused(e)))? {
        return Ok(());
    }
    admitted.and(Err("The idle environment did not stop.".into()))
}

/// Whether the environment's own container stops within the time a stop that
/// its guest took needs, or before `refused` says that it took none.
fn stops(engine: &Engine<'_>, entry: &Entry, refused: impl Fn() -> bool) -> Result<bool, String> {
    let until = std::time::Instant::now() + Duration::from_secs(if cfg!(test) { 1 } else { 8 });
    loop {
        if engine.existing(entry)? == State::Stopped {
            return Ok(true);
        }
        if refused() || std::time::Instant::now() >= until {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn probe_processes_only(engine: &Engine<'_>, entry: &Entry) -> Result<(), String> {
    let (id, exe) = relay_target(entry)?;
    let output = engine.run(&["top", id, "-eo", "pid,args"])?;
    let output = std::str::from_utf8(&output).map_err(|e| e.to_string())?;
    let mut lines = output.lines().map(str::trim);
    if !lines.next().is_some_and(|header| header.split_ascii_whitespace().eq(["PID", "COMMAND"])) {
        return Err("Cannot inspect the unpublished replacement's processes".into());
    }
    let relay = format!("{exe} relay-check");
    let probe = format!("{exe} --core --environment-probe --data-dir {data} --log {data}/luna.log", data = entry.data());
    let mut anchor = false;
    for line in lines {
        let (_, command) = line
            .split_once(char::is_whitespace)
            .filter(|(pid, _)| pid.parse::<u32>().is_ok_and(|pid| pid != 0))
            .ok_or("Cannot verify a process in the unpublished replacement")?;
        match command.trim_start() {
            "/usr/bin/tini -- /usr/local/bin/entrypoint.sh" => {}
            "/usr/bin/sleep infinity" => anchor = true,
            line if line == relay || line == probe => {}
            _ => return Err("The unpublished replacement has an unverified process. It was not stopped.".into()),
        }
    }
    if !anchor {
        return Err("Cannot verify the unpublished replacement's entrypoint".into());
    }
    Ok(())
}

pub(super) fn stopped(engine: &Engine<'_>, entry: &Entry) -> Result<(), String> {
    if engine.existing(entry)? != State::Stopped {
        return Err("A container that should be stopped is still running. No resources were removed.".into());
    }
    Ok(())
}

pub(super) fn fault(_point: &str) -> Result<(), String> {
    #[cfg(test)]
    tests::crash_at_checkpoint(_point);
    #[cfg(luna_test)]
    {
        let path = crate::paths::data_dir().join("environment-test");
        let fault = crate::held::Dir::open_itself(&path).and_then(|d| d.open_file("update-fault.txt")).ok().flatten();
        if let Some(file) = fault {
            use std::io::Read;
            let mut s = String::new();
            if file.take(64).read_to_string(&mut s).is_ok() && s.trim() == _point {
                return Err(format!("Interrupted at the {_point} checkpoint"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "update_tests.rs"]
pub(super) mod tests;
