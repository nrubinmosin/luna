//! Explicit host maintenance. Only a locked creation receipt can supply a Docker target.
use super::*;
use crate::environments::{
    store::{Removal, RemovalPhase},
    update::{self as logic, Progress},
};
use crate::native::state_file;
use serde::Deserialize;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, serde::Serialize)]
pub(crate) enum Action {
    Start,
    Stop,
    Remove,
    Forget,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Request {
    pub id: EnvironmentId,
    pub expected_revision: u64,
    pub fingerprint: String,
    #[serde(default)]
    pub discard_library: bool,
    pub confirmed_volume: Option<String>,
}

pub(in crate::environments) fn fingerprint(e: &Entry) -> String {
    let bytes = serde_json::to_vec(e).expect("registry entries contain only JSON values");
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn status(engine: &mut Option<Engine<'_>>, e: &Entry, checking: bool) -> (&'static str, bool) {
    // Only a successful Desktop probe supplies an ID. A backend switch can
    // strand even a journaled operation, which belongs to the original engine.
    if checking && engine.as_ref().is_some_and(|probe| probe.id != e.record.engine_id) {
        return ("Different Docker engine", false);
    }
    if !e.layout3() {
        if !checking {
            return ("Older environment layout", false);
        }
        let Some(probe) = engine else { return ("Engine unavailable", false) };
        if e.update.is_some() || e.source().is_some() || e.missing_receipt() {
            return ("Legacy recovery", true);
        }
        if e.recovery {
            return ("Legacy recovery", false);
        }
        return match preflight(probe, e) {
            Ok(Some(State::Running)) if e.ready && e.maintenance == logic::MAINTENANCE_VERSION => ("Running", true),
            Ok(Some(State::Running)) if e.ready => ("Legacy recovery", false),
            Ok(_) => ("Older environment layout", true),
            Err(_) => ("Legacy recovery", false),
        };
    }
    if e.recovery || e.update.is_some() {
        return ("Needs recovery", false);
    }
    if !checking {
        return ("Checking", false);
    }
    let Some(probe) = engine else { return ("Engine unavailable", false) };
    let result = preflight(probe, e);
    match result {
        Ok(_) if e.removal.is_some() => ("Needs recovery", true),
        Ok(Some(State::Running)) if !e.ready => ("Needs recovery", true),
        Ok(Some(State::Running)) => ("Running", e.ready && e.maintenance == logic::MAINTENANCE_VERSION),
        Ok(Some(State::Stopped)) => ("Stopped", true),
        Ok(_) => ("Needs recovery", true),
        Err(_) if probe.check_current().is_err() => {
            *engine = None;
            ("Engine unavailable", false)
        }
        Err(_) => ("Needs recovery", false),
    }
}

pub(in crate::environments) fn run(
    target: Target,
    action: Action,
    request: &Request,
    progress: &dyn Fn(Progress),
) -> Result<Option<String>, String> {
    apply(target, || Driver::without_registry().map(|d| d.docker), action, request, progress)
}

pub(super) fn apply<D: std::borrow::Borrow<Docker>>(
    mut store: Target,
    docker: impl FnOnce() -> Result<D, String>,
    action: Action,
    request: &Request,
    progress: &dyn Fn(Progress),
) -> Result<Option<String>, String> {
    let mut retained = Vec::new();
    let e = &store.entry;
    let destructive = matches!(action, Action::Remove | Action::Forget);
    if request.discard_library && action != Action::Remove
        || request.fingerprint != fingerprint(e)
        || request.confirmed_volume.as_ref() != destructive.then_some(&e.record.volume)
    {
        return Err("The environment or confirmation changed. Check Settings again.".into());
    }
    if e.archive() && Store::snapshot(&store.root)?.iter().any(|other| other.source().is_some_and(|(id, _)| id == &e.record.id)) {
        return Err("Remove the incomplete replacement before removing its source volume.".into());
    }
    if action == Action::Start {
        e.require_current()?;
    }
    let legacy = e.require_current().is_err();
    if action == Action::Remove && (e.source().is_some() || e.lost_candidate() || (legacy && (e.update.is_some() || e.missing_receipt()))) {
        let docker = docker()?;
        let engine = Engine::new(docker.borrow())?;
        engine.check_entry(e)?;
        progress(Progress::CheckingActivity);
        // An unpublished copy cannot have admitted work. A lost
        // replacement receipt can still have a ready original.
        if e.ready && !request.discard_library {
            if e.update.is_some() && legacy {
                if e.record.container_id.as_deref().map(|id| engine.has_container(id)).transpose()?.unwrap_or(false) {
                    stop(&engine, e)?;
                }
                preserve_library(&engine, e, || artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?.bytes_for_copy())?;
            } else {
                prepare_removal(&engine, e, false)?;
            }
        }
        forget(&engine, &mut store, progress, &mut retained)?;
    } else if action == Action::Forget {
        // Only a missing receipt before the first volume checkpoint
        // allows offline Forget.
        if legacy {
            // A legacy receipt can be stranded after a failed migration or
            // verification. Forget only the registration in that case.
            let docker = docker()?;
            let engine = Engine::new(docker.borrow())?;
            if engine.id == e.record.engine_id && status(&mut Some(engine), e, true).0 != "Legacy recovery" {
                return Err("Remove the verified environment in Settings.".into());
            }
            retained.push(format!("Docker resources for {}", e.record.volume));
        } else if !e.missing_receipt() || e.volume_created.is_some() {
            let docker = docker()?;
            let engine = Engine::new(docker.borrow())?;
            if engine.id == e.record.engine_id {
                if !e.missing_receipt() {
                    return Err("Forget requires a missing ownership receipt or a different Docker engine.".into());
                }
                progress(Progress::CheckingActivity);
                forget(&engine, &mut store, progress, &mut retained)?;
            } else {
                retained.push(format!("resources on the other Docker engine, including any volume {}", e.record.volume));
            }
        } else {
            retained.push(format!("any volume named {}", e.record.volume));
        }
    } else {
        if e.update.is_some() {
            return Err("Use Recover to finish the pending update first.".into());
        }
        if e.recovery {
            return Err(RECOVERY.into());
        }
        if action == Action::Start && e.maintenance != logic::MAINTENANCE_VERSION {
            return Err("Remove this environment and create it again to enable Start and idle shutdown.".into());
        }
        let docker = docker()?;
        let engine = Engine::new(docker.borrow())?;
        engine.check_entry(e)?;
        match action {
            Action::Start => {
                seed_supported(e)?;
                progress(Progress::Starting);
                let entry = ready(e)?.clone();
                sidecar::start(&engine, &mut store, &entry)?;
                let e = &store.entry;
                return handshake(&engine, e).map(|()| None).map_err(|why| {
                    let state = match engine.existing(e) {
                        Ok(State::Running) => "running",
                        Ok(State::Stopped) => "stopped",
                        _ => "unknown",
                    };
                    format!("Container state: {state}. Guest handshake failed: {why}")
                });
            }
            Action::Stop => {
                progress(Progress::CheckingActivity);
                stop(&engine, ready(e)?)?;
                return sidecar::stop(&engine, &mut store).map(|()| None);
            }
            Action::Remove => {
                progress(Progress::CheckingActivity);
                remove(&engine, &mut store, request.discard_library, progress)?;
            }
            Action::Forget => unreachable!(),
        }
    }
    update::fault("before-registry-removal")?;
    // The window froze and flushed the writer. It waits for success or
    // confirmed absence before retiring it. Finish even if the window
    // exits, and leave the row retryable on I/O error.
    clear_workspace(&store.root, &request.id).map_err(|why| format!("The host chat list could not be deleted: {why}"))?;
    store.remove()?;
    Ok((!retained.is_empty()).then(|| {
        format!(
            "Environment forgotten. Luna left these Docker resources in place: {}. The data volume may contain sign-ins.",
            retained.join(", ")
        )
    }))
}

fn clear_workspace(root: &std::path::Path, id: &EnvironmentId) -> std::io::Result<()> {
    if let Some(window) = crate::held::Dir::open_itself(root)?.child_dir(state_file::DIR, false)? {
        window.remove_tree(&format!("environment-{}", id.as_str()), None)?;
    }
    Ok(())
}

#[test]
fn lifecycle_clears_only_the_guest_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let id = EnvironmentId::try_from("b".repeat(32)).unwrap();
    let window = dir.path().join(state_file::DIR);
    let guest = window.join(format!("environment-{}", id.as_str()));
    std::fs::create_dir_all(guest.join("window")).unwrap();
    std::fs::write(window.join("chats.json"), "native").unwrap();
    std::fs::write(guest.join("window/chats.json"), "guest").unwrap();
    clear_workspace(dir.path(), &id).unwrap();
    assert!(!guest.exists());
    assert!(window.join("chats.json").exists());
    clear_workspace(dir.path(), &id).unwrap();
}

fn handshake(engine: &Engine<'_>, e: &Entry) -> Result<(), String> {
    update::verify_core_file(engine, e)?;
    let welcome = engine.welcome(e)?;
    artifact::check_guest(&welcome)?;
    if !logic::guest_supports(&e.record.id, &welcome) {
        return Err("The guest identity or maintenance version does not match.".into());
    }
    Ok(())
}

fn stop(engine: &Engine<'_>, e: &Entry) -> Result<(), String> {
    if engine.existing(e)? == State::Running {
        if !e.ready || e.maintenance != logic::MAINTENANCE_VERSION {
            return Err("This running environment cannot attest that it is idle.".into());
        }
        update::verify_core_file(engine, e)?;
        update::stop_old(engine, e)?;
    }
    update::stopped(engine, e)
}

fn receipts(e: &Entry) -> [(bool, Option<&str>); 2] {
    [(true, if e.seed_removed { None } else { e.seed_id.as_deref() }), (false, e.record.container_id.as_deref())]
}

// A name may veto the operation, never supply a missing receipt.
fn present(engine: &Engine<'_>, e: &Entry, seed: bool, id: Option<&str>) -> Result<bool, String> {
    let named = engine.container_named(&container_name(e, seed))?;
    let found = match id {
        Some(id) if engine.has_container(id)? => Some(id),
        _ => None,
    };
    if named.as_deref() != found {
        return Err(RECOVERY.into());
    }
    Ok(found.is_some())
}

fn volume_present(engine: &Engine<'_>, e: &Entry) -> Result<bool, String> {
    let Some(v) = engine.volume(&e.record.volume)? else { return Ok(false) };
    if e.volume_created.as_ref().is_none_or(String::is_empty) {
        return Err(RECOVERY.into());
    }
    verify_volume(e, &v)?;
    Ok(true)
}

// A build change can strand a running, unpublished guest after seed
// removal. No session can attach before readiness. Never exec into it.
fn removal_state(engine: &Engine<'_>, e: &Entry, id: &str, seed: bool) -> Result<State, String> {
    if seed || e.ready || !e.seed_removed {
        return engine.pinned_volume(e, id, seed);
    }
    let c = engine.inspect("container", id)?;
    if c["Id"] != id || c["Name"] != format!("/{}", container_name(e, false)) || !owned(e, &c["Config"]["Labels"], "container") {
        return Err(RECOVERY.into());
    }
    container_state(&c)
}

fn preflight(engine: &Engine<'_>, e: &Entry) -> Result<Option<State>, String> {
    engine.check_entry(e)?;
    if e.volume_created.as_ref().is_some_and(String::is_empty) {
        return Err(RECOVERY.into());
    }
    let volume = volume_present(engine, e)?;
    let mut management = None;
    for (seed, id) in receipts(e) {
        if !present(engine, e, seed, id)? {
            continue;
        }
        if !volume || e.removal.as_ref().is_some_and(|j| j.phase == RemovalPhase::RemovingVolume) {
            return Err(RECOVERY.into());
        }
        let state = removal_state(engine, e, id.unwrap(), seed)?;
        if state == State::Running && (seed || !e.ready && !e.seed_removed || e.removal.is_some()) {
            return Err("An initializer or unfinished environment is running. Nothing was removed.".into());
        }
        if !seed {
            management = Some(state);
        }
    }
    Ok(management)
}

// A create can time out after Docker has reserved the name. This is
// cleanup authority only. Never record the ID or start a found guest.
pub(super) fn cleanup_unrecorded(engine: &Engine<'_>, e: &Entry, seed: bool, retained: &mut Vec<String>) -> Result<(), String> {
    let name = container_name(e, seed);
    let Some(id) = engine.container_named(&name)? else { return Ok(()) };
    let c = engine.inspect("container", &id)?;
    let role = if seed { "seed" } else { "container" };
    if c["Id"] == id
        && c["Name"] == format!("/{name}")
        && owned(e, &c["Config"]["Labels"], role)
        && container_state(&c) == Ok(State::Stopped)
    {
        engine.run(&["container", "rm", &id])?;
        if engine.has_container(&id)? {
            return Err(RECOVERY.into());
        }
    } else {
        retained.push(format!("container {name} ({id})"));
    }
    Ok(())
}

fn holders(engine: &Engine<'_>, name: &str, except: Option<&str>) -> Result<Vec<String>, String> {
    let out =
        engine.run(&["container", "ls", "--all", "--no-trunc", "--filter", &format!("volume={name}"), "--format", "{{.ID}} {{.Names}}"])?;
    let mut users = Vec::new();
    for row in std::str::from_utf8(&out).map_err(|_| RECOVERY)?.lines() {
        let (id, container) = row.split_once(' ').ok_or(RECOVERY)?;
        if !hex(id, 64) || container.is_empty() {
            return Err(RECOVERY.into());
        }
        if Some(id) != except {
            // Docker can include aliases. This is display text only.
            users.push(format!("{container:?} ({id})"));
        }
    }
    Ok(users)
}

// Docker has no conditional volume removal. A failed removal is
// retryable unless the engine confirms a container still pins the volume.
pub(super) fn forget_volume(engine: &Engine<'_>, name: &str, retained: &mut Vec<String>) -> Result<(), String> {
    if let Err(why) = engine.run(&["volume", "rm", name]) {
        let holders = holders(engine, name, None)?;
        if holders.is_empty() {
            return Err(why);
        }
        retained.push(format!("volume {name} in use by {}", holders.join(", ")));
    } else if engine.volume(name)?.is_some() {
        return Err(RECOVERY.into());
    }
    Ok(())
}

fn forget(engine: &Engine<'_>, store: &mut Target, progress: &dyn Fn(Progress), retained: &mut Vec<String>) -> Result<(), String> {
    let e = store.entry.clone();
    engine.check_entry(&e)?;
    match e.recovery_reason {
        _ if e.source().is_some() && e.record.container_id.is_none() => cleanup_unrecorded(engine, &e, e.seed_id.is_none(), retained)?,
        Some(RecoveryReason::MissingContainerReceipt) => cleanup_unrecorded(engine, &e, false, retained)?,
        Some(RecoveryReason::MissingSeedReceipt) => cleanup_unrecorded(engine, &e, true, retained)?,
        _ => (),
    }
    // The unpublished candidate can only have started as a probe.
    if let Some(j) = &e.update {
        if j.phase == logic::Phase::Creating && j.candidate.is_none() {
            let mut candidates = Vec::new();
            cleanup_unrecorded(engine, &update::candidate(&e, j), false, &mut candidates)?;
            if !e.layout3() && !candidates.is_empty() {
                return Err(format!("{} remains. Check Docker Desktop before removing this environment.", candidates.join(", ")));
            }
            retained.extend(candidates);
        }
        if let Some(id) = update::discard_candidate(engine, &e, j)? {
            retained.push(format!("unverified replacement container {id}"));
            retained.push(format!("volume {}", e.record.volume));
            return sidecar::forget(engine, store, retained);
        }
    }
    // An interrupted replacement may not have checkpointed its volume
    // yet. Exact name and labels authorize cleanup only, never reuse.
    let destination = || {
        if e.source().is_none() {
            return volume_present(engine, &e);
        }
        let Some(v) = engine.volume(&e.record.volume)? else { return Ok(false) };
        verify_volume(&e, &v).map(|_| true)
    };
    let verified = match destination() {
        Ok(present) => present,
        Err(why) if e.source().is_some() && (why == WRONG_VOLUME || why == REPLACED_VOLUME) => {
            retained.push(format!("volume {}", e.record.volume));
            false
        }
        Err(why) => return Err(why),
    };
    for (seed, id) in receipts(&e) {
        let Some(id) = id else { continue };
        if !engine.has_container(id)? {
            continue;
        }
        let inspect =
            || if e.source().is_some() && !verified { engine.container(&e, id, seed) } else { engine.pinned_volume(&e, id, seed) };
        if inspect()? == State::Running {
            if seed {
                return Err("The initializer is still running.".into());
            }
            stop(engine, &e)?;
        }
        progress(Progress::Removing);
        if inspect()? != State::Stopped {
            return Err(RECOVERY.into());
        }
        engine.run(&["container", "rm", id])?;
        if engine.has_container(id)? {
            return Err(RECOVERY.into());
        }
    }
    sidecar::forget(engine, store, retained)?;
    if verified && destination()? {
        forget_volume(engine, &e.record.volume, retained)?;
    }
    Ok(())
}

// No network, socket or writable volume. Older guests have no exporter.
// Stream the same verified release we would install into an empty tmpfs.
pub(super) fn preserve_library(engine: &Engine<'_>, e: &Entry, exporter: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<(), String> {
    if !e.ready || !volume_present(engine, e)? {
        return Ok(());
    }
    let (_, exe) = relay_target(e)?;
    let legacy = e.seed_version < 3;
    let bytes = if legacy { exporter()? } else { Vec::new() };
    let digest = if legacy { format!("{:x}", Sha256::digest(&bytes)) } else { e.core_hash.clone() };
    let data = e.data();
    let mount = format!("type=volume,source={},target={},volume-nocopy,readonly", e.record.volume, e.root());
    let tags = labels(e, "library");
    let mut args = vec![
        "run",
        "--rm",
        "--pull",
        "never",
        "--network",
        "none",
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        GUARD,
        "--runtime",
        "runc",
        "--user",
        "agent",
        "--label",
        &tags[0],
        "--label",
        &tags[1],
        "--label",
        &tags[2],
        "--mount",
        &mount,
        "-i",
    ];
    let run = if legacy {
        args.extend(["--tmpfs", "/export:rw,exec,nosuid,nodev,size=256m,mode=1777"]);
        r#"umask 077; cat >/export/luna; chmod 500 /export/luna; test "$(/usr/bin/sha256sum -- /export/luna)" = "$2  /export/luna" && exec /export/luna library-export "$1""#
    } else {
        r#"test "$(/usr/bin/sha256sum -- "$1")" = "$2  $1" && exec "$1" library-export"#
    };
    args.extend([
        "--entrypoint",
        "/usr/bin/timeout",
        &e.image_id,
        "25",
        "/bin/sh",
        "-ec",
        run,
        "library",
        if legacy { &data } else { &exe },
        &digest,
    ]);
    let bytes = engine.call(&args, Input::Library(bytes), Duration::from_secs(30))?;
    crate::library::exchange::removal(e.record.id.as_str(), e.record.name.as_str(), &bytes)
}

fn prepare_removal(engine: &Engine<'_>, e: &Entry, discard: bool) -> Result<(), String> {
    if preflight(engine, e)? == Some(State::Running) {
        if e.ready {
            stop(engine, e)?;
        } else {
            let id = e.record.container_id.as_deref().ok_or(RECOVERY)?;
            engine.run(&["container", "stop", "--time", "2", id])?;
            if removal_state(engine, e, id, false)? != State::Stopped {
                return Err("Container is still running.".into());
            }
        }
    }
    if !discard {
        preserve_library(engine, e, || artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?.bytes_for_copy()).map_err(
            |_| {
                "Cannot preserve all pending Library edits. The volume was kept. Repair the Library and retry or choose Discard in Remove."
                    .to_owned()
            },
        )?;
    }
    Ok(())
}

fn remove(engine: &Engine<'_>, store: &mut Target, discard: bool, progress: &dyn Fn(Progress)) -> Result<(), String> {
    sidecar::check_removal(engine, store)?;
    let mut e = store.entry.clone();
    prepare_removal(engine, &e, discard)?;
    progress(Progress::Removing);
    // An empty creation has no Docker resources to journal.
    if e.volume_created.is_none() {
        return Ok(());
    }
    if e.removal.is_none() {
        let phase = if e.seed_id.is_none() { RemovalPhase::RemovingVolume } else { RemovalPhase::RemovingContainers };
        e.removal = Some(Removal { extra: Default::default(), nonce: crate::secret::random_hex(16), phase });
        update::fault("before-removal-journal")?;
        checkpoint(store, &e)?;
    }
    if e.removal.as_ref().unwrap().phase == RemovalPhase::RemovingContainers {
        update::fault("removing-containers")?;
        for (seed, id) in receipts(&e) {
            let Some(id) = id else { continue };
            if engine.has_container(id)? {
                if removal_state(engine, &e, id, seed)? != State::Stopped {
                    return Err("Container is still running.".into());
                }
                engine.run(&["container", "rm", id])?;
                update::fault("removed-container")?;
                if engine.has_container(id)? {
                    return Err("Container removal was not confirmed.".into());
                }
            }
        }
        e.removal.as_mut().unwrap().phase = RemovalPhase::RemovingVolume;
        update::fault("before-volume-journal")?;
        checkpoint(store, &e)?;
    }
    update::fault("removing-volume")?;
    for (seed, id) in receipts(&e) {
        if present(engine, &e, seed, id)? {
            return Err(RECOVERY.into());
        }
    }
    sidecar::remove(engine, store)?;
    if volume_present(engine, &e)? {
        engine.run(&["volume", "rm", &e.record.volume])?;
        update::fault("removed-volume")?;
        if volume_present(engine, &e)? {
            return Err("Volume removal was not confirmed.".into());
        }
    }
    Ok(())
}
