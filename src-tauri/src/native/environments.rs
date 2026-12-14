//! Settings manages only host-owned environment records. Nothing from a
//! guest frame can select a target, an executable, or a Docker resource.

use super::{panels, state_file, NativeHost, Outputs, Writer};
use crate::corelink::{self, GuestLink, ATTACHING, GUEST_PREPARE};
use crate::environments::driver::lifecycle::{self, Action};
use crate::environments::{artifact, driver::Driver, image, update as maintenance, EnvironmentId, EnvironmentName, ImageDescriptor};
use luna_window::{event, Mailbox};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use luna_window::identity::Target as CoreTarget;

struct Selected {
    target: CoreTarget,
    generation: u64,
    guest: Option<Arc<GuestLink>>,
    outputs: Option<Arc<Outputs>>,
}

static SELECTED: Mutex<Selected> = Mutex::new(Selected { target: CoreTarget::ThisPc, generation: 0, guest: None, outputs: None });
static INBOX: OnceLock<Mailbox> = OnceLock::new();
static PROGRESS: Mutex<Option<(u64, EnvironmentId, maintenance::Progress)>> = Mutex::new(None);
/// Serializes a switch with native-only actions that have passed dispatch.
pub(super) static ACTION: Mutex<()> = Mutex::new(());
pub(super) static WRITES: Mutex<()> = Mutex::new(());

fn selected() -> std::sync::MutexGuard<'static, Selected> {
    SELECTED.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn set_mailbox(mailbox: Mailbox) {
    let _ = INBOX.set(mailbox);
}

pub(super) fn current(generation: u64) -> bool {
    selected().generation == generation
}

pub(super) fn attached(binding: &luna_window::identity::Binding) -> bool {
    let s = selected();
    s.generation == binding.generation
        && s.target == binding.target
        && match &s.target {
            CoreTarget::ThisPc => corelink::native_epoch() == binding.epoch,
            CoreTarget::Docker(_) => binding.revision.is_some(),
        }
}

pub(super) fn native_selected() -> bool {
    selected().target == CoreTarget::ThisPc
}

pub(super) fn notification_click(inbox: &Mailbox, click: luna_window::desktop::ToastClick) {
    click.open_chat(inbox, |origin| attached(origin) && corelink::native_binding(origin.generation, corelink::native_epoch()) == *origin);
}

pub(super) fn enabled() -> bool {
    image::environments_enabled()
}

type Command = fn(u64, Value) -> Result<Value, String>;
pub(super) const COMMANDS: &[(&str, Command)] = &[
    ("environment_list", |_, args| list(args)),
    ("environment_create", create_for),
    ("environment_select", select_for),
    ("environment_start", |g, args| lifecycle_for(g, args, Action::Start)),
    ("environment_stop", |g, args| lifecycle_for(g, args, Action::Stop)),
    ("environment_remove", |g, args| lifecycle_for(g, args, Action::Remove)),
    ("environment_forget", |g, args| lifecycle_for(g, args, Action::Forget)),
    ("environment_update", update_for),
    ("environment_recover", recover_for),
    ("environment_update_progress", progress_for),
];

pub(super) fn handles(name: &str) -> bool {
    COMMANDS.iter().any(|(command, _)| *command == name)
}

pub(super) fn dispatch(generation: u64, name: &str, args: Value) -> Option<Result<Value, String>> {
    dispatch_with(enabled, generation, name, args)
}

pub(super) fn dispatch_selected(name: &str, args: Value) -> Option<Result<Value, String>> {
    let generation = selected().generation;
    dispatch(generation, name, args)
}

const DISABLED: &str = "Docker environments are unavailable in this build";

fn dispatch_with(available: impl FnOnce() -> bool, generation: u64, name: &str, args: Value) -> Option<Result<Value, String>> {
    let (_, command) = COMMANDS.iter().find(|(command, _)| *command == name)?;
    Some(if available() { command(generation, args) } else { Err(DISABLED.into()) })
}

#[test]
fn lifecycle_rejects_stale_requests_and_the_selected_target_even_without_a_link() {
    // Serialize the temporary selection with native startup tests.
    let _turn = corelink::test_link::TestLink::new();
    let id = EnvironmentId::try_from("a".repeat(32)).unwrap();
    struct Restore(CoreTarget);
    impl Drop for Restore {
        fn drop(&mut self) {
            selected().target = self.0.clone();
        }
    }
    let generation = selected().generation;
    let _restore = Restore(std::mem::replace(&mut selected().target, CoreTarget::Docker(id.clone())));
    for name in ["environment_start", "environment_stop", "environment_remove", "environment_forget"] {
        let mut args = json!({"id":id,"expectedRevision":generation,"fingerprint":"0".repeat(64)});
        assert_eq!(dispatch_with(|| true, generation, name, args.clone()), Some(Err("Select This PC first.".into())));
        args["expectedRevision"] = json!(1);
        assert!(dispatch_with(|| true, 0, name, args.clone()).unwrap().unwrap_err().contains("changed"));
        args["containerId"] = json!("a".repeat(64));
        assert!(dispatch_with(|| true, 0, name, args).unwrap().unwrap_err().contains("Invalid"));
    }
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

#[test]
fn keyless_environment_dispatch_refuses_every_command_before_admission() {
    // Neither malformed arguments nor a stale generation can reach the
    // handlers. Listing would otherwise try the registry or platform probe.
    for (name, _) in COMMANDS {
        assert_eq!(dispatch_with(|| false, u64::MAX, name, Value::Null), Some(Err(DISABLED.into())), "{name}");
    }
    let id = "a".repeat(32);
    let digest = format!("sha256:{}", "b".repeat(64));
    let generation = selected().generation;
    for (name, args) in [
        ("environment_list", json!({"checkUpdates":true})),
        ("environment_create", json!({"name":"work"})),
        ("environment_select", json!({"id":id,"expectedRevision":generation})),
        ("environment_select", json!({"id":null,"expectedRevision":generation})),
        (
            "environment_update",
            json!({
                "id":id,"expectedRevision":generation,"expectedContainerId":"c".repeat(64),"expectedDigest":digest,"offeredDigest":digest,
            }),
        ),
        ("environment_recover", json!({"id":id,"expectedRevision":generation,"nonce":"d".repeat(32),"candidateDigest":digest})),
        ("environment_update_progress", json!({"id":id,"expectedRevision":generation})),
    ] {
        assert_eq!(dispatch_with(|| false, generation, name, args), Some(Err(DISABLED.into())), "{name}");
    }
}

fn list(args: Value) -> Result<Value, String> {
    // A snapshot, an engine check and the image channel have separate
    // deadlines. The window publishes each local result before asking for the offer.
    let checking = args["checkStatus"] == true;
    let probe = checking.then(Driver::probe).and_then(Result::ok);
    let available = probe.is_some() || (!checking && cfg!(luna_test));
    let mut rows = Driver::update_rows(probe.as_ref(), checking);
    let offer = (args["checkUpdates"] == true && rows.as_ref().is_ok_and(|rows| rows.iter().any(|row| row.provisioning.is_none())))
        .then(image::update_offer);
    if offer.is_some() && rows.as_ref().is_ok_and(|rows| rows.iter().any(|row| row.provisioning.is_some())) {
        // An accepted offer may have raised the floor for an interrupted creation.
        rows = Driver::update_rows(None, false);
    }
    Ok(list_with_offer(available, rows, offer.as_ref().map(Result::as_ref).transpose().map_err(String::as_str)))
}

fn list_with_offer(available: bool, rows: Result<Vec<maintenance::Row>, String>, offer: Result<Option<&ImageDescriptor>, &str>) -> Value {
    let s = selected();
    let id = match &s.target {
        CoreTarget::ThisPc => None,
        CoreTarget::Docker(id) => Some(id),
    };
    json!({
        "revision": s.generation, "activeId": id, "available": available, "canCreate": available && rows.is_ok(),
        "registryError": rows.as_ref().err(),
        "updateError": offer.err(),
        "environments": rows.unwrap_or_default().iter().map(|row| {
            let rec = &row.record;
            let refresh = id == Some(&rec.id) && s.guest.as_ref().is_some_and(|link| link.state().state == "mismatch");
            let offered = offered_update(row, offer.ok().flatten(), refresh);
            json!({
                "id":rec.id,"name":rec.name,"containerId":rec.container_id,"digest":rec.image_digest,"offeredDigest":offered,
                "status":row.status,"fingerprint":row.fingerprint,"volume":rec.volume,"removing":row.removing,"removable":row.removable,
                "recovery":row.recovery,"recreate":!row.supported,"provisioning":row.provisioning,
            })
        }).collect::<Vec<_>>(),
    })
}

fn offered_update<'a>(row: &maintenance::Row, offer: Option<&'a ImageDescriptor>, refresh: bool) -> Option<&'a str> {
    if row.removing || !row.supported || row.recovery.is_some() || row.provisioning.is_some() {
        return None;
    }
    let image = offer?;
    let proposed = maintenance::offered_digest(&row.record, image, refresh)?;
    if !maintenance::installer_advertised(image) {
        crate::log::info("environment", "Ignoring the authenticated environment image offer: it does not advertise installer contract 1.");
        return None;
    }
    Some(proposed)
}

#[cfg(test)]
#[test]
fn settings_distinguishes_an_unsupported_installation_from_an_unsupported_offer() {
    use crate::environments::EnvironmentRecord;
    let record = EnvironmentRecord {
        id: EnvironmentId::try_from("0".repeat(32)).unwrap(),
        name: EnvironmentName::try_from("work".to_owned()).unwrap(),
        engine_id: "test engine".into(),
        volume: "work-luna".into(),
        container_id: Some("a".repeat(64)),
        image_digest: format!("sha256:{}", "a".repeat(64)),
        image_version: 1,
    };
    let compatible = ImageDescriptor::update_test_offer(1);
    let incompatible = ImageDescriptor::update_test_offer(0);
    for (installed, offer, recreate, available) in
        [(false, &compatible, true, false), (true, &incompatible, false, false), (true, &compatible, false, true)]
    {
        let rows = vec![maintenance::Row {
            record: record.clone(),
            supported: installed,
            recovery: None,
            provisioning: None,
            fingerprint: String::new(),
            removing: false,
            status: "Checking",
            removable: false,
        }];
        let value = list_with_offer(true, Ok(rows), Ok(Some(offer)));
        let row = &value["environments"][0];
        assert_eq!(row["recreate"], recreate);
        assert_eq!(row["offeredDigest"].as_str().is_some(), available);
    }
    let rows = vec![maintenance::Row {
        record,
        supported: true,
        recovery: None,
        provisioning: None,
        fingerprint: String::new(),
        removing: false,
        status: "Checking",
        removable: false,
    }];
    let failed = list_with_offer(true, Ok(rows), Err("fixture channel signature failed"));
    assert_eq!(failed["updateError"], "fixture channel signature failed");
    assert!(failed["environments"][0]["offeredDigest"].is_null());
}

fn update_for(generation: u64, args: Value) -> Result<Value, String> {
    let request: maintenance::Request = serde_json::from_value(args).map_err(|e| format!("Invalid environment update: {e}"))?;
    maintain(generation, request.expected_revision, &request.id, |progress| Driver::new()?.update(&request, progress))
}

fn recover_for(generation: u64, args: Value) -> Result<Value, String> {
    let request: maintenance::Recover = serde_json::from_value(args).map_err(|e| format!("Invalid environment recovery: {e}"))?;
    maintain(generation, request.expected_revision, &request.id, |progress| Driver::new()?.recover_update(&request, progress))
}

fn admit_lifecycle(target: &CoreTarget, id: &EnvironmentId) -> Result<(), String> {
    if matches!(target,CoreTarget::Docker(active) if active==id) {
        return Err("Select This PC first.".into());
    }
    Ok(())
}

fn lifecycle_for(generation: u64, args: Value, action: Action) -> Result<Value, String> {
    let request: lifecycle::Request = serde_json::from_value(args).map_err(|why| format!("Invalid environment action: {why}"))?;
    maintain(generation, request.expected_revision, &request.id, |progress| {
        let admit = || {
            let s = selected();
            if s.generation != generation {
                return Err("The selected environment changed.".into());
            }
            admit_lifecycle(&s.target, &request.id)
        };
        admit()?;
        let deleting = matches!(action, Action::Remove | Action::Forget);
        if deleting {
            retire_workspace(&request.id)?;
        }
        lifecycle::run(action, &request, admit, progress)?;
        if deleting {
            clear_workspace(&crate::paths::data_dir(), &request.id)
                .map_err(|why| format!("Environment removed, but the host chat list could not be deleted: {why}"))?;
        }
        Ok(())
    })
}

fn maintain<T>(
    generation: u64,
    expected_revision: u64,
    id: &EnvironmentId,
    run: impl FnOnce(&dyn Fn(maintenance::Progress)) -> Result<T, String>,
) -> Result<Value, String> {
    if expected_revision != generation || !current(generation) {
        return Err("The selected environment changed. Check Settings again.".into());
    }
    let _prepare = GUEST_PREPARE.lock().unwrap_or_else(|e| e.into_inner());
    let _action = ACTION.lock().unwrap_or_else(|e| e.into_inner());
    if !current(generation) {
        return Err("The selected environment changed. Check Settings again.".into());
    }
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
    let _clear = Clear;
    let result = run(&|phase| {
        *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, id.clone(), phase));
    });
    match result {
        Ok(_) => list(Value::Null),
        Err(why) => Err(why),
    }
}

fn progress_for(generation: u64, args: Value) -> Result<Value, String> {
    if args["expectedRevision"].as_u64() != Some(generation) || !current(generation) {
        return Err("The selected environment changed.".into());
    }
    let state = PROGRESS.lock().unwrap_or_else(|e| e.into_inner());
    let phase = state.as_ref().filter(|(rev, id, _)| *rev == generation && args["id"].as_str() == Some(id.as_str()));
    Ok(json!(phase.map(|(_, _, progress)| progress)))
}

#[cfg(luna_test)]
fn fixture_image() -> Result<ImageDescriptor, String> {
    let local_image = || {
        let image = std::env::var("LUNA_TEST_ENVIRONMENT_IMAGE").map_err(|_| "Set LUNA_TEST_ENVIRONMENT_IMAGE to the test image ID")?;
        ImageDescriptor::local_test_image(&image)
    };
    #[cfg(windows)]
    {
        match std::env::var("LUNA_TEST_SIGNED_CREATION") {
            Ok(port) => {
                crate::environments::provision_test::creation_fixture(port.parse().map_err(|_| "Invalid fixture registry port")?, 1)
            }
            Err(_) => local_image(),
        }
    }
    #[cfg(not(windows))]
    local_image()
}

fn create_with<T>(
    name: EnvironmentName,
    select: impl FnOnce(&EnvironmentName) -> Result<ImageDescriptor, String>,
    create: impl FnOnce(EnvironmentName, &ImageDescriptor) -> Result<T, String>,
) -> Result<T, String> {
    let image = select(&name)?;
    create(name, &image)
}

#[cfg(test)]
#[test]
fn creation_passes_only_the_selectors_image_to_the_driver() {
    let name = || EnvironmentName::try_from("work".to_owned()).unwrap();
    let selected = ImageDescriptor::update_test_offer(1);
    let expected = format!("{selected:?}");
    assert_eq!(
        create_with(
            name(),
            |_| Ok(selected),
            |name, image| {
                assert_eq!(name.as_str(), "work");
                Ok(format!("{image:?}"))
            }
        )
        .unwrap(),
        expected
    );
    assert_eq!(
        create_with::<()>(name(), |_| Err("selector refused the image".into()), |_, _| panic!("unverified image reached the driver")),
        Err("selector refused the image".into()),
    );
}

fn create_for(generation: u64, args: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Args {
        name: EnvironmentName,
    }
    let Args { name } = serde_json::from_value(args).map_err(|e| format!("Invalid environment name: {e}"))?;
    let _prepare = GUEST_PREPARE.lock().unwrap_or_else(|e| e.into_inner());
    let _action = ACTION.lock().unwrap_or_else(|e| e.into_inner());
    if !current(generation) {
        return Err("the core attachment changed".into());
    }
    create_with(
        name,
        |_name| {
            #[cfg(luna_test)]
            {
                fixture_image()
            }
            #[cfg(not(luna_test))]
            {
                Driver::supported_engine()?;
                image::for_creation(_name)
            }
        },
        |name, image| {
            let core = artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?;
            Driver::new()?.create(name, image, &core)
        },
    )?;
    list(Value::Null)
}

fn select_for(generation: u64, args: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Args {
        id: Option<EnvironmentId>,
        expected_revision: u64,
    }
    let Args { id, expected_revision } = serde_json::from_value(args).map_err(|e| format!("Invalid environment selection: {e}"))?;
    let _action = ACTION.lock().unwrap_or_else(|e| e.into_inner());
    let inbox = INBOX.get().ok_or("the Luna window is closed")?;
    if let Some(id) = &id {
        #[cfg(not(luna_test))]
        Driver::supported_engine()?;
        if !Driver::registered()?.iter().any(|row| row.id == *id) {
            return Err("This Docker environment is not registered on This PC".into());
        }
    }
    let (old_target, old_guest) = {
        let s = selected();
        if expected_revision != s.generation || generation != s.generation {
            return Err("The selected environment changed. Open Settings again to see it.".into());
        }
        (s.target.clone(), s.guest.clone())
    };
    if old_target == CoreTarget::ThisPc && id.is_none() {
        return list(Value::Null);
    }
    let _writes = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let old_id = match &old_target {
        CoreTarget::ThisPc => None,
        CoreTarget::Docker(id) => Some(id.as_str()),
    };
    if let Some(id) = old_id {
        workspace_writer(id).writer.flush(super::QUIT_FLUSH)?;
    } else {
        super::state_writer().flush(super::QUIT_FLUSH)?;
    }
    panels::flush_drafts(panels::PREFS_DRAIN)?;
    if let Some(link) = old_guest {
        link.close();
    } else {
        let _attaching = ATTACHING.lock().unwrap_or_else(|e| e.into_inner());
        corelink::detach_native()?;
    }
    let generation = expected_revision + 1;
    let guest = id.map(|id| {
        let link = GuestLink::new(id.clone());
        let request = link.clone();
        let send = link.clone();
        let binding = link.clone();
        let outputs = Arc::new(Outputs::new(inbox, CoreTarget::Docker(id.clone())));
        let guest_id = Arc::<str>::from(id.as_str());
        (
            id,
            link,
            super::target::Guest {
                id: guest_id,
                generation,
                binding: Arc::new(move || binding.binding(generation)),
                request: Arc::new(move |origin, cmd, args, wait| request.request(origin, cmd, args, wait)),
                send: Arc::new(move |origin, cmd, args| send.send(origin, cmd, args)),
                outputs,
            },
        )
    });
    let host =
        Arc::new(NativeHost { epoch: corelink::native_epoch(), guest: guest.as_ref().map(|(_, _, guest)| guest.clone()), generation });
    *selected() = Selected {
        generation,
        target: guest.as_ref().map_or(CoreTarget::ThisPc, |(id, _, _)| CoreTarget::Docker(id.clone())),
        guest: guest.as_ref().map(|(_, link, _)| link.clone()),
        outputs: None,
    };
    inbox.attachment(host);
    if let Some((_, link, guest)) = guest {
        let inbox = inbox.clone();
        let read_link = link.clone();
        link.start(
            generation,
            inbox.clone(),
            Arc::new(move |revision, name, payload, bytes| {
                let origin = read_link.binding(generation);
                if !attached(&origin) || !read_link.is_current(revision) {
                    return false;
                }
                if name == event::PTY_OUTPUT {
                    guest.outputs.feed_at(&payload, &origin);
                    return true;
                }
                let link = read_link.clone();
                if name == event::CORE_STATE {
                    return inbox.attachment_state(payload, move || current(generation) && link.is_current(revision));
                }
                inbox.scoped_event(origin, name, payload, bytes, move || link.is_current(revision))
            }),
        );
    } else {
        corelink::resume_native();
    }
    list(Value::Null)
}

pub(super) fn guest_state(generation: u64) -> Result<Value, String> {
    let s = selected();
    let link = s.guest.as_ref().filter(|_| s.generation == generation).ok_or("the core attachment changed")?;
    serde_json::to_value(link.state()).map_err(|e| e.to_string())
}

pub(super) fn native_outputs(generation: u64) -> Option<Arc<Outputs>> {
    let mut s = selected();
    let inbox = INBOX.get()?;
    (s.generation == generation && s.target == CoreTarget::ThisPc)
        .then(|| s.outputs.get_or_insert_with(|| Arc::new(Outputs::new(inbox, CoreTarget::ThisPc))).clone())
}

pub(crate) fn native_state(revision: u64, payload: Value) {
    let s = selected();
    if s.target != CoreTarget::ThisPc || corelink::core_state().revision != revision {
        return;
    }
    #[cfg(test)]
    crate::emit::record_for_test(event::CORE_STATE, payload.clone());
    if let Some(inbox) = INBOX.get() {
        let generation = s.generation;
        drop(s);
        inbox.native_event((generation, revision), event::CORE_STATE, payload, move || {
            current(generation) && corelink::core_state().revision == revision
        });
    }
}

pub(crate) fn native_reader(serial: u64, epoch: u64) -> Option<(Mailbox, super::Binding)> {
    let generation = selected().generation;
    let origin = corelink::native_binding(generation, epoch);
    (attached(&origin) && origin.revision == Some(serial)).then_some((INBOX.get()?.clone(), origin))
}

pub(crate) fn native_event(reader: &(Mailbox, super::Binding), revision: u64, name: &str, payload: Value, bytes: usize) -> bool {
    let (inbox, origin) = reader;
    let generation = origin.generation;
    let s = selected();
    if s.target != CoreTarget::ThisPc
        || s.generation != generation
        || corelink::native_epoch() != origin.epoch
        || corelink::core_state().revision != revision
    {
        return true;
    }
    let outputs = s.outputs.clone();
    drop(s);
    if corelink::native_binding(generation, origin.epoch) != *origin {
        return true;
    }
    #[cfg(test)]
    crate::emit::record_for_test(name, payload.clone());
    if name == event::PTY_OUTPUT {
        if let Some(out) = outputs {
            out.feed_at(&payload, origin);
        }
        return true;
    }
    !event::wants(name)
        || inbox
            .scoped_event(origin.clone(), name, payload, bytes, move || current(generation) && corelink::core_state().revision == revision)
}

pub(super) fn close_guest() {
    let guest = selected().guest.clone();
    if let Some(link) = guest {
        link.close();
    }
}

pub(super) fn flush_selected_workspace(within: std::time::Duration) -> Result<(), String> {
    let target = selected().target.clone();
    match target {
        CoreTarget::ThisPc => super::state_writer().flush(within),
        CoreTarget::Docker(id) => workspace_writer(id.as_str()).writer.flush(within),
    }
}

struct GuestSave {
    writer: Arc<Writer<super::Save>>,
    seq: Arc<super::Written>,
}

fn workspace_data(id: &str) -> std::path::PathBuf {
    crate::paths::data_dir().join(state_file::DIR).join(format!("environment-{id}"))
}

static WRITERS: Mutex<Option<HashMap<String, Arc<GuestSave>>>> = Mutex::new(None);

fn retire_workspace(id: &EnvironmentId) -> Result<(), String> {
    let _writes = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let mut writers = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(map) = writers.as_mut() else { return Ok(()) };
    if let Some(save) = map.get(id.as_str()) {
        save.writer.flush(super::QUIT_FLUSH)?;
        save.writer.retire();
        map.remove(id.as_str());
    }
    Ok(())
}

fn clear_workspace(root: &std::path::Path, id: &EnvironmentId) -> std::io::Result<()> {
    if let Some(window) = crate::held::Dir::open_itself(root)?.child_dir(state_file::DIR, false)? {
        window.remove_tree(&format!("environment-{}", id.as_str()), None)?;
    }
    Ok(())
}

fn workspace_writer(id: &str) -> Arc<GuestSave> {
    WRITERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(id.to_owned())
        .or_insert_with(|| {
            let data = workspace_data(id);
            let seq = Arc::new(super::Written::new());
            let written = seq.clone();
            Arc::new(GuestSave {
                seq,
                writer: Writer::new_told(
                    "environment chat list",
                    move |save: &super::Save| {
                        if !data.is_dir() {
                            crate::secret::private_dir(&data).map_err(|e| e.to_string())?;
                        }
                        state_file::write(&data, &save.text).map_err(|e| e.to_string())?;
                        written.record(save);
                        Ok(())
                    },
                    Some(tell_saved),
                ),
            })
        })
        .clone()
}

pub(super) fn workspace_call(id: &str, generation: u64, cmd: &str) -> Option<Result<Value, String>> {
    Some(match cmd {
        "window_state" => Ok(state_file::load(&workspace_data(id), || Ok(None))),
        "flush_window_state" => {
            let guest = workspace_writer(id);
            guest.writer.flush(super::QUIT_FLUSH).map(|()| json!({"seq":guest.seq.for_attachment(generation)}))
        }
        _ => return None,
    })
}

pub(super) fn workspace_save(id: &str, generation: u64, args: Value) -> Result<(), String> {
    let mut save: super::Save = serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))?;
    save.generation = generation;
    workspace_writer(id).writer.put(save);
    Ok(())
}

pub(super) fn tell_saved(save: &super::Save, wrote: &Result<(), String>) {
    let Some(inbox) = INBOX.get() else { return };
    let generation = save.generation;
    inbox.trusted_scoped_event(event::STATE_SAVED, json!({"seq":save.seq,"error":wrote.as_ref().err()}), move || current(generation));
}
