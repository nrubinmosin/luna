use super::super::lifecycle::{self, Action};
use super::*;
use crate::environments::driver::tests::{container_fixture, current_fixture, engine_fixture, entry, record_fixture_sidecar, volume};
use serde_json::json;
use std::sync::{Arc, Mutex};

const OLD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NEW: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const FOREIGN: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

thread_local! {
    static CRASH_AT: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
    /// From this point on no journal is written (store.rs `NO_REPLACE`).
    static UNWRITABLE_FROM: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

pub(in crate::environments::driver) fn interrupt_at(point: &'static str) {
    CRASH_AT.with(|p| p.set(Some(point)));
}

pub(super) fn crash_at_checkpoint(point: &str) {
    UNWRITABLE_FROM.with(|p| {
        if p.get() == Some(point) {
            p.set(None);
            crate::environments::store::NO_REPLACE.set(true);
        }
    });
    CRASH_AT.with(|p| {
        if p.get() == Some(point) {
            p.set(None);
            panic!("simulated process interruption at {point}");
        }
    });
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    Offline,
    OtherEngine,
    WrongLabels,
    WrongMount,
    LostVolume,
    LostCore,
    InUse,
    BadHash,
    None,
    Busy,
    /// Busy, and from then on no journal is written.
    BusyUnwritable,
    Unreachable,
    Foreign,
    ForeignCandidate,
    WrongCandidateLayout,
    InspectTimeout,
    WorkTimeout,
    Paused,
    ExportFailed,
    ChangedVolume,
    Create,
    Start,
    Welcome,
    UnknownProcess,
    FinalRemove,
    BeforeRemove,
    Occupied,
    OldInstaller,
    OldGuest,
    Readback,
}

struct Runtime {
    volume: bool,
    seed: Option<bool>,
    old: Option<bool>,
    new: Option<bool>,
    renamed: bool,
    fault: Fault,
    actions: Vec<String>,
}

struct Fixture {
    _root: tempfile::TempDir,
    driver: Driver,
    request: Request,
    image: ImageDescriptor,
    runtime: Arc<Mutex<Runtime>>,
    proxy: Arc<Mutex<sidecar::interruptions::Resources>>,
}

impl Fixture {
    fn new(fault: Fault) -> Self {
        Self::with_layout(fault, false)
    }

    fn with_layout(fault: Fault, legacy: bool) -> Self {
        Self::with_entry(fault, if legacy { entry("work") } else { current_fixture("work") })
    }

    fn with_entry(fault: Fault, mut old: Entry) -> Self {
        let root = tempfile::tempdir().unwrap();
        let legacy = !old.layout3();
        old.record.container_id = Some(OLD.into());
        old.volume_created = Some(verify_volume(&old, &volume(&old)).unwrap());
        old.seed_id = Some("d".repeat(64));
        old.seeded = true;
        old.seed_removed = true;
        old.ready = true;
        let mut welcome = Welcome::of_this_process(0);
        welcome.guest = Some(GuestIdentity::expected(old.record.id.clone().into()));
        welcome.maintenance = logic::MAINTENANCE_VERSION;
        if fault == Fault::OldGuest {
            let mut legacy = serde_json::to_value(welcome).unwrap();
            legacy.as_object_mut().unwrap().remove("maintenance");
            welcome = serde_json::from_value(legacy).unwrap();
        }
        if logic::guest_supports(&old.record.id, &welcome) {
            old.maintenance = welcome.maintenance;
        }
        if fault == Fault::LostCore {
            old.control = true;
            old.seed_version = 0;
        }
        old.core_hash = format!("{:x}", Sha256::digest(b"core"));
        record_fixture_sidecar(&mut old);
        let mut store = Store::open(root.path()).unwrap();
        store.entries.push(old.clone());
        store.save().unwrap();
        drop(store);

        let (offered, version) = if fault == Fault::LostCore {
            (old.record.image_digest.clone(), old.record.image_version)
        } else {
            (format!("sha256:{}", "9".repeat(64)), old.record.image_version + 1)
        };
        let mut image =
            ImageDescriptor::from_verified_manifest(crate::environments::REPOSITORY, &offered, version, crate::environments::PLATFORM)
                .unwrap();
        image.installer_contract = logic::MAINTENANCE_VERSION;
        let request = Request {
            id: old.record.id.clone(),
            expected_container_id: OLD.into(),
            expected_digest: old.record.image_digest.clone(),
            offered_digest: offered,
            expected_revision: 0,
        };
        let reference = image.reference();
        let image_id = format!("sha256:{}", "8".repeat(64));
        let runtime =
            Arc::new(Mutex::new(Runtime { volume: true, seed: None, old: Some(true), new: None, renamed: false, fault, actions: vec![] }));
        let engine = runtime.clone();
        let path = root.path().to_owned();
        let next_hash = format!("{:x}", Sha256::digest(b"next core"));
        let named = format!("{}/luna-{next_hash}", old.data());
        let proxy = Arc::new(Mutex::new(sidecar::interruptions::Resources::recorded(&old)));
        let resources = proxy.clone();
        let docker = Docker::scripted(move |args| {
            if old.separate_projects() && sidecar::interruptions::Resources::handles(&old, args) {
                if matches!(args, ["volume", "inspect", .., name] if *name == sidecar::name(&old, "work"))
                    && engine.lock().unwrap().fault == Fault::WorkTimeout
                {
                    return Err("Docker projects volume inspection timed out".into());
                }
                return resources.lock().unwrap().call(&old, args);
            }
            let mut r = engine.lock().unwrap();
            let output = |v: Value| Ok(v.to_string().into_bytes());
            match args {
                ["info", ..] if r.fault == Fault::Offline => Err("offline".into()),
                ["info", ..] if r.fault == Fault::OtherEngine => output(engine_fixture("changed")),
                ["info", ..] => output(engine_fixture(&old.record.engine_id)),
                ["image", "inspect", .., find] if *find == reference => output(json!({
                    "Id": image_id, "Os": "linux", "Architecture": "amd64", "RepoDigests": [reference],
                })),
                ["image", "inspect", .., find] if *find == old.image_id => output(json!({
                    "Id": old.image_id, "Config": {"Labels": { (logic::INSTALLER_LABEL): "1", (LAYOUT_LABEL): "3" }},
                })),
                ["image", "inspect", .., find] if *find == image_id => output(json!({
                    "Id": image_id, "Config": {"Labels": { (logic::INSTALLER_LABEL): if r.fault == Fault::OldInstaller { "" } else { "1" }, (LAYOUT_LABEL): "3" }},
                })),
                ["run", "--rm", "--pull", "never", "--network", "none", "--read-only", .., "library", _, _] => {
                    if args.contains(&"--tmpfs") {
                        assert!(args.contains(&"-i") && args.iter().any(|a| a.contains("/export/luna library-export")));
                    }
                    assert!(args.contains(&"--cap-drop") && args.contains(&"ALL"));
                    assert!(args.iter().any(|a| a.ends_with("volume-nocopy,readonly")));
                    assert!(r.old != Some(true));
                    if r.fault == Fault::ExportFailed {
                        return Err("unreadable Library".into());
                    }
                    output(json!([]))
                }
                ["volume", "rm", name] if *name == old.record.volume => {
                    if r.old.is_some() && r.fault == Fault::WrongLabels {
                        return Err("volume is in use".into());
                    }
                    assert!(r.old.is_none() && r.seed.is_none() && r.volume);
                    if r.fault == Fault::InUse {
                        return Err("volume in use".into());
                    }
                    r.volume = false;
                    r.actions.push("rm volume".into());
                    if r.fault == Fault::LostVolume {
                        return Err("lost reply".into());
                    }
                    Ok(vec![])
                }
                ["network", "ls", ..] => Ok(vec![]),
                ["volume", "ls", ..] if !r.volume || !args.contains(&format!("name=^{}$", old.record.volume).as_str()) => Ok(vec![]),
                ["volume", "ls", ..] => Ok(old.record.volume.as_bytes().to_vec()),
                ["volume", "inspect", ..] => {
                    let mut found = volume(&old);
                    if r.fault == Fault::ChangedVolume && r.old != Some(true) {
                        found["CreatedAt"] = json!("a different creation time");
                    }
                    output(found)
                }
                ["container", "inspect", .., OLD] => {
                    if r.fault == Fault::InspectTimeout {
                        return Err("Docker inspect timed out".into());
                    }
                    let mut found = container_fixture(&old, OLD, false, r.old.ok_or("original is absent")?);
                    if r.fault == Fault::WrongLabels {
                        found["Config"]["Labels"] = json!({});
                    }
                    if r.fault == Fault::WrongMount {
                        found["Mounts"] = json!([]);
                    }
                    if r.fault == Fault::Foreign {
                        found["Id"] = json!(NEW);
                    }
                    if r.fault == Fault::Paused {
                        found["State"] = json!({"Status":"paused", "Running":true, "Paused":true});
                    }
                    output(found)
                }
                ["container", "inspect", .., NEW] => {
                    let snapshot = Store::snapshot(&path)?;
                    let mut next = snapshot[0].update.as_ref().map_or_else(|| snapshot[0].clone(), |journal| candidate(&old, journal));
                    if r.renamed {
                        next.slot = None;
                    }
                    let mut c = container_fixture(&next, NEW, false, r.new.ok_or("candidate is absent")?);
                    if r.fault == Fault::ForeignCandidate {
                        c["Config"]["Labels"] = json!({});
                    } else if r.fault == Fault::WrongCandidateLayout {
                        c["Config"]["Labels"][LAYOUT_LABEL] = json!("3");
                    } else if legacy {
                        c["Config"]["Labels"].as_object_mut().unwrap().remove(LAYOUT_LABEL);
                    }
                    output(c)
                }
                ["container", "inspect", .., FOREIGN] => output(container_fixture(&old, FOREIGN, true, r.seed.unwrap())),
                ["container", "rm", FOREIGN] => {
                    assert_eq!(r.seed.take(), Some(false));
                    r.actions.push("rm seed".into());
                    Ok(vec![])
                }
                ["container", "ls", .., "{{.ID}} {{.Names}}"] => {
                    assert_eq!(args[5], format!("volume={}", old.record.volume));
                    Ok(if r.old.is_some() { format!("{OLD} {},alias/child", old.record.volume).into_bytes() } else { vec![] })
                }
                ["container", "ls", .., "{{.ID}} {{.State}}"] => {
                    let (id, running) = if args[5] == format!("id={OLD}") { (OLD, r.old) } else { (NEW, r.new) };
                    Ok(match running {
                        Some(true) if r.fault == Fault::Paused => format!("{id} paused").into_bytes(),
                        Some(true) => format!("{id} running").into_bytes(),
                        Some(false) => format!("{id} exited").into_bytes(),
                        None => vec![],
                    })
                }
                ["container", "ls", ..] => {
                    let filter = args[5];
                    let id = match filter {
                        f if r.seed.is_some()
                            && (f == format!("id={FOREIGN}") || f == format!("name=^/{}$", container_name(&old, true))) =>
                        {
                            FOREIGN
                        }
                        f if f == format!("id={OLD}") && r.old.is_some() => OLD,
                        f if f == format!("id={NEW}") && r.new.is_some() => NEW,
                        f if f == format!("name=^/{}$", old.record.volume) && r.old.is_some() => OLD,
                        f if f == format!("name=^/{}$", old.record.volume) && r.renamed => NEW,
                        f if f == format!("name=^/{}$", old.record.volume) && r.fault == Fault::Occupied => FOREIGN,
                        f if f.starts_with("name=")
                            && r.new.is_some()
                            && Store::snapshot(&path)?[0]
                                .update
                                .as_ref()
                                .is_some_and(|j| f == format!("name=^/{}$", container_name(&candidate(&old, j), false))) =>
                        {
                            NEW
                        }
                        _ => "",
                    };
                    Ok(id.as_bytes().to_vec())
                }
                ["exec", "-u", "agent", _, "/usr/bin/sha256sum", ..] if r.fault == Fault::BadHash => Ok(vec![]),
                ["exec", "-i", "-u", "agent", _, "/usr/local/bin/install-core.sh", hash, "--named"] => {
                    assert_eq!(*hash, next_hash);
                    r.actions.push("install named".into());
                    Ok(vec![])
                }
                ["exec", "-u", "agent", _, "/usr/bin/sha256sum", "--", exe] if *exe == named => {
                    Ok(format!("{next_hash}  {exe}\n").into_bytes())
                }
                ["exec", "-u", "agent", _, "/usr/bin/sha256sum", "--", exe] => Ok(format!("{}  {exe}\n", old.core_hash).into_bytes()),
                ["exec", "-u", "agent", OLD, _, "inspect"] if r.fault == Fault::LostCore => Ok(b"lost\n".to_vec()),
                ["exec", "-u", "agent", OLD, exe, "inspect", "--stop-temporary" | "--stop-legacy-temporary"] => {
                    assert_eq!(*exe, named);
                    r.old = Some(false);
                    r.actions.push("discard inspector".into());
                    Ok(vec![])
                }
                ["exec", "-u", "agent", OLD, exe, "inspect", "--stop"] => {
                    assert_eq!(*exe, named);
                    r.old = Some(false);
                    r.actions.push("inspect stop".into());
                    Ok(vec![])
                }
                ["exec", "-u", "agent", OLD, _, "inspect"] if legacy => Ok(b"idle\n".to_vec()),
                ["exec", "-u", "agent", OLD, _, "inspect"] => Err("inspection interrupted".into()),
                ["exec", "-u", "agent", OLD, _, "relay-maintenance"] => match r.fault {
                    Fault::Busy => Err("luna relay: maintenance refused: work is still running".into()),
                    Fault::BusyUnwritable => {
                        crate::environments::store::NO_REPLACE.set(true);
                        Err("luna relay: maintenance refused: work is still running".into())
                    }
                    Fault::Unreachable => Err("luna relay: maintenance refused: no trusted guest core".into()),
                    _ => {
                        r.old = Some(false);
                        r.actions.push("stop old".into());
                        Ok(vec![])
                    }
                },
                ["container", "create", ..] => {
                    assert_eq!(r.old, Some(false));
                    assert!(args.contains(&reference.as_str()) && args.contains(&"never"));
                    if r.fault == Fault::Create {
                        return Err("interrupted create".into());
                    }
                    r.new = Some(false);
                    r.actions.push("create new".into());
                    Ok(NEW.as_bytes().to_vec())
                }
                ["container", "start", NEW] => {
                    assert_eq!(r.old, Some(false));
                    if r.fault == Fault::Start {
                        return Err("interrupted start".into());
                    }
                    r.new = Some(true);
                    r.actions.push("start new".into());
                    Ok(vec![])
                }
                ["exec", "-i", "-u", "agent", NEW, _, "relay-check"]
                | ["exec", "-i", "-u", "agent", "--env", _, OLD | NEW, _, "relay-seeded", _] => {
                    let mut welcome = Welcome::of_this_process(0);
                    welcome.refused = None;
                    welcome.guest = Some(GuestIdentity::expected(old.record.id.clone().into()));
                    welcome.maintenance = logic::MAINTENANCE_VERSION;
                    if matches!(r.fault, Fault::Welcome | Fault::UnknownProcess) {
                        welcome.fingerprint = "wrong build".into();
                    }
                    let mut bytes = vec![];
                    let res = Res { id: 1, ok: Some(serde_json::to_value(welcome).unwrap()), err: None };
                    ipc::send(&mut bytes, ipc::RES, &res).unwrap();
                    Ok(bytes)
                }
                ["exec", "-u", "agent", NEW, _, "relay-readback"] if r.fault == Fault::Readback => Err("unreadable directory".into()),
                ["exec", "-u", "agent", NEW, _, "relay-readback"] => Ok(b"ok\n".to_vec()),
                ["top", NEW, "-eo", "pid,args"] => {
                    let mut top =
                        b"PID     COMMAND\n1051    /usr/bin/tini -- /usr/local/bin/entrypoint.sh\n1077    /usr/bin/sleep infinity\n"
                            .to_vec();
                    if r.fault == Fault::UnknownProcess {
                        top.extend_from_slice(b"1100    /usr/bin/unknown\n");
                    }
                    Ok(top)
                }
                ["container", "stop", "--time", "2", NEW] => {
                    r.new = Some(false);
                    r.actions.push("stop new".into());
                    Ok(vec![])
                }
                ["container", "rm", NEW] => {
                    assert_eq!(r.new, Some(false));
                    r.new = None;
                    r.actions.push("rm new".into());
                    Ok(vec![])
                }
                ["container", "start", OLD] => {
                    assert!(r.new.is_none());
                    r.old = Some(true);
                    r.actions.push("start old".into());
                    Ok(vec![])
                }
                ["container", "rm", OLD] => {
                    assert_eq!(r.old, Some(false));
                    let current = &Store::snapshot(&path)?[0];
                    if current.layout3() && current.removal.is_none() && !current.missing_receipt() {
                        assert_eq!(r.new, Some(true));
                    }
                    if r.fault == Fault::BeforeRemove {
                        return Err("interrupted before removal".into());
                    }
                    r.old = None;
                    r.actions.push("rm old".into());
                    if r.fault == Fault::FinalRemove {
                        return Err("lost removal reply".into());
                    }
                    Ok(vec![])
                }
                ["container", "rename", NEW, name] if *name == old.record.volume => {
                    assert!(r.old.is_none() && r.new.is_some() && !r.renamed);
                    r.renamed = true;
                    r.actions.push("rename new".into());
                    Ok(vec![])
                }
                _ => panic!("unexpected Docker call: {args:?}"),
            }
        });
        Self { driver: Driver { root: root.path().into(), docker }, _root: root, request, image, runtime, proxy }
    }

    fn run(&self) -> Result<EnvironmentRecord, String> {
        self.driver.update_with(
            Target::open(&self.driver.root, &self.request.id)?,
            &self.request,
            &self.image,
            || Ok(b"core".to_vec()),
            |_| {},
        )
    }

    fn recovery(&self) -> Recover {
        let journal = self.saved().update.unwrap();
        Recover { id: self.request.id.clone(), expected_revision: 0, nonce: journal.nonce, candidate_digest: journal.digest }
    }

    fn recover(&self) -> Result<EnvironmentRecord, String> {
        self.driver.recover_update(Target::open(&self.driver.root, &self.request.id)?, &self.recovery(), |_| {})
    }

    fn interrupted(&self, point: &'static str) {
        CRASH_AT.with(|p| p.set(Some(point)));
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run())).is_err());
        CRASH_AT.with(|p| assert!(p.take().is_none(), "must reach the named checkpoint"));
    }

    fn actions(&self) -> Vec<String> {
        self.runtime.lock().unwrap().actions.clone()
    }

    fn saved(&self) -> Entry {
        Store::snapshot(&self.driver.root).unwrap().remove(0)
    }
}

#[test]
fn active_session_refuses_without_stop() {
    let f = Fixture::new(Fault::Busy);
    assert!(f.run().unwrap_err().contains("work is still running"));
    assert!(f.actions().is_empty() && f.saved().update.is_none());
}

#[test]
fn neither_preparation_nor_relay_starts_a_stopped_container() {
    let f = Fixture::new(Fault::None);
    f.runtime.lock().unwrap().old = Some(false);
    assert!(f.driver.prepare(&f.request.id, OLD, || Ok(())).unwrap_err().contains("stopped"));
    let relay = f.driver.relay_command(&f.request.id, OLD);
    // A retry can check the receipt while maintenance owns the target.
    let _locked = Target::open(&f.driver.root, &f.request.id).unwrap();
    assert!(matches!(relay.start::<()>(|_| panic!("stopped container")), Err(RelayError::Unavailable(why)) if why.contains("stopped")));
    assert!(f.actions().is_empty());
}

#[test]
fn attachment_cannot_follow_a_replacement_container() {
    let f = Fixture::new(Fault::None);
    assert!(f.driver.prepare(&f.request.id, NEW, || Ok(())).unwrap_err().contains("changed"));
    assert!(matches!(f.driver.relay_command(&f.request.id, NEW).start::<()>(|_| panic!("wrong container")), Err(RelayError::Changed)));
    assert!(f.actions().is_empty());
}

#[test]
fn terminal_checks_the_running_receipt_and_respects_the_maintenance_gate() {
    let f = Fixture::new(Fault::None);
    let id = &f.request.id;
    let refuse = |_: &str| -> Result<(), String> { panic!("terminal launch must be refused") };
    assert!(f.driver.with_terminal_target(id, NEW, refuse).unwrap_err().contains("changed"));
    let gate = Store::relay_gate(&f.driver.root, id, false).unwrap();
    assert!(f.driver.with_terminal_target(id, OLD, refuse).is_err());
    drop(gate);
    assert_eq!(f.driver.with_terminal_target(id, OLD, |id| Ok(id.to_owned())).unwrap(), OLD);
    f.runtime.lock().unwrap().old = Some(false);
    assert!(f.driver.with_terminal_target(id, OLD, refuse).unwrap_err().contains("stopped"));
    assert!(f.actions().is_empty());
}

#[test]
fn new_start_cannot_race_update() {
    let f = Fixture::new(Fault::None);
    f.driver
        .update_with(
            Target::open(&f.driver.root, &f.request.id).unwrap(),
            &f.request,
            &f.image,
            || {
                assert!(Store::open(&f.driver.root).is_ok());
                assert!(Target::open(&f.driver.root, &f.request.id).is_err());
                Ok(b"core".to_vec())
            },
            |step| {
                if matches!(step, Progress::Replacing) {
                    assert!(Store::open(&f.driver.root).is_ok());
                    assert!(Store::maintenance(&f.driver.root, &f.request.id).is_err());
                    // The per-target lock still excludes a competing start.
                    assert!(f.driver.prepare::<()>(&f.request.id, OLD, || panic!("must not admit a start")).is_err());
                }
            },
        )
        .unwrap();
    assert_eq!(f.actions(), ["stop old", "create new", "start new", "rm old", "rename new"]);
}

#[test]
fn old_crashed_stop_and_remove_use_a_disposable_inspector() {
    let f = Fixture::new(Fault::LostCore);
    let engine = Engine::new(&f.driver.docker).unwrap();
    stop_after(&engine, &f.saved(), || Ok(b"next core".to_vec()), || Ok(())).unwrap();
    assert_eq!(f.actions(), ["install named", "discard inspector"]);
}

#[test]
fn old_crashed_core_refuses_attach_but_allows_verified_coreless_refresh() {
    let f = Fixture::new(Fault::LostCore);
    assert!(matches!(f.driver.prepare(&f.request.id, OLD, || Ok(())), Err(e) if e.contains("needs an update")));
    assert!(matches!(f.driver.observe_entry(&f.saved(), true), Err(ObserveError::Control(e)) if e.contains("needs an update")));
    assert!(f.actions().is_empty());
    f.driver
        .update_with(Target::open(&f.driver.root, &f.request.id).unwrap(), &f.request, &f.image, || Ok(b"next core".to_vec()), |_| {})
        .unwrap();
    assert!(f.actions().iter().any(|a| a == "inspect stop"));
    assert_eq!(f.saved().seed_version, seed::VERSION);
    assert!(seed::environment_seed(&f.saved()));
    assert!(seed::has_this_builds_core(&f.saved()), "else the same update is offered again");
    f.driver.prepare(&f.request.id, NEW, || Ok(())).unwrap();
}

/// An older Luna finished an update of this build: the core stays, the record
/// of who put it in does not, and the offer that makes has to end.
#[test]
fn an_offer_for_the_record_alone_writes_it_and_replaces_nothing() {
    let f = Fixture::new(Fault::LostCore);
    for left in [None, Some("another build's")] {
        let mut store = Store::open(&f.driver.root).unwrap();
        let entry = &mut store.entries[0];
        entry.seed_version = seed::VERSION;
        entry.extra = seed::capabilities(&entry.core_hash);
        entry.extra.remove("core_build").unwrap();
        entry.extra.extend(left.map(|mark| ("core_build".to_owned(), mark.into())));
        store.save().unwrap();
        drop(store);
        assert!(settings_row(f.saved(), true).needs_core_refresh);
        assert_eq!(f.run().unwrap().container_id.as_deref(), Some(OLD));
        assert!(!settings_row(f.saved(), true).needs_core_refresh);
        assert!(f.actions().is_empty() && f.saved().update.is_none());
        assert!(f.run().unwrap_err().contains("no newer"), "nothing is left to do");
    }
}

#[test]
fn failed_control_inspection_neither_downgrades_nor_journals_an_unconfirmed_stop() {
    let f = Fixture::new(Fault::None);
    let mut store = Store::open(&f.driver.root).unwrap();
    store.entries[0].control = true;
    store.save().unwrap();
    drop(store);
    assert!(f.run().unwrap_err().contains("inspection interrupted"));
    assert!(f.actions().is_empty());
    assert!(f.saved().update.is_none());
}

#[test]
fn unreachable_core_is_not_assumed_idle() {
    let f = Fixture::new(Fault::Unreachable);
    assert!(f.run().unwrap_err().contains("no trusted guest core"));
    assert!(f.actions().is_empty());
}

#[test]
fn foreign_replacement_is_untouched() {
    let f = Fixture::new(Fault::Foreign);
    assert!(f.run().is_err());
    assert!(f.actions().is_empty() && f.saved().update.is_none());
    let f = Fixture::new(Fault::ForeignCandidate);
    f.runtime.lock().unwrap().new = Some(false);
    assert!(f.run().unwrap_err().contains("recovery"));
    assert_eq!(f.actions(), ["stop old"]);
    assert_eq!(f.saved().update.unwrap().phase, Phase::Creating);
    assert!(f.run().is_err());
    assert_eq!(f.actions(), ["stop old"]);
}

#[test]
fn volume_survives_each_failure_phase() {
    for fault in [
        Fault::Busy,
        Fault::Unreachable,
        Fault::Foreign,
        Fault::ChangedVolume,
        Fault::Create,
        Fault::Start,
        Fault::Welcome,
        Fault::FinalRemove,
    ] {
        let f = Fixture::new(fault);
        let initial = f.saved();
        assert!(f.run().is_err(), "{fault:?}");
        let saved = f.saved();
        assert_eq!(saved.volume_created, initial.volume_created, "{fault:?}");
        assert_eq!(saved.record.volume, initial.record.volume, "{fault:?}");
        assert_eq!(saved.sidecar.as_ref().unwrap().work_created, initial.sidecar.as_ref().unwrap().work_created, "{fault:?}");
        assert!(f.proxy.lock().unwrap().has_projects(&saved));
    }
}

#[test]
fn retry_after_crash_converges() {
    let f = Fixture::new(Fault::FinalRemove);
    assert!(f.run().unwrap_err().contains("lost removal reply"));
    assert_eq!(f.saved().update.unwrap().phase, Phase::Verified);
    assert_eq!(f.recover().unwrap().container_id.as_deref(), Some(NEW));
    assert!(f.saved().update.is_none());
    assert_eq!(f.actions(), ["stop old", "create new", "start new", "rm old", "rename new"]);
}

#[test]
fn failed_handshake_restores_old_container() {
    let f = Fixture::new(Fault::Welcome);
    assert!(f.run().unwrap_err().contains("replacement relay did not match"));
    assert_eq!(f.actions(), ["stop old", "create new", "start new", "stop new", "rm new", "start old"]);
    assert_eq!(f.saved().record.container_id.as_deref(), Some(OLD));
    assert!(f.saved().update.is_none());
}

#[test]
fn rollback_does_not_stop_a_candidate_running_unknown_work() {
    let f = Fixture::new(Fault::UnknownProcess);
    assert!(f.run().unwrap_err().contains("unverified process"));
    assert_eq!(f.actions(), ["stop old", "create new", "start new"]);
    assert_eq!(f.saved().update.unwrap().phase, Phase::Probing);
}

#[test]
fn interruption_around_initial_journal_publication_converges() {
    let before = Fixture::new(Fault::None);
    before.interrupted("before-journal");
    assert!(before.saved().update.is_none() && before.actions().is_empty());
    before.run().unwrap();

    let after = Fixture::new(Fault::None);
    after.interrupted("after-journal");
    assert_eq!(after.saved().update.unwrap().phase, Phase::Planned);
    assert_eq!(after.recover().unwrap().container_id.as_deref(), Some(OLD));
    assert!(after.saved().update.is_none() && after.actions().is_empty());

    let receipt_published = Fixture::new(Fault::None);
    receipt_published.interrupted("after-create");
    let journal = receipt_published.saved().update.unwrap();
    assert_eq!(journal.phase, Phase::Probing);
    assert_eq!(journal.candidate.as_deref(), Some(NEW));
    assert_eq!(receipt_published.recover().unwrap().container_id.as_deref(), Some(OLD));
    assert!(receipt_published.saved().update.is_none());
    assert_eq!(receipt_published.actions(), ["stop old", "create new", "rm new", "start old"]);
}

#[test]
fn interruption_after_rollback_restart_does_not_stop_the_original_again() {
    let f = Fixture::new(Fault::Welcome);
    f.interrupted("after-rollback-start");
    assert_eq!(f.saved().update.unwrap().phase, Phase::RollingBack);
    assert_eq!(f.runtime.lock().unwrap().old, Some(true));
    let actions = f.actions();
    assert_eq!(actions, ["stop old", "create new", "start new", "stop new", "rm new", "start old"]);
    assert_eq!(f.recover().unwrap().container_id.as_deref(), Some(OLD));
    assert!(f.saved().update.is_none());
    assert_eq!(f.actions(), actions);
}

/// What a last write that never succeeds leaves behind can be finished later.
/// The write is refused here before it is tried (`NO_REPLACE`), so nothing
/// waits: that Luna tries again while a program holds the file is store.rs's
/// `a_registry_a_program_holds_open_is_written_once_it_lets_go`, on Windows.
#[test]
fn a_rollback_whose_last_write_fails_is_finished_later() {
    let f = Fixture::new(Fault::Welcome);
    let initial = f.saved();
    UNWRITABLE_FROM.set(Some("after-rollback-start"));
    let why = f.run().unwrap_err();
    crate::environments::store::NO_REPLACE.set(false);
    assert!(why.contains("Recovery is required: ") && !why.contains(".."), "{why}");

    // The original runs again and its receipt stands; only the journal is left.
    let left = f.saved();
    assert_eq!(left.update.as_ref().unwrap().phase, Phase::RollingBack);
    assert_eq!((&left.record.container_id, &left.volume_created), (&initial.record.container_id, &initial.volume_created));
    assert_eq!(f.runtime.lock().unwrap().old, Some(true));
    let actions = f.actions();
    assert_eq!(f.recover().unwrap().container_id.as_deref(), Some(OLD));
    assert!(f.saved().update.is_none());
    assert_eq!(f.actions(), actions, "nothing is done in Docker a second time");
}

/// The guest refused the stop, and neither that nor the end of the update
/// could be written: the original never stopped, so finishing the update only
/// drops its journal.
#[test]
fn a_refused_stop_that_could_not_be_noted_is_finished_later() {
    let f = Fixture::new(Fault::BusyUnwritable);
    let why = f.run().unwrap_err();
    crate::environments::store::NO_REPLACE.set(false);
    assert!(why.contains("work is still running. Recovery is required: "), "{why}");
    let left = f.saved().update.unwrap();
    assert!(left.phase == Phase::Stopping && left.candidate.is_none());

    assert_eq!(f.recover().unwrap().container_id.as_deref(), Some(OLD));
    assert!(f.saved().update.is_none() && f.actions().is_empty());
    assert_eq!(f.runtime.lock().unwrap().old, Some(true));
}

/// The stop was under way when Luna went: what stops while the recovery looks
/// was running before, so it is started again.
#[test]
fn an_original_that_stops_during_the_recovery_is_started_again() {
    let f = Fixture::new(Fault::None);
    f.interrupted("after-stop");
    f.runtime.lock().unwrap().old = Some(true);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            f.runtime.lock().unwrap().old = Some(false);
        });
        assert_eq!(f.recover().unwrap().container_id.as_deref(), Some(OLD));
    });
    assert!(f.saved().update.is_none());
    assert_eq!(f.actions(), ["stop old", "start old"]);
}

/// A container that is not the original is not taken for one that still runs.
#[test]
fn a_recovery_of_an_unconfirmed_stop_checks_whose_container_runs() {
    let f = Fixture::new(Fault::None);
    f.interrupted("after-stop");
    {
        let mut r = f.runtime.lock().unwrap();
        (r.old, r.fault) = (Some(true), Fault::WrongLabels);
    }
    assert!(f.recover().is_err());
    assert_eq!(f.saved().update.unwrap().phase, Phase::Stopping);
    assert_eq!(f.actions(), ["stop old"]);
}

#[test]
fn an_error_ends_with_one_period_before_what_follows() {
    for why in ["It failed", "It failed.", "It failed.\n"] {
        assert_eq!(sentence(why), "It failed.");
    }
}

#[test]
fn rollback_restart_without_a_candidate_receipt_also_converges() {
    let f = Fixture::new(Fault::None);
    f.interrupted("after-stop");
    let journal = f.saved().update.unwrap();
    assert_eq!(journal.phase, Phase::Stopping);
    assert!(journal.candidate.is_none());

    CRASH_AT.with(|p| p.set(Some("after-rollback-start")));
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.recover())).is_err());
    CRASH_AT.with(|p| assert!(p.take().is_none()));
    assert_eq!(f.saved().update.unwrap().phase, Phase::RollingBack);
    assert_eq!(f.recover().unwrap().container_id.as_deref(), Some(OLD));
    assert!(f.saved().update.is_none());
    assert_eq!(f.actions(), ["stop old", "start old"]);
}

#[test]
fn stale_update_and_stale_recover_cannot_finish_another_offer() {
    let f = Fixture::new(Fault::BeforeRemove);
    assert!(f.run().is_err());
    let stale = f.recovery();
    let mut store = Store::open(&f.driver.root).unwrap();
    let journal = store.entries[0].update.as_mut().unwrap();
    assert_eq!(journal.phase, Phase::Verified);
    journal.digest = format!("sha256:{}", "7".repeat(64));
    journal.nonce = "3".repeat(32);
    store.save().unwrap();
    drop(store);

    let actions = f.actions();
    assert!(f
        .driver
        .update(Target::open(&f.driver.root, &f.request.id).unwrap(), &f.request, |_| {})
        .unwrap_err()
        .contains("broke off before"));
    assert!(f.run().unwrap_err().contains("broke off before"));
    assert!(f
        .driver
        .recover_update(Target::open(&f.driver.root, &f.request.id).unwrap(), &stale, |_| {})
        .unwrap_err()
        .contains("update changed meanwhile"));
    let mut wrong_digest = f.recovery();
    wrong_digest.candidate_digest = stale.candidate_digest;
    assert!(f
        .driver
        .recover_update(Target::open(&f.driver.root, &f.request.id).unwrap(), &wrong_digest, |_| {})
        .unwrap_err()
        .contains("update changed meanwhile"));
    assert_eq!(f.actions(), actions);
    assert!(!actions.contains(&"rm old".into()));
}

#[test]
fn interruption_after_rename_revalidates_the_canonical_receipt() {
    let f = Fixture::new(Fault::None);
    f.interrupted("after-rename");
    assert_eq!(f.saved().update.unwrap().phase, Phase::Renaming);
    assert_eq!(f.recover().unwrap().container_id.as_deref(), Some(NEW));
    assert!(f.saved().update.is_none() && f.saved().slot.is_none());
    assert_eq!(f.actions(), ["stop old", "create new", "start new", "rm old", "rename new"]);
}

#[test]
fn occupied_canonical_name_is_not_touched_or_adopted() {
    let f = Fixture::new(Fault::Occupied);
    assert!(f.run().unwrap_err().contains("canonical environment container name is occupied"));
    assert_eq!(f.saved().update.unwrap().phase, Phase::Renaming);
    let actions = f.actions();
    assert!(f.recover().unwrap_err().contains("canonical environment container name is occupied"));
    assert_eq!(f.actions(), actions);
    assert_eq!(actions, ["stop old", "create new", "start new", "rm old"]);
    f.runtime.lock().unwrap().fault = Fault::None;
    f.recover().unwrap();
    assert!(f.saved().update.is_none() && f.saved().slot.is_none());
}

#[test]
fn old_guest_or_installer_cannot_enter_maintenance() {
    for (fault, why) in [(Fault::OldGuest, "Remove this environment"), (Fault::OldInstaller, "does not declare installer contract 1")] {
        let f = Fixture::new(fault);
        assert!(f.run().unwrap_err().contains(why));
        assert!(f.actions().is_empty() && f.saved().update.is_none());
    }
    let mut f = Fixture::new(Fault::None);
    f.image.installer_contract = 0;
    assert!(f.run().unwrap_err().contains("does not advertise installer contract 1"));
    assert!(f.actions().is_empty() && f.saved().update.is_none());
}

#[test]
fn older_guest_refuses_same_digest_core_refresh() {
    let mut f = Fixture::new(Fault::OldGuest);
    f.image.digest.clone_from(&f.request.expected_digest);
    f.image.image_version = f.saved().record.image_version;
    f.request.offered_digest.clone_from(&f.image.digest);
    assert!(f
        .driver
        .update_with(Target::open(&f.driver.root, &f.request.id).unwrap(), &f.request, &f.image, || Ok(b"next core".to_vec()), |_| {})
        .unwrap_err()
        .contains("Remove this environment"));
    assert!(f.actions().is_empty() && f.saved().update.is_none());
}

#[test]
fn unreadable_root_keeps_the_original_and_rolls_back() {
    let f = Fixture::new(Fault::Readback);
    assert!(f.run().unwrap_err().contains("cannot read its own accounts and work directory"));
    assert_eq!(f.saved().record.container_id.as_deref(), Some(OLD));
    assert!(f.saved().update.is_none());
    assert_eq!(f.actions(), ["stop old", "create new", "start new", "stop new", "rm new", "start old"]);
}

impl Fixture {
    fn intent(&self, action: Action) -> lifecycle::Request {
        let e = self.saved();
        lifecycle::Request {
            id: e.record.id.clone(),
            expected_revision: 0,
            fingerprint: lifecycle::fingerprint(&e),
            discard_library: false,
            confirmed_volume: matches!(action, Action::Remove | Action::Forget).then_some(e.record.volume),
        }
    }

    fn lifecycle(&self, action: Action, request: &lifecycle::Request) -> Result<(), String> {
        lifecycle::apply(Target::open(&self.driver.root, &request.id)?, || Ok(&self.driver.docker), action, request, &|_| {}).map(drop)
    }

    fn act(&self, action: Action) -> Result<(), String> {
        self.lifecycle(action, &self.intent(action))
    }

    fn edit(&self, change: impl FnOnce(&mut Entry)) {
        let mut store = Store::open(&self.driver.root).unwrap();
        change(&mut store.entries[0]);
        store.save().unwrap();
    }
}

#[test]
fn lifecycle_rechecks_each_receipt_before_removal() {
    for fault in [
        Fault::Offline,
        Fault::OtherEngine,
        Fault::Foreign,
        Fault::WrongLabels,
        Fault::WrongMount,
        Fault::Busy,
        Fault::Unreachable,
        Fault::OldGuest,
        Fault::BadHash,
        Fault::ChangedVolume,
    ] {
        let f = Fixture::new(fault);
        if fault == Fault::ChangedVolume {
            f.runtime.lock().unwrap().old = Some(false);
        }
        assert!(f.act(Action::Remove).is_err(), "{fault:?}");
        assert!(f.saved().removal.is_none());
        assert!(f.actions().is_empty());
    }
}

#[test]
fn lifecycle_start_requires_a_matching_core_and_stop_is_idempotent() {
    for fault in [Fault::None, Fault::Welcome, Fault::BadHash] {
        let f = Fixture::new(fault);
        f.runtime.lock().unwrap().old = Some(false);
        f.act(Action::Stop).unwrap();
        let result = f.act(Action::Start);
        if fault == Fault::None {
            result.unwrap();
            f.act(Action::Stop).unwrap();
            f.act(Action::Stop).unwrap();
            assert_eq!(f.actions(), ["start old", "stop old"]);
        } else {
            assert!(result.unwrap_err().contains("running"));
            assert_eq!(f.actions(), ["start old"]);
        }
    }
}

#[test]
fn lifecycle_removal_resumes_only_with_fresh_confirmation() {
    for point in [
        "before-removal-journal",
        "removing-containers",
        "removed-container",
        "before-volume-journal",
        "removing-volume",
        "removed-volume",
        "before-registry-removal",
    ] {
        let f = Fixture::new(Fault::None);
        let request = f.intent(Action::Remove);
        CRASH_AT.with(|p| p.set(Some(point)));
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.lifecycle(Action::Remove, &request))).is_err());
        CRASH_AT.with(|p| assert!(p.take().is_none()));
        if point != "before-removal-journal" {
            assert!(f.lifecycle(Action::Remove, &request).is_err());
            assert!(f.act(Action::Start).is_err());
            assert!(f.act(Action::Stop).is_err());
            assert!(f.run().is_err());
        }
        f.act(Action::Remove).unwrap();
        assert_eq!(f.actions(), ["stop old", "rm old", "rm volume"]);
        assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
    }
}

#[test]
fn lifecycle_lost_replies_and_in_use_volumes_wait_for_the_operator() {
    for fault in [Fault::FinalRemove, Fault::LostVolume, Fault::InUse] {
        let f = Fixture::new(fault);
        assert!(f.act(Action::Remove).is_err());
        assert!(f.saved().removal.is_some());
        f.runtime.lock().unwrap().fault = Fault::None;
        f.act(Action::Remove).unwrap();
        assert_eq!(f.actions(), ["stop old", "rm old", "rm volume"]);
    }
}

#[test]
fn lifecycle_confirmation_locks_and_journals_are_exclusive() {
    let f = Fixture::new(Fault::None);
    let mut request = f.intent(Action::Remove);
    let lock = Store::maintenance(&f.driver.root, &request.id).unwrap();
    assert!(f.lifecycle(Action::Remove, &request).is_err());
    drop(lock);
    let store = Store::open(&f.driver.root).unwrap();
    assert!(f.lifecycle(Action::Remove, &request).is_err());
    drop(store);
    request.confirmed_volume = None;
    assert!(f.lifecycle(Action::Remove, &request).is_err());
    request.confirmed_volume = Some("other".into());
    assert!(f.lifecycle(Action::Remove, &request).is_err());
    assert!(f.act(Action::Forget).is_err());
    f.interrupted("after-journal");
    assert!(f.act(Action::Remove).is_err());
    assert!(f.actions().is_empty());
}

#[test]
fn missing_original_during_probe_preserves_the_candidate_and_records_recovery() {
    let f = Fixture::new(Fault::None);
    f.interrupted("failed-handshake");
    let before = f.actions();
    assert_eq!(f.saved().update.unwrap().phase, Phase::Probing);
    f.runtime.lock().unwrap().old = None;
    assert!(f.recover().unwrap_err().contains(NEW));
    let saved = f.saved();
    assert_eq!(saved.recovery_reason, Some(RecoveryReason::MissingUpdateOriginal));
    assert!(saved.missing_receipt());
    assert_eq!(saved.update.unwrap().candidate.as_deref(), Some(NEW));
    assert!(f.act(Action::Forget).is_err());
    assert!(f.saved().missing_receipt());
    assert_eq!(f.actions(), before);
    let r = f.runtime.lock().unwrap();
    assert_eq!(r.new, Some(true));
    assert!(r.volume);
}

#[test]
fn remove_after_verified_cutover_accepts_an_absent_original() {
    for point in ["after-remove", "after-rename"] {
        let f = Fixture::new(Fault::None);
        f.interrupted(point);
        f.runtime.lock().unwrap().new = Some(false);
        f.edit(|e| {
            e.recovery = true;
            e.recovery_reason = Some(RecoveryReason::MissingSidecarReceipt);
        });
        let mut request = f.intent(Action::Remove);
        request.discard_library = true;
        f.lifecycle(Action::Remove, &request).unwrap();
        assert!(f.actions().ends_with(&["rm new".into(), "rm volume".into()]));
        assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
    }
}

#[test]
fn removing_unrecorded_creates_checks_name_and_labels_and_reports_pins() {
    for (seed, fault) in [(true, Fault::None), (false, Fault::None), (false, Fault::WrongLabels), (false, Fault::InUse)] {
        let f = Fixture::new(fault);
        f.edit(|e| {
            e.ready = false;
            e.seed_removed = false;
            e.seeded = !seed;
            if seed {
                let sidecar = e.sidecar.as_mut().unwrap();
                sidecar.volumes.clear();
                sidecar.network = None;
            }
            e.seed_id = (!seed).then(|| FOREIGN.into());
            e.record.container_id = None;
            e.recovery = true;
            e.recovery_reason = Some(if seed { RecoveryReason::MissingSeedReceipt } else { RecoveryReason::MissingContainerReceipt });
        });
        {
            let mut r = f.runtime.lock().unwrap();
            r.seed = seed.then_some(false);
            r.old = (!seed).then_some(false);
        }
        let request = f.intent(Action::Remove);
        let outcome = lifecycle::apply(
            Target::open(&f.driver.root, &request.id).unwrap(),
            || Ok(&f.driver.docker),
            Action::Remove,
            &request,
            &|_| {},
        );
        if fault == Fault::InUse {
            // An error alone does not establish a remaining volume user.
            assert!(outcome.is_err());
            assert!(f.saved().missing_receipt());
            continue;
        }
        let notice = outcome.unwrap();
        if fault == Fault::WrongLabels {
            assert!(f.actions().is_empty());
            let notice = notice.unwrap();
            assert!(notice.contains("alias/child"), "{notice}");
            let name = request.confirmed_volume.unwrap();
            for expected in [format!("container {name} ({OLD})"), format!("volume {name} in use"), "sign-ins".into()] {
                assert!(notice.contains(&expected), "{notice}");
            }
        } else {
            assert!(notice.is_none());
            assert_eq!(f.actions(), [if seed { "rm seed" } else { "rm old" }, "rm volume"]);
        }
        assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
    }
}

#[test]
fn lifecycle_partial_creation_and_forget() {
    let f = Fixture::new(Fault::None);
    f.edit(|e| {
        e.ready = false;
        e.seed_removed = false;
        e.seed_id = Some(FOREIGN.into());
    });
    f.runtime.lock().unwrap().seed = Some(true);
    assert!(f.act(Action::Remove).is_err());
    f.runtime.lock().unwrap().seed = Some(false);
    assert!(f.act(Action::Remove).is_err());
    assert!(f.actions().is_empty());
    f.runtime.lock().unwrap().old = Some(false);
    f.act(Action::Remove).unwrap();
    assert_eq!(f.actions(), ["rm seed", "rm old", "rm volume"]);

    let f = Fixture::new(Fault::None);
    f.edit(|e| e.recovery = true);
    assert!(f.act(Action::Remove).is_err());
    assert!(f.act(Action::Forget).is_err());
    f.edit(|e| e.recovery_reason = Some(RecoveryReason::MissingContainerReceipt));
    assert!(f.act(Action::Forget).is_err());
    f.edit(|e| {
        e.ready = false;
        e.seed_removed = false;
        e.record.container_id = None;
    });
    let missing = f.intent(Action::Forget);
    for reason in [None, Some(RecoveryReason::WrongVolume), Some(RecoveryReason::ReplacedVolume), Some(RecoveryReason::NameConflict)] {
        f.edit(|e| e.recovery_reason = reason);
        assert!(f.act(Action::Forget).is_err());
        assert!(f.lifecycle(Action::Forget, &missing).unwrap_err().contains("confirmation changed"));
    }
    f.edit(|e| e.recovery_reason = Some(RecoveryReason::MissingContainerReceipt));
    f.runtime.lock().unwrap().fault = Fault::Offline;
    assert!(f.act(Action::Forget).is_err());
    assert!(f.saved().missing_receipt());
    {
        let mut r = f.runtime.lock().unwrap();
        r.fault = Fault::None;
        r.old = None;
    }
    f.act(Action::Remove).unwrap();
    assert_eq!(f.actions(), ["rm volume"]);
    assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
}

#[test]
fn lifecycle_forget_without_a_volume_checkpoint_can_finish_offline() {
    let f = Fixture::new(Fault::None);
    f.edit(|e| {
        *e = current_fixture("work");
        e.recovery = true;
        e.recovery_reason = Some(RecoveryReason::WrongVolume);
        e.volume_created = Some(verify_volume(e, &volume(e)).unwrap());
    });
    assert_eq!(settings_row(f.saved(), true).provisioning, Some(Provisioning::WrongVolume));
    assert!(f.act(Action::Forget).is_err());

    f.edit(|e| e.volume_created = None);
    for reason in [None, Some(RecoveryReason::ReplacedVolume), Some(RecoveryReason::NameConflict)] {
        f.edit(|e| e.recovery_reason = reason);
        assert_ne!(settings_row(f.saved(), true).provisioning, Some(Provisioning::MissingReceipt));
        assert!(f.act(Action::Forget).is_err());
    }
    f.edit(|e| e.recovery_reason = Some(RecoveryReason::WrongVolume));
    assert_eq!(settings_row(f.saved(), true).provisioning, Some(Provisioning::MissingReceipt));
    {
        let mut runtime = f.runtime.lock().unwrap();
        runtime.old = None;
        runtime.fault = Fault::Offline;
    }
    assert_eq!(lifecycle::status(&None, &f.saved(), true), ("Engine unavailable", false, true));
    f.act(Action::Forget).unwrap();
    assert!(f.actions().is_empty());
    assert!(f.runtime.lock().unwrap().volume);
    assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
}

#[test]
fn lifecycle_removes_the_local_list_before_retiring_the_row_without_a_window() {
    for (action, fault) in [(Action::Remove, Fault::None), (Action::Forget, Fault::ChangedVolume)] {
        let f = Fixture::new(fault);
        if action == Action::Forget {
            f.runtime.lock().unwrap().old = Some(false);
            removal_journal(&f);
        }
        let dir = f.driver.root.join(crate::native::state_file::DIR).join(format!("environment-{}", f.request.id.as_str()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("chats.json"), "guest").unwrap();
        f.act(action).unwrap();
        assert!(!dir.exists());
        assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
    }
}

#[test]
fn lifecycle_forget_rechecks_the_other_engine_and_never_mutates_docker() {
    let mut f = Fixture::new(Fault::OtherEngine);
    let entry = f.saved();
    let request = f.intent(Action::Forget);
    let probe = Some(Engine::new(&f.driver.docker).unwrap());
    assert_eq!(lifecycle::status(&probe, &entry, true), ("Different Docker engine", false, true));
    assert_eq!(lifecycle::status(&None, &entry, true), ("Engine unavailable", false, false));

    // The Settings snapshot still names a different engine. Neither a
    // failed probe nor a switch back can authorize the pending confirmation.
    for fault in [Fault::Offline, Fault::None] {
        f.runtime.lock().unwrap().fault = fault;
        assert!(f.lifecycle(Action::Forget, &request).is_err());
        assert_eq!(f.saved().record.id, entry.record.id);
    }
    assert!(f.actions().is_empty());
    f.driver.docker = Docker::scripted(|_| Ok(engine_fixture("").to_string().into_bytes()));
    assert!(f.lifecycle(Action::Forget, &request).is_err());
    f.driver.docker = Docker::scripted(|args| {
        assert_eq!(args[0], "info");
        Ok(engine_fixture("other-desktop").to_string().into_bytes())
    });
    f.lifecycle(Action::Forget, &request).unwrap();
    assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
}

#[test]
fn lifecycle_old_guest_and_stale_fingerprint_are_rejected_before_docker() {
    let mut f = Fixture::new(Fault::OldGuest);
    f.runtime.lock().unwrap().old = Some(false);
    f.driver.docker = Docker::scripted(|args| panic!("unexpected call {args:?}"));
    assert!(f.act(Action::Start).unwrap_err().contains("Remove"));
    for action in [Action::Start, Action::Stop, Action::Remove, Action::Forget] {
        let mut stale = f.intent(action);
        stale.fingerprint = "0".repeat(64);
        assert!(f.lifecycle(action, &stale).unwrap_err().contains("confirmation changed"));
    }
    assert!(f.actions().is_empty());
}

#[test]
fn attach_prepares_while_a_status_read_is_in_docker() {
    let f = Fixture::new(Fault::None);
    let id = &f.request.id;
    let (entered, waiting) = std::sync::mpsc::channel();
    let (finish, held) = std::sync::mpsc::channel();
    let held = Mutex::new(held);
    let probe = (
        Driver {
            root: f.driver.root.clone(),
            docker: Docker::scripted(move |_| {
                entered.send(()).unwrap();
                held.lock().unwrap().recv_timeout(Duration::from_secs(8)).unwrap();
                Err("status reader timed out".into())
            }),
        },
        "fixture".into(),
    );
    std::thread::scope(|scope| {
        let status = scope.spawn(|| Driver::update_rows(Some(&probe), true, Some(id)));
        waiting.recv_timeout(Duration::from_secs(3)).unwrap();
        let attached = f.driver.prepare(id, OLD, || Ok(()));
        finish.send(()).unwrap();
        assert!(attached.is_ok(), "{attached:?}");
        assert_eq!(status.join().unwrap().unwrap()[0].status, "Engine unavailable");
    });
}

#[test]
fn lifecycle_status_checks_the_same_resources_as_removal() {
    use crate::environments::store::{Removal, RemovalPhase};
    for (case, fault, expected) in [
        ("running", Fault::None, ("Running", true, false)),
        ("old", Fault::OldGuest, ("Running", false, false)),
        ("stopped", Fault::None, ("Stopped", true, false)),
        ("absent", Fault::None, ("Needs recovery", true, false)),
        ("occupied", Fault::Occupied, ("Docker resources could not be verified. Retry.", false, false)),
        ("changed", Fault::ChangedVolume, ("Docker resources could not be verified. Retry.", false, false)),
        ("foreign", Fault::Foreign, ("Docker resources could not be verified. Retry.", false, false)),
        ("partial", Fault::None, ("Needs recovery", true, false)),
        ("containers", Fault::None, ("Needs recovery", true, false)),
        ("volume", Fault::None, ("Needs recovery", true, false)),
        ("receipt", Fault::None, ("Needs recovery", true, false)),
        ("replaced", Fault::None, ("Needs recovery", false, false)),
        ("offline", Fault::Offline, ("Engine unavailable", false, false)),
    ] {
        let f = Fixture::new(fault);
        let mut e = f.saved();
        {
            let mut r = f.runtime.lock().unwrap();
            match case {
                "stopped" | "changed" => r.old = Some(false),
                "absent" | "occupied" => r.old = None,
                "partial" | "receipt" => {
                    e.ready = false;
                    e.seed_removed = false;
                    e.record.container_id = None;
                    r.old = None;
                    if case == "receipt" {
                        e.recovery = true;
                        e.recovery_reason = Some(RecoveryReason::MissingContainerReceipt);
                    }
                }
                "containers" | "volume" => {
                    let phase = if case == "volume" {
                        r.old = None;
                        RemovalPhase::RemovingVolume
                    } else {
                        r.old = Some(false);
                        RemovalPhase::RemovingContainers
                    };
                    e.removal = Some(Removal { extra: Default::default(), nonce: "1".repeat(32), phase });
                }
                "replaced" => {
                    e.recovery = true;
                    e.recovery_reason = Some(RecoveryReason::ReplacedVolume);
                }
                _ => {}
            }
        }
        let engine = Some(Engine { docker: &f.driver.docker, id: e.record.engine_id.clone() });
        assert_eq!(lifecycle::status(&engine, &e, true), expected, "{case}");
        assert!(f.actions().is_empty());
        if case == "absent" {
            f.act(Action::Remove).unwrap();
            assert_eq!(f.actions(), ["rm volume"]);
        }
        if case == "occupied" {
            assert!(f.act(Action::Remove).is_err());
            assert!(f.actions().is_empty());
        }
    }
}

#[test]
fn lifecycle_updates_and_removals_go_on_with_a_registry_that_is_full() {
    use crate::environments::store::FULL_AT;
    let full = || {
        let f = Fixture::new(Fault::None);
        let registry = f.driver.root.join(DIRECTORY).join("registry.json");
        let mut store = Store::open(&f.driver.root).unwrap();
        let mut filler = entry("other");
        filler.record.engine_id = "x".repeat(1 << 19);
        store.entries.push(filler);
        store.save().unwrap();
        let size = std::fs::metadata(&registry).unwrap().len();
        store.entries[1].record.engine_id.push_str(&"x".repeat((FULL_AT - size) as usize));
        store.save_maintenance().unwrap();
        (f, registry)
    };
    let (f, _) = full();
    f.run().unwrap();
    assert_eq!(f.saved().record.image_digest, f.image.digest);
    let (f, registry) = full();
    f.runtime.lock().unwrap().old = Some(false);
    f.act(Action::Remove).unwrap();
    assert_eq!(Store::snapshot(&f.driver.root).unwrap().len(), 1);
    assert!(std::fs::metadata(&registry).unwrap().len() < FULL_AT);
}

#[test]
fn lifecycle_failed_journal_save_never_deletes_resources() {
    let f = Fixture::new(Fault::None);
    let mut store = Store::open(&f.driver.root).unwrap();
    let mut filler = entry("other");
    filler.record.engine_id = "x".repeat(1 << 19);
    store.entries.push(filler);
    store.save_maintenance().unwrap();
    let size = std::fs::metadata(f.driver.root.join(DIRECTORY).join("registry.json")).unwrap().len() as usize;
    store.entries[1].record.engine_id.push_str(&"x".repeat(crate::environments::store::MAX as usize - size));
    store.save_maintenance().unwrap();
    drop(store);
    f.runtime.lock().unwrap().old = Some(false);
    assert!(f.act(Action::Remove).unwrap_err().contains("registry is full"));
    assert!(f.saved().removal.is_none());
    assert!(f.actions().is_empty());
}

#[test]
fn lifecycle_empty_creation_requires_positive_absence() {
    let f = Fixture::new(Fault::None);
    f.edit(|e| {
        e.ready = false;
        e.seed_removed = false;
        e.seeded = false;
        e.record.container_id = None;
        e.seed_id = None;
        e.volume_created = None;
        e.sidecar = Some(crate::environments::store::Sidecar::new());
    });
    *f.proxy.lock().unwrap() = Default::default();
    assert!(f.act(Action::Remove).is_err());
    f.runtime.lock().unwrap().volume = false;
    assert!(f.act(Action::Remove).is_err());
    f.runtime.lock().unwrap().old = None;
    f.act(Action::Remove).unwrap();
    assert!(f.actions().is_empty());
}

#[test]
fn lifecycle_registry_refuses_conflicting_or_malformed_journals() {
    use crate::environments::store::{Removal, RemovalPhase};
    for case in ["update", "receipt", "nonce", "stamp"] {
        let f = Fixture::new(Fault::None);
        if case == "update" {
            f.interrupted("after-journal");
        }
        f.edit(|e| {
            e.recovery = case == "receipt";
            if case == "stamp" {
                e.volume_created = Some(String::new());
            }
            let nonce = if case == "nonce" { "bad".into() } else { "1".repeat(32) };
            e.removal = Some(Removal { extra: Default::default(), nonce, phase: RemovalPhase::RemovingContainers });
        });
        assert!(Store::snapshot(&f.driver.root).is_err());
    }
}

#[test]
fn candidate_conflict_allows_forget_or_recovery_after_manual_removal() {
    for forget in [false, true] {
        let f = Fixture::new(Fault::None);
        f.interrupted("before-candidate-receipt");
        f.runtime.lock().unwrap().fault = Fault::ForeignCandidate;
        let engine = Engine::new(&f.driver.docker).unwrap();
        {
            let mut store = Target::open(&f.driver.root, &f.request.id).unwrap();
            assert!(reconcile(&engine, &mut store).unwrap_err().contains("conflict"));
            assert!(store.entry.lost_candidate());
        }
        assert_eq!(f.actions(), ["stop old", "create new"]);
        let probe = Some(engine);
        assert!(lifecycle::status(&probe, &f.saved(), true).2);
        if forget {
            f.act(Action::Forget).unwrap();
            assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
            assert!(f.runtime.lock().unwrap().new.is_some());
        } else {
            {
                let mut r = f.runtime.lock().unwrap();
                r.fault = Fault::None;
                r.new = None;
            }
            let saved = f.saved();
            assert_eq!(lifecycle::status(&probe, &saved, true), ("Needs recovery", false, false));
            assert!(settings_row(saved, true).recovery.is_some());
            assert!(f.act(Action::Forget).is_err());
            let mut store = Target::open(&f.driver.root, &f.request.id).unwrap();
            reconcile(probe.as_ref().unwrap(), &mut store).unwrap();
            assert!(store.entry.update.is_none() && !store.entry.recovery);
        }
    }
}

#[test]
fn a_running_unrecorded_candidate_vetoes_idle_observation() {
    let f = Fixture::new(Fault::None);
    f.interrupted("before-candidate-receipt");
    let saved = f.saved();
    assert!(saved.update.as_ref().unwrap().candidate.is_none());
    let engine = Engine::new(&f.driver.docker).unwrap();
    f.runtime.lock().unwrap().new = Some(true);
    assert!(matches!(engine.running_receipt(&saved), Err(why) if why.contains("unrecorded update replacement is running")));
    assert!(f.driver.observe_entry(&saved, false).is_err());
    f.runtime.lock().unwrap().new = Some(false);
    assert!(engine.running_receipt(&saved).unwrap().is_none());
    assert_eq!(f.actions(), ["stop old", "create new"]);
}

#[test]
fn forget_checks_a_replaced_projects_volume_and_requires_a_stopped_guest() {
    let f = Fixture::new(Fault::None);
    let saved = f.saved();
    let probe = Some(Engine::new(&f.driver.docker).unwrap());
    f.proxy.lock().unwrap().replace_projects(&saved);
    assert!(!lifecycle::status(&probe, &saved, true).2);
    assert!(f.act(Action::Forget).is_err());
    {
        let mut r = f.runtime.lock().unwrap();
        r.old = Some(false);
        r.fault = Fault::WorkTimeout;
    }
    assert!(!lifecycle::status(&probe, &saved, true).2);
    assert!(f.act(Action::Forget).is_err());
    f.runtime.lock().unwrap().fault = Fault::None;
    assert!(lifecycle::status(&probe, &saved, true).2);
    f.act(Action::Forget).unwrap();
    assert!(f.actions().is_empty());
    assert!(f.proxy.lock().unwrap().has_projects(&saved));
}

#[test]
fn remove_keeps_the_original_library_when_a_replacement_receipt_was_lost() {
    let f = Fixture::new(Fault::None);
    f.interrupted("before-candidate-receipt");
    f.runtime.lock().unwrap().fault = Fault::ForeignCandidate;
    let engine = Engine::new(&f.driver.docker).unwrap();
    let mut store = Target::open(&f.driver.root, &f.request.id).unwrap();
    assert!(reconcile(&engine, &mut store).is_err());
    assert!(store.entry.lost_candidate() && store.entry.ready);
    drop(store);
    f.runtime.lock().unwrap().fault = Fault::ExportFailed;
    assert!(f.act(Action::Remove).unwrap_err().contains("without saving its Library edits"));
    assert!(f.runtime.lock().unwrap().volume);
    assert_eq!(f.actions(), ["stop old", "create new"]);
}

#[test]
fn older_volumes_require_a_successful_export_or_explicit_discard() {
    let f = Fixture::new(Fault::None);
    let mut e = f.saved();
    e.seed_version = 2;
    let engine = Engine::new(&f.driver.docker).unwrap();
    assert!(lifecycle::preserve_library(&engine, &e, || Err("no reader".into())).is_err());
    f.runtime.lock().unwrap().old = Some(false);
    lifecycle::preserve_library(&engine, &e, || Ok(b"verified".to_vec())).unwrap();
    let mut request = f.intent(Action::Stop);
    request.discard_library = true;
    assert!(f.lifecycle(Action::Stop, &request).is_err());
}

#[test]
fn legacy_environment_refuses_start_and_ui_attach_and_removes_verified_resources() {
    let f = Fixture::with_layout(Fault::None, true);
    let old = f.saved();
    let mut request = f.intent(Action::Remove);
    let engine = Engine::new(&f.driver.docker).unwrap();
    assert_eq!(lifecycle::status(&Some(engine), &old, true), ("Running", true, false));
    assert!(f.act(Action::Start).unwrap_err().contains("older Luna"));
    assert!(f.driver.prepare::<()>(&old.record.id, OLD, || panic!("legacy start")).unwrap_err().contains("older Luna"));
    assert!(f.driver.observe_entry(&old, true).unwrap().is_none());
    assert!(f.actions().is_empty());
    f.act(Action::Stop).unwrap();
    request.discard_library = true;
    f.lifecycle(Action::Remove, &request).unwrap();
    assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
    assert_eq!(f.actions(), ["stop old", "rm old", "rm volume"]);
}

#[test]
fn stopped_layout_two_environment_has_a_verified_stopped_status() {
    let mut entry = current_fixture("work");
    entry.sidecar.as_mut().unwrap().version = 2;
    entry.record.volume = entry.record.name.versioned("luna");
    let f = Fixture::with_entry(Fault::None, entry);
    f.runtime.lock().unwrap().old = Some(false);
    let old = f.saved();
    let engine = Engine::new(&f.driver.docker).unwrap();
    assert_eq!(lifecycle::status(&Some(engine), &old, true), ("Stopped", true, false));
    assert_eq!(lifecycle::status(&None, &old, false), ("Checking", false, false));
}

#[test]
fn legacy_lost_core_uses_only_the_temporary_stop_inspector() {
    let f = Fixture::with_layout(Fault::LostCore, true);
    let engine = Engine::new(&f.driver.docker).unwrap();
    stop_after(&engine, &f.saved(), || Ok(b"next core".to_vec()), || Ok(())).unwrap();
    assert_eq!(f.actions(), ["install named", "discard inspector"]);
}

#[test]
fn legacy_removal_rechecks_an_unrecorded_candidate_before_forgetting() {
    for fault in [Fault::None, Fault::ForeignCandidate, Fault::WrongCandidateLayout] {
        let f = Fixture::with_layout(Fault::None, true);
        f.edit(|e| {
            e.update = Some(Journal {
                extra: Default::default(),
                phase: Phase::Creating,
                was_running: true,
                nonce: "3".repeat(32),
                image_id: e.image_id.clone(),
                digest: e.record.image_digest.clone(),
                version: e.record.image_version + 1,
                core_hash: e.core_hash.clone(),
                candidate: None,
                control: true,
                seed_version: e.seed_version,
            });
        });
        {
            let mut r = f.runtime.lock().unwrap();
            r.old = Some(false);
            r.new = Some(false);
            r.fault = fault;
        }
        let mut request = f.intent(Action::Remove);
        request.discard_library = true;
        let result = f.lifecycle(Action::Remove, &request);
        if fault != Fault::None {
            assert!(result.unwrap_err().contains("remains"));
            assert!(f.saved().update.is_some());
            assert!(f.actions().is_empty());
        } else {
            result.unwrap();
            assert_eq!(f.actions(), ["rm new", "rm old", "rm volume"]);
        }
    }
}

#[test]
fn legacy_forget_requires_a_fresh_stopped_receipt_even_with_a_permanent_volume_mismatch() {
    let f = Fixture::with_layout(Fault::None, true);
    f.edit(|e| e.volume_created = Some("different recorded stamp".into()));
    let old = f.saved();
    let request = f.intent(Action::Forget);
    let engine = Some(Engine::new(&f.driver.docker).unwrap());
    f.runtime.lock().unwrap().old = Some(false);
    assert!(lifecycle::status(&engine, &old, true).2);

    for fault in [Fault::None, Fault::Paused, Fault::InspectTimeout, Fault::Offline] {
        {
            let mut r = f.runtime.lock().unwrap();
            r.old = Some(true);
            r.fault = fault;
        }
        assert!(!lifecycle::status(&engine, &old, true).2, "{fault:?}");
        assert!(f.lifecycle(Action::Forget, &request).is_err(), "{fault:?}");
        let saved = f.saved();
        assert_eq!(saved.record.container_id, old.record.container_id);
        assert!(f.driver.observe_entry(&saved, false).is_err());
        assert!(f.actions().is_empty());
    }

    {
        let mut r = f.runtime.lock().unwrap();
        r.old = Some(false);
        r.fault = Fault::None;
    }
    let notice =
        lifecycle::apply(Target::open(&f.driver.root, &request.id).unwrap(), || Ok(&f.driver.docker), Action::Forget, &request, &|_| {})
            .unwrap()
            .unwrap();
    assert!(notice.contains(OLD));
    assert!(notice.contains(&old.record.volume));
    assert!(f.actions().is_empty());
    assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
}

fn removal_journal(f: &Fixture) {
    use crate::environments::store::{Removal, RemovalPhase};
    f.edit(|e| {
        e.removal = Some(Removal { extra: Default::default(), nonce: "1".repeat(32), phase: RemovalPhase::RemovingContainers });
    });
}

#[test]
fn forget_after_journal_keeps_a_replacement_data_volume_and_docker_resources() {
    for original in [Some(false), None] {
        let f = Fixture::new(Fault::ChangedVolume);
        f.runtime.lock().unwrap().old = original;
        removal_journal(&f);
        let saved = f.saved();
        let status = lifecycle::status(&Some(Engine::new(&f.driver.docker).unwrap()), &saved, true);
        assert!(!status.1 && status.2);
        assert!(f.act(Action::Remove).is_err());
        f.act(Action::Forget).unwrap();
        assert!(f.actions().is_empty());
        assert!(f.runtime.lock().unwrap().volume);
        assert!(f.proxy.lock().unwrap().has_projects(&saved));
        assert!(Store::snapshot(&f.driver.root).unwrap().is_empty());
    }
}

/// What Docker says of the engine a replaced image is looked at on.
#[derive(Clone)]
struct Shelf {
    /// Id, image ID, image reference and the environment it belongs to.
    containers: Vec<(String, String, String, Option<String>)>,
    /// The environments the volumes there belong to.
    volumes: Vec<String>,
    names: Vec<String>,
    /// The call Docker fails.
    fails: Option<&'static str>,
    /// The person removed the image.
    gone: bool,
}

/// The registry after `old` was updated to another image, with what else is in
/// it: the update's own save notes the image it replaced.
fn updated(old: &Entry, others: &[Entry]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let mut store = Store::open(root.path()).unwrap();
    store.entries.push(old.clone());
    store.entries.extend_from_slice(others);
    store.save().unwrap();
    drop(store);
    let mut target = Target::open(root.path(), &old.record.id).unwrap();
    target.entry.record.image_digest = format!("sha256:{}", "9".repeat(64));
    target.entry.record.image_version += 1;
    target.entry.image_id = format!("sha256:{}", "8".repeat(64));
    target.save().unwrap();
    root
}

/// The images a look over `shelf` removes after that update.
fn replaced_on(shelf: &Shelf, old: &Entry, others: &[Entry]) -> Vec<String> {
    cleaned(shelf, old, updated(old, others).path())
}

fn cleaned(shelf: &Shelf, old: &Entry, root: &Path) -> Vec<String> {
    let removed = Arc::new(Mutex::new(Vec::new()));
    let (log, shelf, id, engine) = (removed.clone(), shelf.clone(), old.image_id.clone(), old.record.engine_id.clone());
    let docker = Docker::scripted(move |args| {
        if shelf.fails.is_some_and(|call| args.join(" ").starts_with(call)) {
            return Err("offline".into());
        }
        let text = |lines: Vec<String>| Ok(lines.join("\n").into_bytes());
        match args {
            ["info", ..] => Ok(engine_fixture(&engine).to_string().into_bytes()),
            ["container", "ls", "--all", "--quiet", "--no-trunc"] => text(shelf.containers.iter().map(|c| c.0.clone()).collect()),
            ["container", "inspect", "--format", _, ids @ ..] => text(
                shelf
                    .containers
                    .iter()
                    .filter(|c| ids.contains(&c.0.as_str()))
                    .map(|(_, image, reference, owner)| {
                        let labels = owner.as_ref().map(|id| json!({ (OWNER): id }));
                        json!([image, reference, labels]).to_string()
                    })
                    .collect(),
            ),
            ["volume", "ls", "--filter", ..] => text(shelf.volumes.clone()),
            ["image", "inspect", ..] if shelf.gone => Err(format!("Error response from daemon: No such image: {id}")),
            ["image", "inspect", .., find] if *find == id => Ok(json!({ "Id": id, "RepoDigests": shelf.names }).to_string().into_bytes()),
            ["image", "rm", name] => {
                log.lock().unwrap().push(name.to_string());
                Ok(vec![])
            }
            _ => panic!("unexpected Docker call: {args:?}"),
        }
    });
    let _ = Driver { root: root.into(), docker }.clean_images();
    let removed = removed.lock().unwrap().clone();
    removed
}

fn made(name: &str) -> Entry {
    let mut made = current_fixture(name);
    made.record.container_id = Some(OLD.into());
    made.volume_created = Some(verify_volume(&made, &volume(&made)).unwrap());
    made.seed_id = Some("d".repeat(64));
    (made.seeded, made.seed_removed, made.ready) = (true, true, true);
    record_fixture_sidecar(&mut made);
    made
}

fn updated_from() -> (Entry, Shelf, String) {
    let old = made("work");
    let name = format!("{}@{}", crate::environments::REPOSITORY, old.record.image_digest);
    let next = format!("sha256:{}", "8".repeat(64));
    let owner = old.record.id.as_str().to_owned();
    let shelf = Shelf {
        containers: vec![
            (NEW.into(), next, format!("{}@sha256:{}", crate::environments::REPOSITORY, "9".repeat(64)), Some(owner.clone())),
            (FOREIGN.into(), format!("sha256:{}", "7".repeat(64)), "postgres:18".into(), None),
        ],
        volumes: vec![owner.clone(), owner],
        names: vec![name.clone(), format!("registry.example/copy@{}", old.record.image_digest)],
        fails: None,
        gone: false,
    };
    (old, shelf, name)
}

#[test]
fn the_replaced_image_goes_by_the_name_luna_pulled_it_by() {
    let (old, shelf, name) = updated_from();
    assert_eq!(replaced_on(&shelf, &old, &[]), [name], "a name somebody else gave it stays");
}

#[test]
fn a_replaced_image_stays_while_anything_may_need_it() {
    let (old, shelf, name) = updated_from();
    let kept = |change: &dyn Fn(&mut Shelf), others: &[Entry], why: &str| {
        let mut shelf = shelf.clone();
        change(&mut shelf);
        assert!(replaced_on(&shelf, &old, others).is_empty(), "{why}");
    };
    // Another environment here, stopped or on another engine alike: only what
    // the list has of it is asked.
    let mut other = made("other");
    other.record.engine_id = "another-context".into();
    kept(&|_| {}, std::slice::from_ref(&other), "another environment is made of it");
    other.record.image_digest = format!("sha256:{}", "6".repeat(64));
    kept(&|_| {}, std::slice::from_ref(&other), "one by the image's ID alone");
    other.image_id = format!("sha256:{}", "5".repeat(64));
    let mut updating = made("updating");
    updating.record.image_digest.clone_from(&other.record.image_digest);
    updating.image_id.clone_from(&other.image_id);
    updating.update = Some(Journal {
        phase: Phase::Probing,
        was_running: true,
        nonce: "d".repeat(32),
        image_id: old.image_id.clone(),
        digest: old.record.image_digest.clone(),
        version: 2,
        core_hash: "0".repeat(64),
        candidate: Some(NEW.into()),
        control: true,
        seed_version: 0,
        extra: Default::default(),
    });
    kept(&|_| {}, &[updating], "an update that broke off is going to it");
    assert_eq!(replaced_on(&shelf, &old, &[other]).as_slice(), std::slice::from_ref(&name), "one made of another image does not hold it");

    let stranger = crate::environments::fresh_id().as_str().to_owned();
    let container = |image: &str, reference: &str| ("e".repeat(64), image.to_owned(), reference.to_owned(), Some(stranger.clone()));
    let elsewhere = format!("sha256:{}", "7".repeat(64));
    kept(&|s| s.containers.push(container(&old.image_id, "x")), &[], "a container uses it, running or not");
    kept(&|s| s.containers.push(container(&elsewhere, &name)), &[], "a container names it");
    kept(&|s| s.volumes.push(stranger.clone()), &[], "another Luna's environment has no container to tell by");
    let mut told = shelf.clone();
    told.volumes.push(stranger.clone());
    told.containers.push(container(&elsewhere, "ghcr.io/example/env@sha256:0"));
    assert_eq!(
        replaced_on(&told, &old, &[]).as_slice(),
        std::slice::from_ref(&name),
        "one whose container is of another image does not hold it"
    );

    kept(&|s| s.names.remove(0).clear(), &[], "Luna's name is not on it");
    kept(&|s| s.containers.push(("odd".into(), elsewhere.clone(), "x".into(), None)), &[], "an answer that is no container ID");
    for call in ["info", "container ls", "container inspect", "volume ls", "image inspect"] {
        kept(&|s| s.fails = Some(call), &[], call);
    }
}

/// The look an update's core did not live to have is had by the next one, one
/// that kept the image is had again, and what is done is off the list.
#[test]
fn a_replaced_image_is_looked_at_until_it_is_gone() {
    let (old, shelf, name) = updated_from();
    let root = updated(&old, &[]);
    let listed = || Store::leftovers(root.path()).unwrap().0.len();
    let mut held = shelf.clone();
    held.containers.push(("e".repeat(64), old.image_id.clone(), "x".into(), None));
    assert!(cleaned(&held, &old, root.path()).is_empty());
    assert_eq!(listed(), 1, "a container used it");
    assert_eq!(cleaned(&shelf, &old, root.path()), [name]);
    assert_eq!(listed(), 0);
    assert!(cleaned(&shelf, &old, root.path()).is_empty());

    let root = updated(&old, &[]);
    assert!(cleaned(&Shelf { gone: true, ..shelf }, &old, root.path()).is_empty());
    assert!(Store::leftovers(root.path()).unwrap().0.is_empty(), "removed by hand, it is not asked after again");
}

/// Volumes a Forget here left with no container hold no image; nothing is
/// known of anybody else's. The note of the forgotten one goes with them.
#[test]
fn what_a_forget_left_holds_no_replaced_image() {
    let (old, mut shelf, name) = updated_from();
    let mut forgotten = current_fixture("forgotten");
    forgotten.record.engine_id.clone_from(&old.record.engine_id);
    let id = forgotten.record.id.clone();
    shelf.volumes.push(id.as_str().into());
    let root = updated(&old, &[forgotten]);
    Target::open(root.path(), &id).unwrap().remove().unwrap();
    let noted = || Store::leftovers(root.path()).unwrap().1.len();
    assert_eq!(noted(), 1);
    assert_eq!(cleaned(&shelf, &old, root.path()), [name]);
    assert_eq!(noted(), 1, "its volumes are still there");
}

#[test]
fn a_core_refresh_and_a_rolled_back_update_look_at_no_image() {
    let (old, ..) = updated_from();
    let root = tempfile::tempdir().unwrap();
    let mut target = Target::insert(root.path(), old).unwrap();
    target.entry.core_hash = "c".repeat(64);
    target.save().unwrap();
    let docker = Docker::scripted(|args| panic!("the image is still in use: {args:?}"));
    Driver { root: root.path().into(), docker }.clean_images().unwrap();
}
