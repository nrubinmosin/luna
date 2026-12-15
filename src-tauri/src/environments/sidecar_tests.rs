//! The fake engine survives each simulated host crash, including the
//! interval between a successful Docker command and the registry write.
use super::super::tests::{container_fixture, engine_fixture};
use super::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Resources {
    volumes: BTreeMap<String, Value>,
    bridge: Option<Value>,
    guests: BTreeMap<String, Value>,
    copies: usize,
    process: Option<Value>,
    bad_hash: bool,
    timeout: bool,
    drains: usize,
    draining: bool,
    disappear: bool,
    removed: Vec<String>,
}

fn fake_labels(e: &Entry, role: &str) -> Value {
    json!({ (OWNER):e.record.id.as_str(), (ROLE):role, (FLAVOR_LABEL):FLAVOR })
}

fn process(e: &Entry, p: &Process, running: bool) -> Value {
    let mut c = container_fixture(e, &p.id, p.installer, running);
    c["State"]["ExitCode"] = json!(0);
    c["Name"] = json!(format!("/{}", name(e, "proxy")));
    c["Config"] = json!({"Image":p.image,"Entrypoint":["/bin/sh"],"Cmd":command(e,p),
        "OpenStdin":p.installer,"Tty":false,"User":if p.installer{"0:0"}else{USER},
        "Labels":fake_labels(e,if p.installer{"install"}else{"proxy"})});
    let socket = c["Mounts"][1].clone();
    c["Mounts"] = json!([]);
    c["HostConfig"]["NetworkMode"] = json!("none");
    c["HostConfig"]["ReadonlyRootfs"] = json!(true);
    c["HostConfig"]["Mounts"] = json!([]);
    if !p.installer {
        c["HostConfig"]["GroupAdd"] = json!(["1000"]);
        c["Mounts"].as_array_mut().unwrap().push(socket);
        c["HostConfig"]["Tmpfs"] = json!({"/control":TMP});
    }
    for (role, dest) in VOLUMES {
        let n = name(e, role);
        c["Mounts"].as_array_mut().unwrap().push(json!({
            "Type":"volume","Name":n,"Driver":"local","Source":format!("{VOLUME_PARENT}{n}/_data"),
            "Destination":dest,"RW":p.installer || role!="bin"
        }));
        c["HostConfig"]["Mounts"].as_array_mut().unwrap().push(json!({
            "Type":"volume","Source":n,"Target":dest,"VolumeOptions":{"NoCopy":true}
        }));
    }
    c
}

fn fixture(e: &Entry) -> (Docker, Arc<Mutex<Resources>>) {
    let state = Arc::new(Mutex::new(Resources::default()));
    let shared = state.clone();
    let e = e.clone();
    let hash = format!("{:x}", Sha256::digest(b"core"));
    let docker = Docker::scripted(move |args| {
        let mut r = shared.lock().unwrap();
        let data = |v: &Value| Ok(v.to_string().into_bytes());
        let reply = |v: &str| Ok(v.as_bytes().to_vec());
        match args {
            ["info", ..] => data(&engine_fixture(&e.record.engine_id)),
            ["container", "create", ..] if e.layout2() && !args.contains(&"/bin/sh") => {
                let seed = args.contains(&INITIALIZER);
                let id = if seed { "4" } else { "5" }.repeat(64);
                let work = format!("{}/work", e.record.root());
                assert!(args.contains(&work_mount(&e, if seed { "/luna-work" } else { &work }).as_str()));
                assert_eq!(args.contains(&"LUNA_RECREATE_SOURCE=1"), seed);
                assert!(r.guests.insert(id.clone(), layout_container(&e, &id, seed)).is_none());
                reply(&id)
            }
            ["container", "ls", .., "{{.ID}} {{.Names}}"] if e.layout2() => {
                let id = "4".repeat(64);
                if r.guests.contains_key(&id) {
                    reply(&format!("{id} initializer"))
                } else {
                    reply("")
                }
            }
            ["container", "ls", ..] if e.layout2() => {
                let id = r
                    .guests
                    .iter()
                    .find(|(id, v)| args[5] == format!("id={id}") || args[5] == format!("name=^{}$", v["Name"].as_str().unwrap()));
                reply(id.map_or("", |(id, _)| id))
            }
            ["container", "inspect", .., id] if r.guests.contains_key(*id) => data(&r.guests[*id]),
            ["container", "stop", "--time", "2", id] if r.guests.contains_key(*id) => {
                r.guests.get_mut(*id).unwrap()["State"] = json!({"Running":false,"Status":"exited"});
                reply(id)
            }
            ["container", "start", "-a", id] => {
                r.copies += 1;
                r.guests.get_mut(*id).unwrap()["State"] = json!({"Running":false,"Status":"exited","ExitCode":0});
                reply(id)
            }
            ["container", "rm", id] if r.guests.contains_key(*id) => {
                assert_eq!(container_state(&r.guests[*id]), Ok(State::Stopped));
                r.guests.remove(*id);
                reply(id)
            }
            ["volume", "ls", ..] => {
                reply(r.volumes.keys().find(|n| args.iter().any(|a| a.contains(n.as_str()))).map_or("", String::as_str))
            }
            ["volume", "inspect", .., n] => data(&r.volumes[*n]),
            ["volume", "create", .., n] => {
                let mut labels = json!({});
                for pair in args.windows(2).filter(|pair| pair[0] == "--label") {
                    let (key, v) = pair[1].split_once('=').unwrap();
                    labels[key] = json!(v);
                }
                let v = json!({"Name":n,"Driver":"local","Scope":"local","Labels":labels,
                    "CreatedAt":"stamp","Mountpoint":format!("{VOLUME_PARENT}{n}/_data")});
                assert!(r.volumes.insert(n.to_string(), v).is_none());
                reply(n)
            }
            ["volume", "rm", n] => {
                assert!(r.volumes.remove(*n).is_some());
                r.removed.push(n.to_string());
                reply(n)
            }
            ["network", "ls", ..] => reply(r.bridge.as_ref().map_or("", |v| v["Id"].as_str().unwrap())),
            ["network", "inspect", ..] => data(r.bridge.as_ref().unwrap()),
            ["network", "create", .., n] => {
                let id = "f".repeat(64);
                r.bridge = Some(json!({"Id":id,"Name":n,"Scope":"local","Driver":"bridge","Labels":fake_labels(&e,"bridge")}));
                reply(&id)
            }
            ["network", "rm", id] => {
                if r.bridge.as_ref().unwrap()["Containers"].is_object() {
                    return Err("active endpoints".into());
                }
                assert_eq!(r.bridge.take().unwrap()["Id"], *id);
                r.removed.push(id.to_string());
                reply(id)
            }
            ["container", "ls", ..] => {
                let id = reply(r.process.as_ref().map_or("", |v| v["Id"].as_str().unwrap()));
                if r.disappear && args[5].starts_with("name=") {
                    r.process = None;
                }
                id
            }
            ["container", "create", ..] => {
                assert!(r.process.is_none());
                let installer = args.contains(&"-i");
                let p =
                    Process { installer, id: if installer { "1" } else { "2" }.repeat(64), hash: hash.clone(), image: e.image_id.clone() };
                assert!(args.contains(&p.hash.as_str()));
                r.process = Some(process(&e, &p, false));
                if r.timeout {
                    return Err("timeout".into());
                }
                reply(&p.id)
            }
            ["container", "inspect", ..] => data(r.process.as_ref().unwrap()),
            ["container", "start", "-ai", _] if r.bad_hash => reply("wrong"),
            ["container", "start", "-ai", _] | ["exec", .., "--", EXE] => reply(&format!("{hash}  {EXE}\n")),
            ["exec", .., "work-owner", _] => reply(""),
            ["exec", .., "--docker-proxy-control"] => {
                r.drains += 1;
                r.draining = true;
                reply("")
            }
            ["exec", .., "http://localhost/_ping"] if r.draining => Err("503".into()),
            ["exec", .., "http://localhost/_ping"] => reply("OK"),
            ["container", op @ ("start" | "stop"), .., id] => {
                if *op == "start" {
                    r.draining = false;
                }
                let c = r.process.as_mut().unwrap();
                assert_eq!(c["Id"], *id);
                let running = *op == "start";
                c["State"] = json!({"Running":running,"Status":if running{"running"}else{"exited"},"ExitCode":0});
                reply(id)
            }
            ["container", "rm", id] => {
                let c = r.process.take().unwrap();
                assert_eq!(c["Id"], *id);
                assert_eq!(c["State"]["Running"], false);
                r.removed.push(id.to_string());
                reply(id)
            }
            _ => panic!("unexpected call {args:?}"),
        }
    });
    (docker, state)
}

fn empty() -> Entry {
    let mut e = tests::sample();
    let s = e.sidecar.as_mut().unwrap();
    s.volumes.clear();
    s.network = None;
    e
}
fn prepare(engine: &Engine<'_>, store: &mut Target) {
    provision(engine, store).unwrap();
    store.entry.record.container_id = Some("d".repeat(64));
    store.save().unwrap();
}
fn launch_fixture(engine: &Engine<'_>, store: &mut Target) -> Result<(), String> {
    let e = store.entry.clone();
    install(engine, store, &e, b"core".to_vec())
}

#[test]
fn remove_or_retry_after_each_interrupted_create() {
    for point in [
        "before-bin-receipt",
        "before-state-receipt",
        "before-socket-receipt",
        "before-bridge-receipt",
        "before-installer-receipt",
        "after-proxy-installer",
        "before-proxy-receipt",
        "after-proxy-create",
    ] {
        for retry in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let e = empty();
            let (docker, shared) = fixture(&e);
            let engine = Engine::new(&docker).unwrap();
            let id = e.record.id.clone();
            let mut store = Target::insert(dir.path(), e).unwrap();
            update::tests::interrupt_at(point);
            let crash = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                prepare(&engine, &mut store);
                launch_fixture(&engine, &mut store).unwrap();
            }))
            .unwrap_err();
            assert!(crash.downcast_ref::<String>().unwrap().contains(point));
            drop(store);
            let mut store = Target::open(dir.path(), &id).unwrap();
            if retry {
                prepare(&engine, &mut store);
                launch_fixture(&engine, &mut store).unwrap();
                live(&engine, &store.entry).unwrap();
            }
            remove(&engine, &mut store).unwrap();
            let r = shared.lock().unwrap();
            assert!(r.process.is_none() && r.bridge.is_none() && r.volumes.is_empty());
            assert_eq!(r.drains, usize::from(retry));
        }
    }
}

#[test]
fn adoption_replaces_a_proxy_left_draining_after_interruption() {
    let dir = tempfile::tempdir().unwrap();
    let e = empty();
    let (docker, shared) = fixture(&e);
    let engine = Engine::new(&docker).unwrap();
    let id = e.record.id.clone();
    let mut store = Target::insert(dir.path(), e).unwrap();
    prepare(&engine, &mut store);
    launch_fixture(&engine, &mut store).unwrap();
    drain(&engine, store.entry.sidecar.as_ref().unwrap().process.as_ref().unwrap());
    drop(store);
    let mut store = Target::open(dir.path(), &id).unwrap();
    assert!(!healthy(|| live(&engine, &store.entry)));
    launch_fixture(&engine, &mut store).unwrap();
    live(&engine, &store.entry).unwrap();
    assert!(shared.lock().unwrap().removed.contains(&"2".repeat(64)));
}

#[test]
fn changed_confinement_blocks_use_but_allows_retirement_by_identity() {
    let dir = tempfile::tempdir().unwrap();
    let e = empty();
    let (docker, shared) = fixture(&e);
    let engine = Engine::new(&docker).unwrap();
    let mut store = Target::insert(dir.path(), e).unwrap();
    prepare(&engine, &mut store);
    launch_fixture(&engine, &mut store).unwrap();
    let change = || {
        shared.lock().unwrap().process.as_mut().unwrap()["HostConfig"]["RestartPolicy"]["Name"] = json!("always");
    };
    change();
    assert!(live(&engine, &store.entry).is_err());
    launch_fixture(&engine, &mut store).unwrap();
    live(&engine, &store.entry).unwrap();
    change();
    stop(&engine, &mut store).unwrap();
    launch_fixture(&engine, &mut store).unwrap();
    change();
    remove(&engine, &mut store).unwrap();
    let r = shared.lock().unwrap();
    assert!(r.process.is_none() && r.volumes.is_empty() && r.bridge.is_none());
    assert_eq!(r.drains, 0);
}

#[test]
fn disappearance_between_name_and_id_lookup_does_not_create_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let e = empty();
    let (docker, shared) = fixture(&e);
    let engine = Engine::new(&docker).unwrap();
    let mut store = Target::insert(dir.path(), e).unwrap();
    prepare(&engine, &mut store);
    launch_fixture(&engine, &mut store).unwrap();
    shared.lock().unwrap().disappear = true;
    stop(&engine, &mut store).unwrap();
    let saved = &Store::snapshot(dir.path()).unwrap()[0];
    assert!(!saved.recovery && !recorded(saved));
}

#[test]
fn forget_checks_unrecorded_state_and_reports_active_bridge() {
    for interrupted in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let e = empty();
        let (docker, shared) = fixture(&e);
        let engine = Engine::new(&docker).unwrap();
        let mut store = Target::insert(dir.path(), e.clone()).unwrap();
        if interrupted {
            update::tests::interrupt_at("before-state-receipt");
            let crash = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepare(&engine, &mut store))).unwrap_err();
            assert!(crash.downcast_ref::<String>().unwrap().contains("before-state-receipt"));
            assert!(shared.lock().unwrap().volumes.contains_key(&name(&e, "state")));
        } else {
            prepare(&engine, &mut store);
            shared.lock().unwrap().bridge.as_mut().unwrap()["Containers"] = json!({"client":{}});
        }
        let mut retained = Vec::new();
        forget(&engine, &mut store, &mut retained).unwrap();
        let r = shared.lock().unwrap();
        assert!(r.volumes.is_empty());
        assert_eq!(r.bridge.is_some(), !interrupted);
        assert_eq!(retained.is_empty(), interrupted);
        if !interrupted {
            assert!(retained[0].contains(&name(&e, "bridge")) && retained[0].contains("active endpoints"));
        }
    }
}

#[test]
fn transient_states_keep_the_receipt_and_allow_retry() {
    let dir = tempfile::tempdir().unwrap();
    let e = empty();
    let (docker, shared) = fixture(&e);
    let engine = Engine::new(&docker).unwrap();
    let mut store = Target::insert(dir.path(), e).unwrap();
    prepare(&engine, &mut store);
    launch_fixture(&engine, &mut store).unwrap();
    for state in ["paused", "dead", "restarting", "removing"] {
        shared.lock().unwrap().process.as_mut().unwrap()["State"] = json!({"Running":true,"Status":state});
        assert!(stop(&engine, &mut store).unwrap_err().contains(state));
        let saved = &Store::snapshot(dir.path()).unwrap()[0];
        assert!(!saved.recovery && recorded(saved));
    }
    shared.lock().unwrap().process.as_mut().unwrap()["State"] = json!({"Running":true,"Status":"running"});
    stop(&engine, &mut store).unwrap();
    assert!(!recorded(&store.entry));
}

#[test]
fn timeout_hash_and_confinement_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let e = empty();
    let (docker, shared) = fixture(&e);
    let engine = Engine::new(&docker).unwrap();
    let mut store = Target::insert(dir.path(), e).unwrap();
    prepare(&engine, &mut store);
    shared.lock().unwrap().timeout = true;
    assert_eq!(launch_fixture(&engine, &mut store).unwrap_err(), "timeout");
    assert!(shared.lock().unwrap().process.is_none());
    shared.lock().unwrap().timeout = false;
    shared.lock().unwrap().bad_hash = true;
    assert!(launch_fixture(&engine, &mut store).unwrap_err().contains("hash"));
    assert!(store.entry.sidecar.as_ref().unwrap().process.as_ref().unwrap().installer);
    shared.lock().unwrap().bad_hash = false;
    launch_fixture(&engine, &mut store).unwrap();
    let p = store.entry.sidecar.as_ref().unwrap().process.as_ref().unwrap();
    for field in ["Privileged", "NetworkMode", "GroupAdd", "ReadonlyRootfs", "Mounts", "CapDrop"] {
        let mut c = process(&store.entry, p, true);
        assert_eq!(verify(&store.entry, p, &c), Ok(State::Running));
        c["HostConfig"][field] = Value::Null;
        assert!(verify(&store.entry, p, &c).is_err());
    }
    stop(&engine, &mut store).unwrap();
    assert!(!recorded(&store.entry));
}

#[test]
fn forged_occupant_is_never_deleted_and_forget_cleans_receipts() {
    for conflict in ["state", "bridge", "proxy"] {
        let dir = tempfile::tempdir().unwrap();
        let e = empty();
        let (docker, shared) = fixture(&e);
        let engine = Engine::new(&docker).unwrap();
        let mut store = Target::insert(dir.path(), e.clone()).unwrap();
        prepare(&engine, &mut store);
        let s = store.entry.sidecar.as_mut().unwrap();
        {
            let mut r = shared.lock().unwrap();
            match conflict {
                "state" => {
                    s.volumes.truncate(1);
                    s.network = None;
                    store.entry.record.container_id = None;
                    r.bridge = None;
                    r.volumes.remove(&name(&e, "socket"));
                    r.volumes.get_mut(&name(&e, "state")).unwrap()["Labels"][OWNER] = json!("foreign");
                }
                "bridge" => {
                    s.network = None;
                    store.entry.record.container_id = None;
                    r.bridge.as_mut().unwrap()["Labels"][FLAVOR_LABEL] = json!("other");
                }
                _ => {
                    r.process = Some(json!({"Id":"e".repeat(64),"Name":format!("/{}",name(&e,"proxy")),
                        "Config":{"Labels":fake_labels(&e,"foreign")}}));
                    store.entry.seed_removed = true;
                    store.entry.ready = true;
                }
            }
        }
        store.save().unwrap();
        assert_eq!(check_removal(&engine, &mut store), Err(RECOVERY.into()));
        assert!(Store::snapshot(dir.path()).unwrap()[0].missing_receipt());
        assert!(shared.lock().unwrap().removed.is_empty());
        let mut retained = Vec::new();
        forget(&engine, &mut store, &mut retained).unwrap();
        assert!(retained.iter().any(|message| message.contains(&name(&e, conflict))));
        let r = shared.lock().unwrap();
        assert_eq!(r.volumes.len(), usize::from(conflict == "state"));
        assert_eq!(r.process.is_some(), conflict == "proxy");
        assert_eq!(r.bridge.is_some(), conflict == "bridge");
    }
}

#[test]
fn transient_liveness_failure_preserves_the_proxy() {
    let mut calls = 0;
    assert!(healthy(|| {
        calls += 1;
        if calls == 1 {
            Err("timeout".into())
        } else {
            Ok(())
        }
    }));
    assert_eq!(calls, 2);
    assert!(!healthy(|| Err("timeout".into())));
}

#[test]
fn no_dangling_candidate_image_can_be_published() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = tests::sample();
    e.record.container_id = Some("d".repeat(64));
    let mut store = Target::insert(dir.path(), e.clone()).unwrap();
    store.entry.sidecar.as_mut().unwrap().process =
        Some(Process { installer: false, id: "e".repeat(64), hash: e.core_hash, image: format!("sha256:{}", "9".repeat(64)) });
    assert!(store.save().is_err());
    assert!(!recorded(&Store::snapshot(dir.path()).unwrap()[0]));
}

#[test]
fn creation_stamp_detects_same_second_volume_replacement() {
    let e = tests::sample();
    let n = name(&e, "state");
    let mut v = json!({"Name":n,"Driver":"local","Scope":"local","Labels":fake_labels(&e,"state"),
        "CreatedAt":"stamp","Mountpoint":format!("{VOLUME_PARENT}{n}/_data")});
    v["Labels"][STAMP] = json!("a".repeat(32));
    let stamp = volume(&e, "state", &v).unwrap();
    v["Labels"][STAMP] = json!("b".repeat(32));
    assert_ne!(stamp, volume(&e, "state", &v).unwrap());
}

fn layout_container(e: &Entry, id: &str, seed: bool) -> Value {
    let mut c = container_fixture(e, id, seed, false);
    c["Mounts"][0]["Source"] = json!(e.record.mountpoint());
    if !seed {
        c["Mounts"].as_array_mut().unwrap().pop();
        c["HostConfig"]["NetworkMode"] = json!(name(e, "bridge"));
        c["HostConfig"]["GroupAdd"] = Value::Null;
    }
    let marker = if seed { "LUNA_RECREATE_SOURCE=1" } else { "LUNA_DOCKER_PROXY=2" };
    c["Config"]["Env"].as_array_mut().unwrap().push(json!(marker));
    let work = format!("{}/work", e.record.root());
    let extra = if seed { [("work", "/luna-work"), ("source", "/luna-old")] } else { [("work", work.as_str()), ("socket", "/run")] };
    for (role, dest) in extra {
        let n = name(e, role);
        c["Mounts"].as_array_mut().unwrap().push(json!({
            "Type":"volume","Name":n,"Driver":"local","Source":format!("{VOLUME_PARENT}{n}/_data"),
            "Destination":dest,"RW":role=="work"
        }));
        c["HostConfig"]["Mounts"].as_array_mut().unwrap().push(json!({
            "Type":"volume","Source":n,"Target":dest,"VolumeOptions":{"NoCopy":true}
        }));
    }
    c
}

fn next_layout() -> Entry {
    let mut e = super::super::tests::entry("work");
    e.record.volume = e.record.name.versioned("luna");
    e.sidecar = Some(crate::environments::store::Sidecar { version: 2, work_created: None, volumes: vec![], network: None, process: None });
    e
}

#[test]
fn layout_two_uses_a_separate_subpath_source_and_read_only_archive() {
    let mut e = next_layout();
    assert!(e.require_layout(true).is_ok());
    let cfg: Value = serde_json::from_str(&config(&e)).unwrap();
    assert_eq!(cfg["work_volume"], e.record.name.versioned("work"));
    assert_eq!(cfg["guest_work"], format!("{}/work", e.record.root()));
    assert!(has(&cfg["private_volumes"], &e.record.volume));
    assert_ne!(name(&e, "work"), e.record.volume);
    e.migration = Some(crate::environments::store::Migration::CopyFrom { id: crate::environments::fresh_id(), stamp: "stamp".into() });
    for seed in [false, true] {
        let id = "e".repeat(64);
        let mut c = layout_container(&e, &id, seed);
        assert_eq!(verify_container(&e, &id, seed, &c), Ok(State::Stopped));
        c["Mounts"][2]["RW"] = json!(true);
        assert!(verify_container(&e, &id, seed, &c).is_err());
        c["Mounts"][2]["RW"] = json!(false);
        c["Mounts"][1]["Source"] = json!(e.record.mountpoint());
        assert!(verify_container(&e, &id, seed, &c).is_err());
    }
}

#[test]
fn recreate_reopens_each_checkpoint_keeps_the_archive_and_copies_once() {
    use crate::environments::store::Migration;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let mut old = tests::sample();
    old.sidecar = None;
    old.ready = true;
    old.seed_removed = true;
    old.record.container_id = Some("d".repeat(64));
    let source = super::super::tests::volume(&old);
    old.volume_created = Some(volume_stamp(&source).unwrap());
    assert!(old.require_layout(false).is_ok());
    assert!(old.require_layout(true).unwrap_err().contains("Recreate to continue"));
    let workspace = path.join("window").join(format!("environment-{}", old.record.id.as_str()));
    std::fs::create_dir_all(&workspace).unwrap();
    let chat = workspace.join("chats.json");
    std::fs::write(&chat, b"history").unwrap();
    old.migration = Some(Migration::Retiring);
    let old_target = Target::insert(path, old.clone()).unwrap();
    let next = next_layout();
    let id = next.record.id.clone();
    // A changed image floor or Linux build can make retrying the
    // original replacement impossible. Its removal unpins the archive.
    let mut stale = next_layout();
    stale.record.image_version = 2;
    let stale = old_target.replace(stale).unwrap();
    stale.remove().unwrap();
    let archive = Target::open(path, &old.record.id).unwrap();
    let target = archive.replace(next).unwrap();
    let (docker, shared) = fixture(&target.entry);
    shared.lock().unwrap().volumes.insert(old.record.volume.clone(), source.clone());
    let engine = Engine::new(&docker).unwrap();
    let image = ImageDescriptor::from_verified_manifest(
        crate::environments::REPOSITORY,
        &target.entry.record.image_digest,
        1,
        crate::environments::PLATFORM,
    )
    .unwrap();
    drop(target);
    for point in [
        "after-volume",
        "before-work-receipt",
        "after-work-volume",
        "before-seed-receipt",
        "after-seed-create",
        "after-layout-copy",
        "before-guest-receipt",
        "after-create",
        "after-seed-removal",
        "after-copy-commit",
    ] {
        let store = Target::open(path, &id).unwrap();
        let archive = Target::open(path, &old.record.id).unwrap();
        assert!(archive.entry.archive());
        assert!(archive.entry.require_layout(false).is_err());
        assert!(archive.remove().is_err());
        update::tests::interrupt_at(point);
        let crash =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Driver::complete(&engine, store, &image, vec![]))).unwrap_err();
        assert!(crash.downcast_ref::<String>().unwrap().contains(point));
        assert_eq!(std::fs::read(&chat).unwrap(), b"history");
        assert_eq!(shared.lock().unwrap().volumes[&old.record.volume], source);
    }
    let next = Target::open(path, &id).unwrap();
    assert!(next.entry.seed_removed && next.entry.source().is_none());
    assert_eq!(shared.lock().unwrap().copies, 1);
    assert_eq!(Store::snapshot(path).unwrap().len(), 2);
}

#[test]
fn removing_interrupted_replacements_releases_the_archive_and_checks_every_identity() {
    use crate::environments::store::Migration;
    for (point, foreign) in [("before-work-receipt", false), ("before-work-receipt", true), ("after-copy-commit", false)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let mut old = tests::sample();
        old.sidecar = None;
        old.ready = true;
        old.seed_removed = true;
        old.record.container_id = Some("d".repeat(64));
        old.migration = Some(Migration::Retiring);
        let source = super::super::tests::volume(&old);
        old.volume_created = Some(volume_stamp(&source).unwrap());
        let target = Target::insert(path, old.clone()).unwrap().replace(next_layout()).unwrap();
        let e = target.entry.clone();
        let (docker, shared) = fixture(&e);
        shared.lock().unwrap().volumes.insert(old.record.volume.clone(), source.clone());
        let engine = Engine::new(&docker).unwrap();
        let image = ImageDescriptor::from_verified_manifest(
            crate::environments::REPOSITORY,
            &e.record.image_digest,
            1,
            crate::environments::PLATFORM,
        )
        .unwrap();
        update::tests::interrupt_at(point);
        let crash =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Driver::complete(&engine, target, &image, vec![]))).unwrap_err();
        assert!(crash.downcast_ref::<String>().unwrap().contains(point));
        let target = Target::open(path, &e.record.id).unwrap();
        let work = name(&e, "work");
        if let Some(id) = &target.entry.record.container_id {
            // Docker started the guest before Luna could publish readiness.
            assert!(!target.entry.ready && target.entry.source().is_none());
            let mut probe = Some(Engine::new(&docker).unwrap());
            {
                let mut r = shared.lock().unwrap();
                let guest = r.guests.get_mut(id).unwrap();
                guest["State"] = json!({"Running":true,"Status":"running"});
                guest["Config"]["Labels"][ROLE] = json!("foreign");
            }
            assert!(!lifecycle::status(&mut probe, &target.entry, true).1);
            shared.lock().unwrap().guests.get_mut(id).unwrap()["Config"]["Labels"][ROLE] = json!("container");
            assert!(lifecycle::status(&mut probe, &target.entry, true).1);
        } else {
            assert!(target.entry.sidecar.as_ref().unwrap().work_created.is_none());
            assert!(shared.lock().unwrap().volumes.contains_key(&work));
            if foreign {
                shared.lock().unwrap().volumes.get_mut(&work).unwrap()["Labels"][OWNER] = json!("foreign");
            }
        }
        let request = lifecycle::Request {
            id: e.record.id,
            expected_revision: 0,
            reviewed: None,
            discard_library: false,
            confirmed_volume: Some(e.record.volume.clone()),
            fingerprint: lifecycle::fingerprint(&target.entry),
        };
        let notice = lifecycle::apply(target, || Ok(&docker), lifecycle::Action::Remove, &request, &|_| {}).unwrap();
        assert_eq!(notice.as_ref().is_some_and(|s| s.contains(&work)), foreign);
        let r = shared.lock().unwrap();
        assert_eq!(r.volumes.contains_key(&work), foreign);
        assert!(!r.volumes.contains_key(&e.record.volume));
        assert!(r.guests.is_empty());
        assert_eq!(r.volumes[&old.record.volume], source);
        assert!(Target::open(path, &old.record.id).unwrap().replace(next_layout()).is_ok());
    }
}

#[test]
fn forget_a_replaced_copy_volume_releases_the_archive_without_deleting_the_impostor() {
    use crate::environments::store::Migration;
    let dir = tempfile::tempdir().unwrap();
    let mut old = tests::sample();
    old.sidecar = None;
    old.ready = true;
    old.seed_removed = true;
    old.record.container_id = Some("d".repeat(64));
    old.migration = Some(Migration::Retiring);
    let mut target = Target::insert(dir.path(), old.clone()).unwrap().replace(next_layout()).unwrap();
    target.entry.volume_created = Some("original".into());
    target.entry.recovery = true;
    target.entry.recovery_reason = Some(RecoveryReason::ReplacedVolume);
    target.save().unwrap();
    let e = &target.entry;
    let name = e.record.volume.clone();
    let (docker, shared) = fixture(e);
    let mut volume = super::super::tests::volume(e);
    volume["Mountpoint"] = json!(e.record.mountpoint());
    shared.lock().unwrap().volumes.insert(name.clone(), volume.clone());
    let request = lifecycle::Request {
        id: e.record.id.clone(),
        expected_revision: 0,
        reviewed: None,
        discard_library: false,
        confirmed_volume: Some(name.clone()),
        fingerprint: lifecycle::fingerprint(e),
    };
    let notice = lifecycle::apply(target, || Ok(&docker), lifecycle::Action::Forget, &request, &|_| {}).unwrap().unwrap();
    assert!(notice.contains(&name));
    assert_eq!(shared.lock().unwrap().volumes[&name], volume);
    let archive = Target::open(dir.path(), &old.record.id).unwrap();
    assert!(archive.replace(next_layout()).is_ok());
}

#[test]
fn recovery_clears_an_initializer_name_conflict_after_manual_removal() {
    use crate::environments::store::Migration;
    let dir = tempfile::tempdir().unwrap();
    let mut old = tests::sample();
    old.sidecar = None;
    old.ready = true;
    old.seed_removed = true;
    old.record.container_id = Some("d".repeat(64));
    old.migration = Some(Migration::Retiring);
    let mut target = Target::insert(dir.path(), old).unwrap().replace(next_layout()).unwrap();
    target.entry.volume_created = Some("saved".into());
    target.entry.recovery = true;
    target.entry.recovery_reason = Some(RecoveryReason::NameConflict);
    target.save().unwrap();
    let (docker, shared) = fixture(&target.entry);
    let id = "4".repeat(64);
    let mut foreign = layout_container(&target.entry, &id, true);
    foreign["Config"]["Labels"][ROLE] = json!("other");
    shared.lock().unwrap().guests.insert(id.clone(), foreign);
    let engine = Engine::new(&docker).unwrap();
    assert!(resume_copy(&engine, &mut target).is_err());
    assert!(shared.lock().unwrap().guests.remove(&id).is_some());
    resume_copy(&engine, &mut target).unwrap();
    assert!(!target.entry.recovery && target.entry.recovery_reason.is_none());
}
