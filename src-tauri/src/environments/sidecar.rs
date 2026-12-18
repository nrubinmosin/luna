//! Sidecar resources live in the locked target receipt. Names can veto
//! use. For cleanup only, exact names and all three reserved labels
//! identify resources left between Docker creation and a receipt write.
use super::*;
use crate::environments::store::Process;
use serde_json::json;

const VOLUMES: [(&str, &str); 3] = [("bin", "/binvol"), ("state", "/private"), ("socket", "/shared")];
// Docker exec inherits GroupAdd even with an explicit UID:GID. Keep
// engine access in the primary GID so the work-owner exec drops it.
const USER: &str = "1001:0";
const EXE: &str = "/binvol/luna";
const TMP: &str = "uid=1001,gid=1000,mode=0700,noexec,nosuid,nodev,size=1m";
const INSTALL: &str = r#"umask 077
chown 0:0 /private /shared
chmod 700 /private
chmod 755 /shared
chown 1001:1000 /private /shared
printf '%s\n' "$2" > /private/config.new
chown 1001:1000 /private/config.new
mv -fT /private/config.new /private/config.json
cat > /binvol/luna.new
printf '%s  /binvol/luna.new\n' "$1" | sha256sum --strict -c - >/dev/null
chmod 555 /binvol/luna.new
mv -fT /binvol/luna.new /binvol/luna
sha256sum -- /binvol/luna"#;
const LAUNCH: &str = r#"printf '%s  /binvol/luna\n' "$1" | sha256sum --strict -c - >/dev/null
exec /binvol/luna --docker-proxy"#;

pub(super) fn name(e: &Entry, role: &str) -> String {
    if role == "source" {
        return e.record.name.volume();
    }
    if role == "work" {
        return if e.layout3() { e.record.name.projects() } else { e.record.name.versioned("work") };
    }
    format!("luna-env-{}-{role}{SUFFIX}", e.record.id.as_str())
}

pub(super) fn guest_mount(e: &Entry) -> String {
    format!("type=volume,source={},target=/run,readonly,volume-nocopy", name(e, "socket"))
}

fn config(e: &Entry) -> String {
    json!({"environment": e.record.id.as_str(), "environment_name":e.record.name.as_str(), "control_uid":1001,"gid":1000,
        "default_network":name(e,"bridge"),"socket_volume":name(e,"socket"),
        "guest_work":e.projects(),
        // Layout 1 still shares its work tree with Luna data. No subpath
        // inside that volume is a boundary, so refuse work binds.
        "work_as_owner":e.separate_projects(),"work_volume":e.separate_projects().then(||name(e,"work")),"private_volumes":[e.record.volume,name(e,"bin"),name(e,"state")]
    })
    .to_string()
}

fn volume(e: &Entry, role: &str, v: &Value) -> Result<String, String> {
    let n = name(e, role);
    if v["Name"] != n
        || v["Driver"] != "local"
        || v["Scope"] != "local"
        || !empty(&v["Options"])
        || !owned(e, &v["Labels"], role)
        || v["Mountpoint"] != format!("{VOLUME_PARENT}{n}/_data")
    {
        return Err(WRONG_VOLUME.into());
    }
    volume_stamp(v)
}

fn output(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map(str::trim).map_err(|_| RECOVERY.into())
}

fn created(bytes: &[u8]) -> Result<String, String> {
    let id = output(bytes)?;
    if !hex(id, 64) {
        return Err(RECOVERY.into());
    }
    Ok(id.into())
}

fn network(engine: &Engine<'_>, e: &Entry) -> Result<Option<String>, String> {
    find_network(engine, e, &format!("name=^{}$", name(e, "bridge")))
}

fn find_network(engine: &Engine<'_>, e: &Entry, filter: &str) -> Result<Option<String>, String> {
    let n = name(e, "bridge");
    let list = engine.run(&["network", "ls", "--no-trunc", "--filter", filter, "--format", "{{.ID}}"])?;
    if output(&list)?.is_empty() {
        return Ok(None);
    }
    let id = created(&list).map_err(|_| CONFLICT)?;
    let v = engine.inspect("network", &id)?;
    if v["Id"] != id || v["Name"] != n || v["Driver"] != "bridge" || v["Scope"] != "local" || !owned(e, &v["Labels"], "bridge") {
        return Err(CONFLICT.into());
    }
    Ok(Some(id))
}

const CONFLICT: &str = "The sidecar resource does not match the creation receipt.";

fn journal<T>(store: &mut Target, result: Result<T, String>) -> Result<T, String> {
    match result {
        Err(why) if matches!(why.as_str(), CONFLICT | WRONG_VOLUME | REPLACED_VOLUME) => {
            needs_recovery(store, RecoveryReason::MissingSidecarReceipt)
        }
        result => result,
    }
}

pub(super) fn work_mount(e: &Entry, dest: &str) -> String {
    format!("type=volume,source={},target={dest},volume-nocopy", name(e, "work"))
}

pub(super) fn verify_work(engine: &Engine<'_>, e: &Entry, removing: bool) -> Result<bool, String> {
    if !e.separate_projects() {
        return Ok(false);
    }
    verify_work_volume(e, engine.volume(&name(e, "work"))?, removing)
}

pub(super) fn verify_work_volume(e: &Entry, existing: Option<Value>, removing: bool) -> Result<bool, String> {
    let stamp = e.sidecar.as_ref().unwrap().work_created.as_ref();
    match existing {
        Some(v) => {
            let actual = volume(e, "work", &v)?;
            if stamp.map_or(removing, |expected| expected == &actual) {
                Ok(true)
            } else {
                Err(REPLACED_VOLUME.into())
            }
        }
        None if removing => Ok(false),
        _ => Err(REPLACED_VOLUME.into()),
    }
}

pub(super) fn provision_work(engine: &Engine<'_>, store: &mut Target) -> Result<(), String> {
    let e = &store.entry;
    if !e.separate_projects() {
        return Ok(());
    }
    if e.sidecar.as_ref().unwrap().work_created.is_some() {
        let result = verify_work(engine, e, false).map(|_| ());
        return journal(store, result);
    }
    let n = name(e, "work");
    engine.check_entry(e)?;
    if engine.volume(&n)?.is_some() {
        return needs_recovery(store, RecoveryReason::MissingSidecarReceipt);
    }
    let result = allocate_volume(engine, e, "work", &n);
    let stamp = journal(store, result)?;
    update::fault("before-work-receipt")?;
    store.entry.sidecar.as_mut().unwrap().work_created = Some(stamp);
    store.save()?;
    interrupt("after-work-volume")
}

fn allocate_volume(engine: &Engine<'_>, e: &Entry, role: &str, n: &str) -> Result<String, String> {
    let l = labels(e, role);
    let nonce = volume_nonce();
    let reply = engine.run(&[
        "volume", "create", "--driver", "local", "--label", &l[0], "--label", &l[1], "--label", &l[2], "--label", &l[3], "--label", &nonce,
        n,
    ]);
    let Some(v) = engine.volume(n)? else {
        return Err(reply.err().unwrap_or_else(|| RECOVERY.into()));
    };
    let stamp = volume(e, role, &v)?;
    if output(&reply?)? != n || !matches_nonce(&stamp, &nonce) {
        return Err(CONFLICT.into());
    }
    Ok(stamp)
}
pub(super) fn provision(engine: &Engine<'_>, store: &mut Target) -> Result<(), String> {
    let result = allocate(engine, store);
    journal(store, result)
}

fn allocate(engine: &Engine<'_>, store: &mut Target) -> Result<(), String> {
    if store.entry.sidecar.is_none() {
        return Ok(());
    }
    engine.check_entry(&store.entry)?;
    for (i, (role, _)) in VOLUMES.iter().enumerate() {
        let e = &store.entry;
        let n = name(e, role);
        let existing = engine.volume(&n)?;
        if let Some(stamp) = e.sidecar.as_ref().unwrap().volumes.get(i) {
            if volume(e, role, &existing.ok_or(WRONG_VOLUME)?)? != *stamp {
                return Err(REPLACED_VOLUME.into());
            }
            continue;
        }
        if let Some(v) = existing {
            volume(e, role, &v)?;
            return Err(CONFLICT.into());
        }
        let stamp = allocate_volume(engine, e, role, &n)?;
        interrupt(["before-bin-receipt", "before-state-receipt", "before-socket-receipt"][i])?;
        store.entry.sidecar.as_mut().unwrap().volumes.push(stamp);
        store.save()?;
    }
    let e = &store.entry;
    if e.sidecar.as_ref().unwrap().network.is_none() {
        if let Some(id) = network(engine, e)? {
            engine.run(&["network", "rm", &id])?;
        }
        let l = labels(e, "bridge");
        let reply = engine.run(&[
            "network",
            "create",
            "--driver",
            "bridge",
            "--label",
            &l[0],
            "--label",
            &l[1],
            "--label",
            &l[2],
            "--label",
            &l[3],
            &name(e, "bridge"),
        ]);
        let actual = network(engine, e)?;
        let id = created(&reply?)?;
        if actual.as_ref() != Some(&id) {
            return Err(CONFLICT.into());
        }
        interrupt("before-bridge-receipt")?;
        store.entry.sidecar.as_mut().unwrap().network = Some(id);
        store.save()?;
    }
    verify_resources(engine, &store.entry, false)
}

fn verify_resources(engine: &Engine<'_>, e: &Entry, removing: bool) -> Result<(), String> {
    let Some(s) = &e.sidecar else { return Ok(()) };
    engine.check_entry(e)?;
    for (i, (role, _)) in VOLUMES.iter().enumerate() {
        match engine.volume(&name(e, role))? {
            Some(v) => {
                let stamp = volume(e, role, &v)?;
                if !s.volumes.get(i).map_or(removing, |expected| expected == &stamp) {
                    return Err(REPLACED_VOLUME.into());
                }
            }
            None if removing => (),
            _ => return Err(REPLACED_VOLUME.into()),
        }
    }
    let actual = network(engine, e)?;
    if actual != s.network && !(removing && (actual.is_none() || s.network.is_none())) {
        return Err(CONFLICT.into());
    }
    Ok(())
}

pub(super) fn mounted(e: &Entry, c: &Value, role: &str, dest: &str, writable: bool) -> bool {
    let n = name(e, role);
    c["Mounts"].as_array().is_some_and(|ms| {
        ms.iter().any(|m| {
            m["Type"] == "volume"
                && m["Name"] == n
                && m["Driver"] == "local"
                && m["Source"] == format!("{VOLUME_PARENT}{n}/_data")
                && m["Destination"] == dest
                && m["RW"] == writable
        })
    }) && c["HostConfig"]["Mounts"].as_array().is_some_and(|ms| {
        ms.iter().any(|m| {
            m["Type"] == "volume"
                && m["Source"] == n
                && m["Target"] == dest
                && m["VolumeOptions"]["NoCopy"] == true
                && m["VolumeOptions"]["Subpath"].as_str().unwrap_or("").is_empty()
        })
    })
}

fn command(e: &Entry, p: &Process) -> Vec<String> {
    let mut args = vec!["-ec".into(), if p.installer { INSTALL } else { LAUNCH }.into(), "sh".into(), p.hash.clone()];
    if p.installer {
        args.push(config(e));
    }
    args
}

fn identity(e: &Entry, p: &Process, c: &Value) -> Result<(), String> {
    if c["Id"] != p.id
        || c["Name"] != format!("/{}", name(e, "proxy"))
        || !owned(e, &c["Config"]["Labels"], if p.installer { "install" } else { "proxy" })
    {
        return Err(CONFLICT.into());
    }
    Ok(())
}

fn verify(e: &Entry, p: &Process, c: &Value) -> Result<State, String> {
    identity(e, p, c)?;
    let host = &c["HostConfig"];
    let cfg = &c["Config"];
    let mounts = c["Mounts"].as_array().ok_or(RECOVERY)?;
    let specific = if p.installer {
        mounts.len() == 3 && cfg["User"] == "0:0" && empty(&host["GroupAdd"]) && initializer_caps(&host["CapAdd"]) && empty(&host["Tmpfs"])
    } else {
        mounts.len() == 4 + usize::from(e.separate_projects())
            && (!e.separate_projects() || mounted(e, c, "work", "/work", true))
            && cfg["User"] == USER
            && host["GroupAdd"] == json!(["1000"])
            && empty(&host["CapAdd"])
            && host["Tmpfs"] == json!({"/control":TMP})
            && mounts.iter().any(engine_mount)
    };
    if !specific
        || c["Image"] != p.image
        || cfg["Image"] != p.image
        || cfg["Entrypoint"] != json!(["/bin/sh"])
        || cfg["Cmd"] != json!(command(e, p))
        || cfg["OpenStdin"] != p.installer
        || cfg["Tty"] != false
        || !empty(&cfg["Volumes"])
        || !confined(host)
        || host["NetworkMode"] != "none"
        || host["ReadonlyRootfs"] != true
        || !VOLUMES.iter().all(|(role, dest)| mounted(e, c, role, dest, p.installer || *role != "bin"))
    {
        return Err("Docker sidecar image, mounts or confinement changed.".into());
    }
    sidecar_state(c)
}

fn sidecar_state(c: &Value) -> Result<State, String> {
    let state = &c["State"];
    let reason = if state["Paused"] == true {
        "paused"
    } else if state["Dead"] == true {
        "dead"
    } else if state["Restarting"] == true {
        "restarting"
    } else {
        match state["Status"].as_str() {
            Some(status @ ("paused" | "dead" | "restarting" | "removing")) => status,
            _ => return container_state(c),
        }
    };
    Err(format!("The Docker sidecar is {reason}. Check Docker Desktop and retry."))
}

fn present(engine: &Engine<'_>, e: &Entry) -> Result<Option<State>, String> {
    engine.check_entry(e)?;
    let named = engine.container_named(&name(e, "proxy"))?;
    let Some(p) = e.sidecar.as_ref().and_then(|s| s.process.as_ref()) else {
        return if named.is_some() { Err(RECOVERY.into()) } else { Ok(None) };
    };
    if !engine.has_container(&p.id)? && named.is_none() {
        return Ok(None);
    }
    if named.as_deref() != Some(&p.id) {
        return Err(RECOVERY.into());
    }
    verify(e, p, &engine.inspect("container", &p.id)?).map(Some)
}

fn cleanup_process(engine: &Engine<'_>, e: &Entry) -> Result<Option<(String, State)>, String> {
    engine.check_entry(e)?;
    let Some(s) = &e.sidecar else { return Ok(None) };
    let n = name(e, "proxy");
    let named = engine.container_named(&n)?;
    if let Some(p) = &s.process {
        if engine.has_container(&p.id)? {
            if named.as_deref() != Some(&p.id) {
                return Err(CONFLICT.into());
            }
            let c = engine.inspect("container", &p.id)?;
            identity(e, p, &c)?;
            return Ok(Some((p.id.clone(), sidecar_state(&c)?)));
        }
        // The name lookup can precede a concurrent removal. Only a
        // different occupant conflicts with the missing full ID.
        if named.is_some_and(|id| id != p.id) {
            return Err(CONFLICT.into());
        }
        return Ok(None);
    }
    let Some(id) = named else { return Ok(None) };
    let c = engine.inspect("container", &id)?;
    if c["Id"] != id || c["Name"] != format!("/{n}") || !["proxy", "install"].iter().any(|role| owned(e, &c["Config"]["Labels"], role)) {
        return Err(CONFLICT.into());
    }
    Ok(Some((id, sidecar_state(&c)?)))
}

fn drain(engine: &Engine<'_>, p: &Process) {
    // A dead proxy cannot reply. That must not prevent its replacement.
    if !hash_matches(engine, p).unwrap_or(false) {
        return;
    }
    let request = b"{\"version\":1,\"command\":{\"op\":\"drain\"}}\n".to_vec();
    let _ = engine.call(&["exec", "-i", "-u", USER, &p.id, EXE, "--docker-proxy-control"], Input::Copy(request), SHORT);
}

fn retire(engine: &Engine<'_>, store: &mut Target) -> Result<(), String> {
    let e = &store.entry;
    if let Some((id, state)) = cleanup_process(engine, e)? {
        if state == State::Running {
            // Stopping needs only identity. Never exec into a process
            // whose confinement or command has changed.
            let process = e.sidecar.as_ref().and_then(|s| s.process.as_ref());
            if let Some(p) = process.filter(|p| !p.installer && present(engine, e) == Ok(Some(State::Running))) {
                drain(engine, p);
            }
            engine.run(&["container", "stop", "--time", "2", &id])?;
            if cleanup_process(engine, e)? != Some((id.clone(), State::Stopped)) {
                return Err("The Docker sidecar did not stop. Check Docker Desktop and retry.".into());
            }
        }
        engine.run(&["container", "rm", &id])?;
        if engine.has_container(&id)? {
            return Err(RECOVERY.into());
        }
    }
    if store.entry.sidecar.as_mut().unwrap().process.take().is_some() {
        store.save()?;
    }
    Ok(())
}

fn create(engine: &Engine<'_>, store: &mut Target, e: &Entry, hash: &str, installer: bool) -> Result<String, String> {
    let n = name(e, "proxy");
    let l = labels(e, if installer { "install" } else { "proxy" });
    let mut p = Process { id: String::new(), installer, image: e.image_id.clone(), hash: hash.into() };
    let mounts = VOLUMES.map(|(role, dest)| {
        format!(
            "type=volume,source={},target={dest},volume-nocopy{}",
            name(e, role),
            if role == "bin" && !installer { ",readonly" } else { "" }
        )
    });
    let control = format!("/control:{TMP}");
    let socket = format!("type=bind,source={SOCKET},target={SOCKET}");
    let command = command(e, &p);
    let mut args = vec![
        "container",
        "create",
        "--name",
        &n,
        "--pull",
        "never",
        "--platform",
        super::super::PLATFORM,
        "--network",
        "none",
        "--ipc",
        "private",
        "--cgroupns",
        "private",
        "--runtime",
        "runc",
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        GUARD,
        "--entrypoint",
        "/bin/sh",
        "--label",
        &l[0],
        "--label",
        &l[1],
        "--label",
        &l[2],
        "--label",
        &l[3],
    ];
    let work = work_mount(e, "/work");
    if e.separate_projects() && !installer {
        args.extend(["--mount", &work]);
    }
    for mount in &mounts {
        args.extend(["--mount", mount]);
    }
    if installer {
        args.extend(["-i", "--user", "0:0", "--cap-add", "CHOWN", "--cap-add", "DAC_OVERRIDE"]);
    } else {
        args.extend(["--user", USER, "--group-add", "1000", "--mount", &socket, "--tmpfs", &control]);
    }
    args.push(&e.image_id);
    args.extend(command.iter().map(String::as_str));
    let id = match engine.run(&args).and_then(|bytes| created(&bytes)) {
        Ok(id) => id,
        Err(why) => {
            // A timed-out create may still have installed the name.
            retire(engine, store)?;
            return Err(why);
        }
    };
    interrupt(if installer { "before-installer-receipt" } else { "before-proxy-receipt" })?;
    p.id = id.clone();
    store.entry.sidecar.as_mut().unwrap().process = Some(p);
    store.save()?;
    let point = if installer { "after-proxy-installer" } else { "after-proxy-create" };
    interrupt(point)?;
    if e.image_id != store.entry.image_id {
        update::fault(point)?;
    }
    if present(engine, &store.entry)? != Some(State::Stopped) {
        return Err(RECOVERY.into());
    }
    verify_resources(engine, &store.entry, false)?;
    Ok(id)
}

fn available(sidecar: bool, exposed: impl FnOnce() -> bool) -> Result<(), String> {
    if sidecar && exposed() {
        return Err("Docker TCP port 2375 is reachable. Turn off Expose daemon on tcp://localhost:2375 in Docker Desktop before starting an environment.".into());
    }
    Ok(())
}

pub(super) fn preflight(sidecar: bool) -> Result<(), String> {
    available(sidecar, luna_docker_proxy::engine_exposed)
}

pub(super) fn start(engine: &Engine<'_>, store: &mut Target, e: &Entry) -> Result<(), String> {
    e.require_current()?;
    if e.sidecar.is_some() {
        let health = health(engine, &store.entry);
        if engine.existing(e)? == State::Stopped || health != Health::Ready {
            replace(engine, store, e, health, || preflight(true), asset)?;
        } else {
            preflight(true)?;
        }
    }
    engine.start(e)
}

pub(in crate::environments) fn recorded(e: &Entry) -> bool {
    e.sidecar.as_ref().is_some_and(|s| s.process.is_some())
}

pub(super) fn resume(engine: &Engine<'_>, store: &mut Target) -> Result<bool, String> {
    let e = &store.entry;
    if e.sidecar.is_none() {
        return Ok(false);
    }
    let health = health(engine, e);
    if health == Health::Ready {
        return Ok(false);
    }
    let entry = e.clone();
    replace(engine, store, &entry, health, || preflight(true), asset)?;
    Ok(true)
}

// Called only after native shutdown admission. Retire the sidecar, leaving
// guest containers and their work alone. A later attachment reinstalls it.
#[cfg(not(test))]
pub(in crate::environments) fn shutdown(root: &std::path::Path, e: &Entry) -> Result<(), String> {
    let mut store = Target::open(root, &e.record.id)?;
    if lifecycle::fingerprint(&store.entry) != lifecycle::fingerprint(e) {
        return Err(RECOVERY.into());
    }
    let driver = Driver::without_registry()?;
    stop(&Engine::new(&driver.docker)?, &mut store)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Health {
    Ready,
    Unavailable,
    Incompatible,
}

fn health(engine: &Engine<'_>, e: &Entry) -> Health {
    let Ok(p) = verified_listener(engine, e).or_else(|_| verified_listener(engine, e)) else {
        return Health::Unavailable;
    };
    if compatible(engine, p).is_err() {
        return Health::Incompatible;
    }
    if healthy(|| listener_ready(engine, e, p)) {
        Health::Ready
    } else {
        Health::Unavailable
    }
}

fn healthy(mut check: impl FnMut() -> Result<(), String>) -> bool {
    check().is_ok() || check().is_ok()
}

fn replace(
    engine: &Engine<'_>,
    store: &mut Target,
    e: &Entry,
    health: Health,
    preflight: impl FnOnce() -> Result<(), String>,
    bytes: impl FnOnce(&Engine<'_>) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    if health == Health::Incompatible {
        // A verified old listener must stop serving even if installation fails.
        stop(engine, store)?;
    }
    preflight()?;
    let checked =
        verify_resources(engine, e, false).and_then(|()| verify_work(engine, e, false)).and_then(|_| cleanup_process(engine, &store.entry));
    journal(store, checked)?;

    let result = bytes(engine).and_then(|bytes| install(engine, store, e, bytes));
    journal(store, result)
}

fn asset(_engine: &Engine<'_>) -> Result<Vec<u8>, String> {
    #[cfg(test)]
    if _engine.docker.is_scripted() {
        return Ok(b"core".to_vec());
    }
    artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?.bytes_for_copy()
}

fn install(engine: &Engine<'_>, store: &mut Target, e: &Entry, bytes: Vec<u8>) -> Result<(), String> {
    let hash = format!("{:x}", Sha256::digest(&bytes));
    retire(engine, store)?;
    let id = create(engine, store, e, &hash, true)?;
    let installed = engine.call(&["container", "start", "-ai", &id], Input::Copy(bytes), TRANSFER)?;
    if installed != format!("{hash}  {EXE}\n").as_bytes() {
        return Err("The sidecar executable hash did not match the verified Linux asset.".into());
    }
    let after = engine.inspect("container", &id)?;
    if after["State"]["ExitCode"] != 0
        || verify(e, store.entry.sidecar.as_ref().unwrap().process.as_ref().unwrap(), &after)? != State::Stopped
    {
        return Err("Sidecar installation failed.".into());
    }
    retire(engine, store)?;
    let id = create(engine, store, e, &hash, false)?;
    engine.run(&["container", "start", &id])?;

    let p = verified_listener(engine, &store.entry)?;
    let mut negotiated = compatible(engine, p);
    for _ in 0..3 {
        if negotiated.is_ok() {
            break;
        }
        // Startup reconciles receipts before accepting private connections.
        std::thread::sleep(Duration::from_secs(1));
        negotiated = compatible(engine, p);
    }
    if let Err(why) = negotiated {
        retire(engine, store)?;
        return Err(why);
    }
    listener_ready(engine, &store.entry, p)
}

fn hash_matches(engine: &Engine<'_>, p: &Process) -> Result<bool, String> {
    Ok(engine.run(&["exec", "-u", USER, &p.id, "/usr/bin/sha256sum", "--", EXE])? == format!("{}  {EXE}\n", p.hash).as_bytes())
}

fn verified_listener<'a>(engine: &Engine<'_>, e: &'a Entry) -> Result<&'a Process, String> {
    let p = e.sidecar.as_ref().and_then(|s| s.process.as_ref()).filter(|p| !p.installer).ok_or(RECOVERY)?;
    if present(engine, e)? != Some(State::Running) || !hash_matches(engine, p)? {
        return Err("The Docker proxy is unavailable. Stop and start the environment.".into());
    }
    Ok(p)
}

fn listener_ready(engine: &Engine<'_>, e: &Entry, p: &Process) -> Result<(), String> {
    // A restart clears the private tmpfs. Supply only our verified
    // full ID for the narrow work-owner operation inside this sidecar.
    if (e.separate_projects()
        && !engine
            .run(&[
                "exec",
                "-u",
                USER,
                &p.id,
                "/bin/sh",
                "-euc",
                r#"umask 077; printf '%s' "$1" > /control/self.new; mv -fT /control/self.new /control/self"#,
                "work-owner",
                &p.id,
            ])?
            .is_empty())
        || engine.run(&[
            "exec",
            "-u",
            USER,
            &p.id,
            "/usr/bin/curl",
            "-fsS",
            "--retry",
            "3",
            "--retry-delay",
            "1",
            "--retry-all-errors",
            "--noproxy",
            "*",
            "--max-time",
            "5",
            "--unix-socket",
            "/shared/docker.sock",
            "http://localhost/_ping",
        ])? != b"OK"
    {
        return Err("The Docker proxy is unavailable. Stop and start the environment.".into());
    }
    Ok(())
}

pub(super) fn stop(engine: &Engine<'_>, store: &mut Target) -> Result<(), String> {
    if store.entry.sidecar.is_none() {
        return Ok(());
    }
    let result = retire(engine, store);
    journal(store, result)
}

pub(super) fn check_removal(engine: &Engine<'_>, store: &mut Target) -> Result<(), String> {
    let result = verify_resources(engine, &store.entry, true)
        .and_then(|()| verify_work(engine, &store.entry, true))
        .and_then(|_| cleanup_process(engine, &store.entry).map(|_| ()));
    journal(store, result)
}

pub(super) fn remove(engine: &Engine<'_>, store: &mut Target) -> Result<(), String> {
    check_removal(engine, store)?;
    stop(engine, store)?;
    let result = remove_storage(engine, &store.entry, None);
    journal(store, result)
}

// A conflicting name is never a substitute for an ID, even on Forget.
pub(super) fn forget(engine: &Engine<'_>, store: &mut Target, retained: &mut Vec<String>) -> Result<(), String> {
    if store.entry.sidecar.is_none() {
        return Ok(());
    }
    match cleanup_process(engine, &store.entry) {
        Ok(None) => (),
        Ok(Some(_)) => retire(engine, store)?,
        Err(error) if error == CONFLICT => retained.push(format!("container {}", name(&store.entry, "proxy"))),
        Err(error) => return Err(error),
    }
    remove_storage(engine, &store.entry, Some(retained))
}

fn remove_storage(engine: &Engine<'_>, e: &Entry, mut retained: Option<&mut Vec<String>>) -> Result<(), String> {
    let Some(s) = &e.sidecar else { return Ok(()) };
    engine.check_entry(e)?;
    let forgetting = retained.is_some();
    let bridge = || match &s.network {
        Some(id) if forgetting => find_network(engine, e, &format!("id={id}")),
        _ => network(engine, e),
    };
    let found = match bridge() {
        Err(error) if forgetting && error == CONFLICT => {
            retained.as_deref_mut().unwrap().push(format!("network {}", name(e, "bridge")));
            None
        }
        other => other?,
    };
    if let Some(id) = found {
        if s.network.as_ref().is_some_and(|expected| expected != &id) {
            return Err(CONFLICT.into());
        }
        if let Err(why) = engine.run(&["network", "rm", &id]) {
            let Some(left) = retained.as_deref_mut() else { return Err(why) };
            let v = engine.inspect("network", &id)?;
            if v["Id"] != id || v["Containers"].as_object().is_none_or(|cs| cs.is_empty()) {
                return Err(why);
            }
            left.push(format!("network {} ({id}) with active endpoints", name(e, "bridge")));
        } else if bridge()?.is_some() {
            return Err(CONFLICT.into());
        }
    }
    for (role, stamp) in VOLUMES
        .iter()
        .enumerate()
        .map(|(i, (role, _))| (*role, s.volumes.get(i)))
        .chain(e.separate_projects().then_some(("work", s.work_created.as_ref())))
    {
        let n = name(e, role);
        if let Some(v) = engine.volume(&n)? {
            let verified = volume(e, role, &v);
            if let Some(left) = retained.as_deref_mut() {
                if !verified.is_ok_and(|actual| stamp.is_none_or(|expected| expected == &actual)) {
                    left.push(format!("volume {n}"));
                } else {
                    lifecycle::forget_volume(engine, &n, left)?;
                }
                continue;
            }
            let actual = verified?;
            if stamp.is_some_and(|expected| expected != &actual) {
                return Err(REPLACED_VOLUME.into());
            }
            engine.run(&["volume", "rm", &n])?;
            if engine.volume(&n)?.is_some() {
                return Err(CONFLICT.into());
            }
        }
    }
    Ok(())
}

pub(in crate::environments) fn control(e: &Entry) -> Result<Command, String> {
    e.require_current()?;
    ready(e)?;
    let driver = Driver::without_registry()?;
    let engine = Engine::new(&driver.docker)?;
    if engine.existing(e)? != State::Running {
        return Err(RECOVERY.into());
    }
    let health = health(&engine, e);
    if health != Health::Ready {
        // Adoption can repair a dead listener, never start a guest.
        let _work = crate::environments::coordinator::starting()?;
        let mut target = Target::open(&driver.root, &e.record.id)?;
        if lifecycle::fingerprint(&target.entry) != lifecycle::fingerprint(e) || engine.existing(e)? != State::Running {
            return Err(RECOVERY.into());
        }
        replace(&engine, &mut target, e, health, || preflight(true), asset)?;
        // A new receipt must get a fresh worker on the next scan.
        return Err("The sidecar was replaced.".into());
    }
    let p = e.sidecar.as_ref().unwrap().process.as_ref().unwrap();
    engine.check_current()?;
    driver.docker.command(&["exec", "-i", "-u", USER, &p.id, EXE, "--docker-proxy-control"])
}

type NetworkMembers = std::collections::BTreeMap<String, std::collections::BTreeSet<String>>;

pub(in crate::environments) fn inspect_join_networks(
    entry: &Entry,
    ids: &[String],
    join: Option<&luna_docker_proxy::net_join::Join>,
    preview: bool,
) -> Result<Vec<luna_docker_proxy::net_join::Network>, String> {
    use luna_docker_proxy::net_join::{eligible, valid_id, Network, LIMIT};
    let refused = "The This PC network could not be verified.";
    if ids.is_empty() || ids.len() > LIMIT || ids.iter().any(|id| !valid_id(id)) {
        return Err(refused.into());
    }
    let driver = Driver::without_registry()?;
    let engine = Engine::new(&driver.docker)?;
    engine.check_entry(entry)?;
    let mut args = vec!["network", "inspect", "--format", "{{json .}}"];
    args.extend(ids.iter().map(String::as_str));
    let bytes = engine.run(&args)?;
    let lines = std::str::from_utf8(&bytes).map_err(|_| refused)?.lines().collect::<Vec<_>>();
    if lines.len() != ids.len() {
        return Err(refused.into());
    }
    let mut remaining = 12;
    let mut networks = Vec::new();
    let mut memberships = Vec::new();
    let mut attached = NetworkMembers::new();
    for (line, id) in lines.into_iter().zip(ids) {
        let network: Value = serde_json::from_str(line).map_err(|_| refused)?;
        if network["Id"] != *id {
            return Err(refused.into());
        }
        let name = eligible(&network).ok_or(refused)?;
        if join.is_some() && !network["Containers"].is_null() {
            let members = network["Containers"].as_object().ok_or(refused)?;
            attached.insert(id.clone(), members.keys().cloned().collect());
        }
        let reported = network["Containers"].as_object().filter(|_| preview);
        let members =
            reported.into_iter().flat_map(|map| map.keys()).filter(|id| valid_id(id)).take(remaining).cloned().collect::<Vec<_>>();
        remaining -= members.len();
        memberships.push(members);
        networks.push(Network {
            id: id.clone(),
            name: name.into(),
            granted: false,
            members: Vec::new(),
            omitted: reported.map_or(0, |map| map.len()),
        });
    }
    if let Some(join) = join {
        check_join_dns(&engine, &networks, join, &attached)?;
    }
    let member_ids = memberships.iter().flatten().map(String::as_str).collect::<std::collections::BTreeSet<_>>();
    if !member_ids.is_empty() {
        let details = inspect_network_members(&engine, member_ids.into_iter().collect()).unwrap_or_default();
        for (network, members) in networks.iter_mut().zip(memberships) {
            network.members = members.iter().filter_map(|id| details.get(id)).cloned().collect();
            network.omitted -= network.members.len();
        }
    }
    Ok(networks)
}

fn check_join_dns(
    engine: &Engine<'_>,
    networks: &[luna_docker_proxy::net_join::Network],
    join: &luna_docker_proxy::net_join::Join,
    attached: &NetworkMembers,
) -> Result<(), String> {
    use luna_docker_proxy::net_join::{valid_id, DNS_CONFLICT};
    let refused = "The DNS names on the This PC network could not be verified.";
    // Include stopped containers and older name-keyed endpoints, which
    // can acquire their network DNS records on their next start.
    let filters = networks.iter().flat_map(|network| [&network.id, &network.name]).map(|key| format!("network={key}")).collect::<Vec<_>>();
    let mut args = vec!["container", "ls", "--all", "--no-trunc", "--format", "{{.ID}}"];
    for filter in &filters {
        args.extend(["--filter", filter]);
    }
    let listed = engine.run(&args)?;
    let mut candidates = attached
        .values()
        .flatten()
        .map(String::as_str)
        .chain(std::str::from_utf8(&listed).map_err(|_| refused)?.lines())
        .collect::<std::collections::BTreeSet<_>>();
    if let Some(container) = &join.container {
        candidates.remove(container.as_str());
    }
    if candidates.iter().any(|id| !valid_id(id)) {
        return Err(refused.into());
    }
    // Keep each invocation within Windows command-line limits.
    for batch in candidates.into_iter().collect::<Vec<_>>().chunks(128) {
        let mut args = vec![
            "container",
            "inspect",
            "--format",
            "{{json .Id}} {{json .Name}} {{json .Config.Hostname}} {{json .NetworkSettings.Networks}}",
        ];
        args.extend(batch.iter().copied());
        let inspected = engine.run(&args)?;
        let mut lines = std::str::from_utf8(&inspected).map_err(|_| refused)?.lines();
        for id in batch {
            let line = lines.next().ok_or(refused)?;
            if join_dns_conflict(join, networks, attached, id, line).ok_or(refused)? {
                return Err(DNS_CONFLICT.into());
            }
        }
        if lines.next().is_some() {
            return Err(refused.into());
        }
    }
    Ok(())
}

fn join_dns_conflict(
    join: &luna_docker_proxy::net_join::Join,
    networks: &[luna_docker_proxy::net_join::Network],
    attached: &NetworkMembers,
    id: &str,
    inspected: &str,
) -> Option<bool> {
    let mut values = serde_json::Deserializer::from_str(inspected).into_iter::<Value>();
    if values.next()?.ok()? != id {
        return None;
    }
    let name = values.next()?.ok()?;
    let hostname = values.next()?.ok()?;
    let endpoints = values.next()?.ok()?;
    let name = name.as_str()?;
    let hostname = hostname.as_str()?;
    for network in networks {
        let mut found = false;
        for (key, endpoint) in endpoints.as_object()? {
            let pinned = match endpoint.get("NetworkID") {
                None | Some(Value::Null) => None,
                Some(id) => Some(id.as_str()?).filter(|id| !id.is_empty()),
            };
            if !pinned.map_or(key == &network.name || key == &network.id, |id| id == network.id) {
                continue;
            }
            found = true;
            if !endpoint.is_object() {
                return None;
            }
            if [name, hostname].into_iter().any(|name| join.claims(&network.id, name)) {
                return Some(true);
            }
            for field in ["Aliases", "DNSNames"] {
                let values = &endpoint[field];
                if !values.is_null() {
                    for alias in values.as_array()? {
                        if join.claims(&network.id, alias.as_str()?) {
                            return Some(true);
                        }
                    }
                }
            }
        }
        if !found && attached.get(&network.id).is_some_and(|members| members.contains(id)) {
            return None;
        }
    }
    Some(false)
}

fn inspect_network_members(engine: &Engine<'_>, ids: Vec<&str>) -> Result<std::collections::BTreeMap<String, (String, String)>, String> {
    let refused = "The network members could not be verified.";
    let mut args = vec!["container", "inspect", "--format", "{{json .Id}} {{json .Name}} {{json .Config.Image}}"];
    args.extend(ids.iter().copied());
    let bytes = engine.run(&args)?;
    let lines = std::str::from_utf8(&bytes).map_err(|_| refused)?.lines().collect::<Vec<_>>();
    if lines.len() != ids.len() {
        return Err(refused.into());
    }
    let display =
        |s: &str| s.chars().take(120).map(|c| if c.is_ascii_alphanumeric() || "-_.:@/".contains(c) { c } else { '?' }).collect::<String>();
    lines
        .into_iter()
        .zip(ids)
        .map(|(line, id)| {
            let mut values = serde_json::Deserializer::from_str(line).into_iter::<String>();
            if values.next().and_then(Result::ok).as_deref() != Some(id) {
                return Err(refused.into());
            }
            let name = values.next().and_then(Result::ok).ok_or(refused)?;
            let image = values.next().and_then(Result::ok).ok_or(refused)?;
            Ok((id.into(), (display(name.trim_start_matches('/')), display(&image))))
        })
        .collect()
}

fn compatible(engine: &Engine<'_>, p: &Process) -> Result<(), String> {
    let request = b"{\"version\":1,\"command\":{\"op\":\"hello\"}}\n".to_vec();
    let output = engine.call(&["exec", "--interactive", "-u", USER, &p.id, EXE, "--docker-proxy-control"], Input::Copy(request), SHORT)?;
    let reply: Value = serde_json::from_slice(&output).map_err(|_| RECOVERY)?;
    if reply == json!({"version":1,"accepted":true,"protocol":luna_docker_proxy::host_bind::CONTROL_REVISION}) {
        Ok(())
    } else {
        Err("The Docker sidecar control protocol is incompatible.".into())
    }
}

#[cfg(windows)]
pub(in crate::environments) struct BindContainer {
    pub id: String,
    pub labels: Value,
    pub mounts: Value,
}

#[cfg(windows)]
pub(in crate::environments) fn bind_inventory(entry: &Entry) -> Result<Vec<BindContainer>, String> {
    use luna_docker_proxy::host_bind::WORKLOAD;
    let driver = Driver::without_registry()?;
    let engine = Engine::new(&driver.docker)?;
    if engine.id != entry.record.engine_id {
        return Err(RECOVERY.into());
    }
    let filter = format!("label={WORKLOAD}");
    let ids = engine.run(&["container", "ls", "--all", "--quiet", "--no-trunc", "--filter", &filter])?;
    let ids = std::str::from_utf8(&ids).map_err(|_| RECOVERY)?.split_whitespace().collect::<Vec<_>>();
    if ids.iter().any(|id| !hex(id, 64)) {
        return Err(RECOVERY.into());
    }
    let mut result = Vec::new();
    for batch in ids.chunks(32) {
        let mut args = vec!["container", "inspect", "--format", "{{json .Id}} {{json .Config.Labels}} {{json .Mounts}}"];
        args.extend_from_slice(batch);
        let inspected = engine.run(&args)?;
        let lines = std::str::from_utf8(&inspected).map_err(|_| RECOVERY)?.lines().collect::<Vec<_>>();
        if lines.len() != batch.len() {
            return Err(RECOVERY.into());
        }
        for (line, id) in lines.into_iter().zip(batch) {
            // Docker's JSON map can contain whitespace inside a label value.
            let mut values = serde_json::Deserializer::from_str(line).into_iter::<Value>();
            if values.next().and_then(Result::ok).as_ref().and_then(Value::as_str) != Some(*id) {
                return Err(RECOVERY.into());
            }
            let labels = values.next().and_then(Result::ok).ok_or(RECOVERY)?;
            let mounts = values.next().and_then(Result::ok).ok_or(RECOVERY)?;
            result.push(BindContainer { id: (*id).into(), labels, mounts });
        }
    }
    Ok(result)
}

#[cfg(test)]
#[path = "sidecar_tests.rs"]
pub(super) mod interruptions;

#[cfg(test)]
mod tests {
    #[test]
    fn net_join_dns_checks_peer_name_hostname_alias_and_dns_records_on_the_same_bridge() {
        use super::{join_dns_conflict, NetworkMembers};
        use luna_docker_proxy::net_join::{Join, Network};
        use serde_json::json;
        let id = "a".repeat(64);
        let peer = "b".repeat(64);
        let join = Join {
            container: None,
            name: "work-client".into(),
            hostname: "work-host".into(),
            aliases: std::collections::BTreeMap::from([(id.clone(), vec!["work-api".into()])]),
        };
        let networks = [Network { id: id.clone(), name: "pc-deps".into(), granted: true, members: vec![], omitted: 0 }];
        let attached = NetworkMembers::from([(id.clone(), std::collections::BTreeSet::from([peer.clone()]))]);
        let inspect = |member: &str, name: &str, hostname: &str, endpoints: Value| {
            join_dns_conflict(
                &join,
                &networks,
                &attached,
                &peer,
                &format!("{} {} {} {endpoints}", json!(member), json!(name), json!(hostname)),
            )
        };
        let on_bridge = json!({"pc-deps":{"NetworkID":id}});
        assert_eq!(inspect(&peer, "/WORK-CLIENT", "pc-host", on_bridge.clone()), Some(true));
        assert_eq!(inspect(&peer, "/pc-client", "work-HOST.", on_bridge.clone()), Some(true));
        assert_eq!(inspect(&peer, "/pc-client", "pc-host", json!({"pc-deps":{"Aliases":["WORK-API."]}})), Some(true));
        assert_eq!(inspect(&peer, "/pc-client", "pc-host", json!({"pc-deps":{"NetworkID":id,"DNSNames":["work-api"]}})), Some(true));
        assert_eq!(inspect(&peer, "/pc-client", "pc-host", json!({(&id):{"Aliases":["WORK-API."]}})), Some(true));
        assert_eq!(
            inspect(&peer, "/pc-client", "pc-host", json!({"pc-deps":{"NetworkID":id},"elsewhere":{"Aliases":["work-api"]}})),
            Some(false)
        );
        assert_eq!(inspect(&peer, "/pc-client", "pc-host", json!({"elsewhere":{"NetworkID":"other"}})), None);
        assert_eq!(inspect(&peer, "/pc-client", "pc-host", Value::Null), None);
        assert_eq!(inspect(&id, "/pc-client", "pc-host", on_bridge), None);
    }
    use super::*;
    use crate::environments::{
        driver::tests::{container_fixture, entry},
        store::Sidecar,
    };

    #[test]
    fn exposure_refuses_even_an_otherwise_valid_start() {
        assert!(available(false, || panic!("legacy should not probe")).is_ok());
        assert!(available(true, || false).is_ok());
        assert!(available(true, || true).unwrap_err().contains("2375"));
    }

    pub(super) fn sample() -> Entry {
        let mut e = entry("work");
        e.volume_created = Some("created".into());
        e.seed_id = Some("a".repeat(64));
        e.seeded = true;
        e.sidecar = Some(Sidecar {
            version: 1,
            work_created: None,
            volumes: vec!["stamp".into(); 3],
            network: Some("f".repeat(64)),
            process: None,
        });
        e
    }

    #[test]
    fn layout_is_explicit_and_untrusted_receipts_cannot_resume() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut store = Store::open(root).unwrap();
        let mut e = sample();
        e.record.container_id = Some("d".repeat(64));
        store.entries.push(e.clone());
        store.save().unwrap();
        assert_eq!(Store::snapshot(root).unwrap()[0].sidecar.as_ref().unwrap().version, 1);
        let mut side = e.sidecar.clone().unwrap();
        side.process = Some(Process { image: e.image_id.clone(), id: "e".repeat(64), hash: e.core_hash.clone(), installer: true });
        store.entries[0].sidecar = Some(side.clone());
        store.save().unwrap();
        assert!(Store::snapshot(root).unwrap()[0].sidecar.as_ref().unwrap().process.as_ref().unwrap().installer);
        for bad in [
            Sidecar { version: 2, ..side.clone() },
            Sidecar { volumes: vec![], ..side.clone() },
            Sidecar { network: Some("named".into()), ..side.clone() },
            Sidecar { process: Some(Process { id: "d".repeat(64), ..side.process.clone().unwrap() }), ..side.clone() },
        ] {
            store.entries[0].sidecar = Some(bad);
            store.save().unwrap();
            assert!(Store::snapshot(root).is_err());
        }
        store.entries[0].sidecar = None;
        store.save().unwrap();
        assert!(Store::snapshot(root).unwrap()[0].sidecar.is_none());
    }

    #[test]
    fn provision_cannot_adopt_an_existing_volume_without_a_creation_stamp() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = sample();
        e.sidecar = Some(Sidecar { version: 1, work_created: None, volumes: vec![], network: None, process: None });
        let n = name(&e, "bin");
        let info = super::super::tests::engine_fixture(&e.record.engine_id);
        let docker = Docker::scripted(move |args| match args {
            ["info", ..] => Ok(info.to_string().into_bytes()),
            ["volume", "ls", ..] => Ok(n.as_bytes().to_vec()),
            ["volume", "inspect", ..] => Ok(b"{}".to_vec()),
            _ => panic!("unexpected side effect {args:?}"),
        });
        let engine = Engine::new(&docker).unwrap();
        let mut target = Target::insert(dir.path(), e).unwrap();
        assert_eq!(provision(&engine, &mut target), Err(RECOVERY.into()));
        assert!(Store::snapshot(dir.path()).unwrap()[0].missing_receipt());
    }

    #[test]
    fn guest_never_falls_back_to_group_zero_or_the_engine() {
        let e = sample();
        let id = "d".repeat(64);
        let mut c = container_fixture(&e, &id, false, true);
        assert!(verify_container(&e, &id, false, &c).is_err());
        c["HostConfig"]["NetworkMode"] = json!(name(&e, "bridge"));
        c["HostConfig"]["GroupAdd"] = Value::Null;
        assert!(verify_container(&e, &id, false, &c).is_err());
        let n = name(&e, "socket");
        c["Mounts"][1] =
            json!({"Type":"volume","Name":n,"Driver":"local","Source":format!("{VOLUME_PARENT}{n}/_data"),"Destination":"/run","RW":false});
        c["HostConfig"]["Mounts"]
            .as_array_mut()
            .unwrap()
            .push(json!({"Type":"volume","Source":n,"Target":"/run","VolumeOptions":{"NoCopy":true}}));
        assert_eq!(verify_container(&e, &id, false, &c), Ok(State::Running));
        c["HostConfig"]["GroupAdd"] = json!(["0"]);
        assert!(verify_container(&e, &id, false, &c).is_err());
        c["HostConfig"]["GroupAdd"] = Value::Null;
        c["Mounts"][1]["RW"] = json!(true);
        assert!(verify_container(&e, &id, false, &c).is_err());
    }

    #[test]
    fn a_missing_proxy_receipt_cannot_be_replaced_by_a_name() {
        let e = sample();
        let docker = Docker::scripted(|_| panic!("missing proxy must not be accessed"));
        let engine = Engine { docker: &docker, id: e.record.engine_id.clone() };
        assert_ne!(health(&engine, &e), Health::Ready);
        let cfg: Value = serde_json::from_str(&config(&e)).unwrap();
        assert!(cfg["work_volume"].is_null());
        for v in [e.record.volume.clone(), name(&e, "bin"), name(&e, "state")] {
            assert!(has(&cfg["private_volumes"], &v));
        }
    }
}
