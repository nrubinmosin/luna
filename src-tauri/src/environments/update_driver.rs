use super::*;
use crate::environments::update::{self as logic, Journal, Phase, Progress, Request};
use crate::ipc::GuestIdentity;

impl Driver {
    pub(crate) fn update_pending() -> Result<Vec<EnvironmentId>, String> {
        Ok(Store::snapshot(&crate::paths::data_dir())?.into_iter().filter(|e| e.update.is_some()).map(|e| e.record.id).collect())
    }

    pub(crate) fn update(&self, request: &Request, progress: impl Fn(Progress)) -> Result<EnvironmentRecord, String> {
        let snapshot = Store::snapshot(&self.root)?;
        let old = snapshot.iter().find(|e| e.record.id == request.id).ok_or("Unknown Docker environment")?;
        request.check(&old.record)?;
        let offer = if old.update.is_some() {
            None
        } else {
            progress(Progress::Downloading);
            Some(image::update_offer()?)
        };
        let bytes = || artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?.bytes_for_copy();
        self.update_with(request, offer.as_ref(), bytes, progress)
    }

    fn update_with(
        &self,
        request: &Request,
        offer: Option<&ImageDescriptor>,
        verified_bytes: impl FnOnce() -> Result<Vec<u8>, String>,
        progress: impl Fn(Progress),
    ) -> Result<EnvironmentRecord, String> {
        let _maintenance = Store::maintenance(&self.root, &request.id)?;
        let mut store = Store::open(&self.root)?;
        let i = store.entries.iter().position(|e| e.record.id == request.id).ok_or("Unknown Docker environment")?;
        let old = store.entries[i].clone();
        request.check(&old.record)?;
        let engine = Engine::new(&self.docker)?;
        engine.check_entry(&old)?;
        if old.update.is_some() {
            progress(Progress::Restoring);
            return reconcile(&engine, &mut store, i);
        }
        let image = offer.ok_or("No authenticated update is available. Check for an update again.")?;
        if image.digest != request.offered_digest {
            return Err("The authenticated offer changed. Check for an update again.".into());
        }
        ready(&store, &request.id)?;
        image::check_for_create(&store, image)?;
        let bytes = verified_bytes()?;
        let core_hash = format!("{:x}", Sha256::digest(&bytes));
        let core_refresh =
            image.digest == old.record.image_digest && image.image_version == old.record.image_version && core_hash != old.core_hash;
        if !(logic::advances(&old.record, image) || core_refresh) {
            return Err("There is no newer environment image or Linux executable to install.".into());
        }
        progress(Progress::Downloading);
        let image_id = engine.select_image(image)?;
        let state = engine.existing(&old)?;
        store.entries[i].update = Some(Journal {
            phase: Phase::Planned,
            was_running: state == State::Running,
            nonce: crate::secret::random_hex(16),
            image_id,
            digest: image.digest.clone(),
            version: image.image_version,
            core_hash,
            candidate: None,
        });
        store.save()?;
        match replace(&engine, &mut store, i, image, bytes, &progress) {
            Ok(record) => Ok(record),
            Err(error) if store.entries[i].update.as_ref().is_some_and(|j| j.phase == Phase::Verified) => {
                Err(format!("{error}. Use Recover in Settings to finish the verified update."))
            }
            Err(error) => {
                progress(Progress::Restoring);
                match reconcile(&engine, &mut store, i) {
                    Ok(_) => Err(error),
                    Err(restore) => Err(format!("{error}. Recovery is required: {restore}")),
                }
            }
        }
    }
}

fn candidate(old: &Entry, journal: &Journal) -> Entry {
    let mut next = old.clone();
    next.record.container_id = journal.candidate.clone();
    next.record.image_digest.clone_from(&journal.digest);
    next.record.image_version = journal.version;
    next.image_id.clone_from(&journal.image_id);
    next.named_core |= next.core_hash != journal.core_hash;
    next.core_hash.clone_from(&journal.core_hash);
    next.slot = Some(journal.nonce.clone());
    next.update = None;
    next
}

fn replace(
    engine: &Engine<'_>,
    store: &mut Store,
    i: usize,
    image: &ImageDescriptor,
    bytes: Vec<u8>,
    progress: &impl Fn(Progress),
) -> Result<EnvironmentRecord, String> {
    let old = store.entries[i].clone();
    let journal = old.update.as_ref().unwrap();
    progress(Progress::CheckingActivity);
    if engine.existing(&old)? == State::Running {
        verify_core_file(engine, &old)?;
        store.entries[i].update.as_mut().unwrap().phase = Phase::Stopping;
        store.save()?;
        if let Err(why) = stop_old(engine, &old) {
            if why.contains("luna relay: maintenance refused: ") {
                store.entries[i].update.as_mut().unwrap().phase = Phase::Planned;
                store.save()?;
            }
            return Err(why);
        }
    }
    fault("after-stop")?;
    progress(Progress::Replacing);
    let mut next = candidate(&old, journal);
    store.entries[i].update.as_mut().unwrap().phase = Phase::Creating;
    store.save()?;
    stopped(engine, &old)?;
    let receipt = engine.create_unclaimed(&next, image, false)?.ok_or(RECOVERY)?;
    next.record.container_id = Some(receipt.clone());
    let journal = store.entries[i].update.as_mut().unwrap();
    journal.candidate = Some(receipt);
    journal.phase = Phase::Probing;
    store.save()?;
    fault("after-create")?;
    stopped(engine, &old)?;
    engine.start(&next)?;
    if next.named_core && old.core_hash != next.core_hash {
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
    if !GuestIdentity::expected(next.record.id.clone().into()).accepts(&welcome) {
        return Err("The replacement relay did not match this environment and Luna build.".into());
    }
    fault("failed-handshake")?;
    // Read back the fixed account root and work directory, without importing
    // guest pathnames or filenames into the window.
    readback(engine, &next)?;
    store.entries[i].update.as_mut().unwrap().phase = Phase::Verified;
    store.save()?;
    finish(engine, store, i)
}

fn readback(engine: &Engine<'_>, next: &Entry) -> Result<(), String> {
    let (id, _) = relay_target(next)?;
    for path in [format!("{}/luna/accounts", next.record.root()), format!("{}/work", next.record.root())] {
        engine.existing(next)?;
        let stamp = engine.run(&["exec", "-u", "agent", id, "/usr/bin/stat", "--format=%F", "--", &path])?;
        if stamp != b"directory\n" {
            return Err("The replacement cannot read its own accounts and work directory.".into());
        }
    }
    Ok(())
}

fn reconcile(engine: &Engine<'_>, store: &mut Store, i: usize) -> Result<EnvironmentRecord, String> {
    let old = store.entries[i].clone();
    let journal = old.update.as_ref().ok_or("There is no environment update to recover")?;
    if journal.phase == Phase::Verified {
        return finish(engine, store, i);
    }
    let next = candidate(&old, journal);
    if journal.phase == Phase::Stopping && engine.existing(&old)? != State::Stopped {
        return Err(
            "The previous stop was not confirmed. Wait for the container to stop, or check its work before stopping it in Docker Desktop."
                .into(),
        );
    }
    if let Some(id) = &journal.candidate {
        stopped(engine, &old)?;
        if engine.has_container(id)? {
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
    } else if journal.phase == Phase::Creating && engine.container_named(&container_name(&next, false))?.is_some() {
        // Never reconstruct a lost receipt from an exact name or labels.
        return Err(RECOVERY.into());
    }
    engine.existing(&old)?;
    if journal.was_running {
        engine.start(&old)?;
    }
    store.entries[i].update = None;
    store.save()?;
    Ok(old.record)
}

fn finish(engine: &Engine<'_>, store: &mut Store, i: usize) -> Result<EnvironmentRecord, String> {
    let old = &store.entries[i];
    let journal = old.update.as_ref().ok_or("There is no verified update")?;
    let next = candidate(old, journal);
    let old_id = old.record.container_id.as_deref().ok_or("Missing original container receipt")?;
    let retained = engine.has_container(old_id)?;
    if retained {
        stopped(engine, old)?;
    }
    if engine.existing(&next)? == State::Stopped {
        engine.start(&next)?;
        verify_core_file(engine, &next)?;
        let welcome = engine.welcome_mode(&next, true)?;
        if !GuestIdentity::expected(next.record.id.clone().into()).accepts(&welcome) {
            return Err("The restarted replacement did not match this environment and Luna build.".into());
        }
        readback(engine, &next)?;
    }
    verify_core_file(engine, &next)?;
    readback(engine, &next)?;
    if retained {
        stopped(engine, old)?;
        engine.run(&["container", "rm", old_id])?;
    }
    fault("after-remove")?;
    let record = next.record.clone();
    let previous = std::mem::replace(&mut store.entries[i], next);
    if let Err(why) = store.save() {
        store.entries[i] = previous;
        return Err(why);
    }
    Ok(record)
}

fn verify_core_file(engine: &Engine<'_>, entry: &Entry) -> Result<(), String> {
    engine.existing(entry)?;
    let (id, exe) = relay_target(entry)?;
    let out = engine.run(&["exec", "-u", "agent", id, "/usr/bin/sha256sum", "--", &exe])?;
    if out != format!("{}  {exe}\n", entry.core_hash).as_bytes() {
        return Err("The guest executable differs from Luna's recorded artifact.".into());
    }
    Ok(())
}

fn stop_old(engine: &Engine<'_>, entry: &Entry) -> Result<(), String> {
    let (id, exe) = relay_target(entry)?;
    engine.existing(entry)?;
    let admitted = engine.call(&["exec", "-u", "agent", id, &exe, "relay-maintenance"], Input::None, Duration::from_secs(30));
    // The verified guest init can close docker exec's connection before it
    // writes an answer. Its observed exit is authoritative, not CLI EOF.
    let until = std::time::Instant::now() + Duration::from_secs(8);
    loop {
        if engine.existing(entry)? == State::Stopped {
            return Ok(());
        }
        if admitted.as_ref().is_err_and(|e| e.contains("luna relay: maintenance refused: ")) || std::time::Instant::now() >= until {
            return admitted.and(Err("The idle environment did not stop.".into()));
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
    let probe =
        format!("{exe} --core --environment-probe --data-dir {}/luna --log {}/luna/luna.log", entry.record.root(), entry.record.root());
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

fn stopped(engine: &Engine<'_>, entry: &Entry) -> Result<(), String> {
    if engine.existing(entry)? != State::Stopped {
        return Err("A container that should be stopped is still running. No resources were removed.".into());
    }
    Ok(())
}

fn fault(_point: &str) -> Result<(), String> {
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
mod tests;
