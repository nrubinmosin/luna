//! The fake engine survives each simulated host crash, including the
//! interval between a successful Docker command and the registry write.
use super::super::tests::{container_fixture, engine_fixture, label_values};
use super::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(in crate::environments::driver) struct Resources {
    volumes: BTreeMap<String, Value>,
    bridge: Option<Value>,
    process: Option<Value>,
    bad_hash: bool,
    timeout: bool,
    drains: usize,
    draining: bool,
    legacy_protocol: bool,
    disappear: bool,
    removed: Vec<String>,
}

fn process(e: &Entry, p: &Process, running: bool) -> Value {
    let mut c = container_fixture(e, &p.id, p.installer, running);
    c["Image"] = json!(p.image);
    c["State"]["ExitCode"] = json!(0);
    c["Name"] = json!(format!("/{}", name(e, "proxy")));
    c["Config"] = json!({"Image":p.image,"Entrypoint":["/bin/sh"],"Cmd":command(e,p),
        "OpenStdin":p.installer,"Tty":false,"User":if p.installer{"0:0"}else{USER},
        "Labels":label_values(e,if p.installer{"install"}else{"proxy"})});
    let socket = json!({"Type":"bind", "Source":SOCKET, "Destination":SOCKET, "RW":true, "Propagation":"rprivate"});
    c["Mounts"] = json!([]);
    c["HostConfig"]["NetworkMode"] = json!("none");
    c["HostConfig"]["ReadonlyRootfs"] = json!(true);
    c["HostConfig"]["Mounts"] = json!([]);
    if !p.installer {
        c["HostConfig"]["CapAdd"] = Value::Null;
        c["HostConfig"]["GroupAdd"] = json!(["1000"]);
        c["Mounts"].as_array_mut().unwrap().push(socket);
        c["HostConfig"]["Tmpfs"] = json!({"/control":TMP});
    }
    if e.separate_projects() && !p.installer {
        let n = name(e, "work");
        c["Mounts"].as_array_mut().unwrap().push(json!({
            "Type":"volume","Name":n,"Driver":"local","Source":format!("{VOLUME_PARENT}{n}/_data"),"Destination":"/work","RW":true
        }));
        c["HostConfig"]["Mounts"].as_array_mut().unwrap().push(json!({
            "Type":"volume","Source":n,"Target":"/work","VolumeOptions":{"NoCopy":true}
        }));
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
    let state = Arc::new(Mutex::new(Resources::recorded(e)));
    let shared = state.clone();
    let e = e.clone();
    let docker = Docker::scripted(move |args| shared.lock().unwrap().call(&e, args));
    (docker, state)
}

impl Resources {
    pub(in crate::environments::driver) fn has_projects(&self, e: &Entry) -> bool {
        self.volumes.contains_key(&name(e, "work"))
    }

    pub(in crate::environments::driver) fn replace_projects(&mut self, e: &Entry) {
        self.volumes.get_mut(&name(e, "work")).unwrap()["CreatedAt"] = json!("replacement");
    }
    pub(in crate::environments::driver) fn with_live_proxy(e: &mut Entry) -> Self {
        let mut resources = Self::recorded(e);
        let p = Process { installer: false, id: "2".repeat(64), hash: format!("{:x}", Sha256::digest(b"core")), image: e.image_id.clone() };
        resources.process = Some(process(e, &p, true));
        e.sidecar.as_mut().unwrap().process = Some(p);
        resources
    }

    pub(in crate::environments::driver) fn handles(e: &Entry, args: &[&str]) -> bool {
        let private = |n: &str| ["work", "bin", "state", "socket"].iter().any(|role| n == name(e, role));
        match args {
            ["network", ..] => true,
            ["volume", "ls", ..] => {
                ["work", "bin", "state", "socket"].iter().any(|role| args.contains(&format!("name=^{}$", name(e, role)).as_str()))
            }
            ["volume", _, .., n] => private(n),
            ["container", "create", ..] => args.contains(&name(e, "proxy").as_str()),
            ["container", "ls", ..] => {
                args.iter().any(|f| *f == format!("name=^/{}$", name(e, "proxy")) || f.strip_prefix("id=").is_some_and(proxy_id))
            }
            ["container", _, .., id] => proxy_id(id),
            ["exec", ..] => args.iter().any(|id| proxy_id(id)),
            _ => false,
        }
    }

    pub(in crate::environments::driver) fn recorded(e: &Entry) -> Self {
        let mut resources = Self::default();
        if let Some(sidecar) = &e.sidecar {
            for (role, stamp) in VOLUMES
                .iter()
                .map(|(role, _)| *role)
                .zip(&sidecar.volumes)
                .chain(sidecar.work_created.as_ref().map(|stamp| ("work", stamp)))
            {
                let n = name(e, role);
                resources.volumes.insert(n.clone(), json!({"Name":n,"Driver":"local","Scope":"local","Labels":label_values(e,role),"CreatedAt":stamp,"Mountpoint":format!("{VOLUME_PARENT}{n}/_data")}));
            }
            resources.bridge = sidecar
                .network
                .as_ref()
                .map(|id| json!({"Id":id,"Name":name(e,"bridge"),"Driver":"bridge","Scope":"local","Labels":label_values(e,"bridge")}));
        }
        resources
    }

    pub(in crate::environments::driver) fn call(&mut self, e: &Entry, args: &[&str]) -> Result<Vec<u8>, String> {
        let r = self;
        let hash = format!("{:x}", Sha256::digest(b"core"));
        let data = |v: &Value| Ok(v.to_string().into_bytes());
        let reply = |v: &str| Ok(v.as_bytes().to_vec());
        match args {
            ["info", ..] => data(&engine_fixture(&e.record.engine_id)),
            ["volume", "ls", ..] => {
                reply(r.volumes.keys().find(|n| args.contains(&format!("name=^{n}$").as_str())).map_or("", String::as_str))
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
                r.bridge = Some(json!({"Id":id,"Name":n,"Scope":"local","Driver":"bridge","Labels":label_values(e,"bridge")}));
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
                let image = args.iter().find(|arg| digest(arg)).expect("proxy image");
                let p = Process { installer, id: if installer { "1" } else { "2" }.repeat(64), hash: hash.clone(), image: (*image).into() };
                assert!(args.contains(&p.hash.as_str()));
                r.process = Some(process(e, &p, false));
                r.legacy_protocol = false;
                if r.timeout {
                    return Err("timeout".into());
                }
                reply(&p.id)
            }
            ["container", "inspect", ..] => data(r.process.as_ref().unwrap()),
            ["container", "start", "-ai", _] if r.bad_hash => reply("wrong"),
            ["container", "start", "-ai", _] | ["exec", .., "--", EXE] => reply(&format!("{hash}  {EXE}\n")),
            ["exec", .., "work-owner", _] => reply(""),
            ["exec", "--interactive", .., "--docker-proxy-control"] => {
                if r.legacy_protocol {
                    return Err("unsupported control command".into());
                }
                data(&json!({"version":1,"accepted":true,"protocol":luna_docker_proxy::host_bind::CONTROL_REVISION}))
            }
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
    }
}

fn proxy_id(id: &str) -> bool {
    id.len() == 64 && (id.bytes().all(|b| b == b'1') || id.bytes().all(|b| b == b'2'))
}

fn empty() -> Entry {
    let mut e = tests::sample();
    let s = e.sidecar.as_mut().unwrap();
    s.volumes.clear();
    s.network = None;
    e
}
fn prepare(engine: &Engine<'_>, store: &mut Target) {
    provision_work(engine, store).unwrap();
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
            let mut e = empty();
            let mut sidecar = crate::environments::store::Sidecar::new();
            sidecar.work_created = Some("projects-stamp".into());
            e.sidecar = Some(sidecar);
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
            let missing_volume_receipt = matches!(point, "before-bin-receipt" | "before-state-receipt" | "before-socket-receipt");
            if retry && missing_volume_receipt {
                assert!(provision(&engine, &mut store).is_err());
                assert!(shared.lock().unwrap().removed.is_empty());
            } else if retry {
                prepare(&engine, &mut store);
                launch_fixture(&engine, &mut store).unwrap();
                assert_eq!(health(&engine, &store.entry), Health::Ready);
            }
            remove(&engine, &mut store).unwrap();
            let r = shared.lock().unwrap();
            assert!(r.process.is_none() && r.bridge.is_none() && r.volumes.is_empty());
            assert_eq!(r.drains, usize::from(retry && !missing_volume_receipt));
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
    assert_ne!(health(&engine, &store.entry), Health::Ready);
    launch_fixture(&engine, &mut store).unwrap();
    assert_eq!(health(&engine, &store.entry), Health::Ready);
    assert!(shared.lock().unwrap().removed.contains(&"2".repeat(64)));
}

#[test]
fn host_bind_adoption_replaces_a_running_proxy_with_the_legacy_control_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let e = empty();
    let (docker, shared) = fixture(&e);
    let engine = Engine::new(&docker).unwrap();
    let id = e.record.id.clone();
    let mut store = Target::insert(dir.path(), e).unwrap();
    prepare(&engine, &mut store);
    launch_fixture(&engine, &mut store).unwrap();
    {
        let mut proxy = shared.lock().unwrap();
        proxy.legacy_protocol = true;
        proxy.draining = true;
    }
    drop(store);
    let mut store = Target::open(dir.path(), &id).unwrap();
    let e = store.entry.clone();
    let incompatible = health(&engine, &e);
    assert_eq!(incompatible, Health::Incompatible);
    let why = replace(
        &engine,
        &mut store,
        &e,
        incompatible,
        || Ok(()),
        |_| {
            assert!(shared.lock().unwrap().process.is_none());
            Err("asset unavailable".into())
        },
    )
    .unwrap_err();
    assert_eq!(why, "asset unavailable");
    assert!(store.entry.sidecar.as_ref().unwrap().process.is_none());
    let e = store.entry.clone();
    replace(&engine, &mut store, &e, Health::Unavailable, || Ok(()), |_| Ok(b"core".to_vec())).unwrap();
    assert_eq!(health(&engine, &store.entry), Health::Ready);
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
    assert_ne!(health(&engine, &store.entry), Health::Ready);
    launch_fixture(&engine, &mut store).unwrap();
    assert_eq!(health(&engine, &store.entry), Health::Ready);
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
                        "Config":{"Labels":label_values(&e,"foreign")}}));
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
    let mut v = json!({"Name":n,"Driver":"local","Scope":"local","Labels":label_values(&e,"state"),
        "CreatedAt":"stamp","Mountpoint":format!("{VOLUME_PARENT}{n}/_data")});
    v["Labels"][STAMP] = json!("a".repeat(32));
    let stamp = volume(&e, "state", &v).unwrap();
    v["Labels"][STAMP] = json!("b".repeat(32));
    assert_ne!(stamp, volume(&e, "state", &v).unwrap());
}

#[test]
fn layout_three_verifies_nested_projects_and_isolates_the_data_volume() {
    let mut e = test_creation_entry("work");
    e.sidecar = Some(crate::environments::store::Sidecar::new());
    assert!(e.require_current().is_ok());
    let cfg: Value = serde_json::from_str(&config(&e)).unwrap();
    assert_eq!(cfg["work_volume"], e.record.name.projects());
    assert_eq!(cfg["guest_work"], "/home/agent/projects");
    assert!(has(&cfg["private_volumes"], &e.record.volume));
    assert_ne!(name(&e, "work"), e.record.volume);
    for seed in [false, true] {
        let id = "e".repeat(64);
        let mut c = container_fixture(&e, &id, seed, false);
        assert_eq!(verify_container(&e, &id, seed, &c), Ok(State::Stopped));
        c["Mounts"][1]["Source"] = json!(e.record.mountpoint());
        assert!(verify_container(&e, &id, seed, &c).is_err());
    }
}
