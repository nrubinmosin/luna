//! Settings manages only host-owned environment records. Nothing from a
//! guest frame can select a target, an executable, or a Docker resource.

use super::{panels, state_file, NativeHost, Outputs, Writer};
use crate::corelink::{self, coordinate, GuestLink, ATTACHING};
use crate::environments::driver::lifecycle::{self, Action};
use crate::environments::{coordinator::Operation, image, update as maintenance, EnvironmentId, EnvironmentName};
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
static MAINTAINING: Mutex<Vec<EnvironmentId>> = Mutex::new(Vec::new());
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
    let (generation, active, refresh) = {
        let s = selected();
        let active = match &s.target {
            CoreTarget::ThisPc => None,
            CoreTarget::Docker(id) => Some(id.clone()),
        };
        let refresh = active.clone().filter(|_| s.guest.as_ref().is_some_and(|link| link.state().state == "mismatch"));
        (s.generation, active, refresh)
    };
    // Keep This PC selectable even if the native core disappears while
    // the guest transport is still healthy.
    let mut rows = coordinate(Operation::List { status: args["checkStatus"] == true, updates: args["checkUpdates"] == true, refresh })
        .unwrap_or_else(|why| json!({"available":false,"canCreate":false,"registryError":why,"environments":[]}));
    if !current(generation) {
        return Err("The selected environment changed.".into());
    }
    rows["revision"] = generation.into();
    rows["activeId"] = json!(active);
    Ok(rows)
}

fn update_for(generation: u64, args: Value) -> Result<Value, String> {
    let request: maintenance::Request = serde_json::from_value(args).map_err(|e| format!("Invalid environment update: {e}"))?;
    maintain(generation, request.expected_revision, request.id.clone(), false, || coordinate(Operation::Update { request }))
}

fn recover_for(generation: u64, args: Value) -> Result<Value, String> {
    let request: maintenance::Recover = serde_json::from_value(args).map_err(|e| format!("Invalid environment recovery: {e}"))?;
    maintain(generation, request.expected_revision, request.id.clone(), false, || coordinate(Operation::Recover { request }))
}

fn admit_lifecycle(target: &CoreTarget, id: &EnvironmentId) -> Result<(), String> {
    if matches!(target,CoreTarget::Docker(active) if active==id) {
        return Err("Select This PC first.".into());
    }
    Ok(())
}

fn lifecycle_for(generation: u64, args: Value, action: Action) -> Result<Value, String> {
    let request: lifecycle::Request = serde_json::from_value(args).map_err(|why| format!("Invalid environment action: {why}"))?;
    let id = request.id.clone();
    maintain(generation, request.expected_revision, id.clone(), true, || {
        if matches!(action, Action::Remove | Action::Forget) {
            retire_workspace(&id)?;
        }
        coordinate(Operation::Lifecycle { action, request })
    })
}

fn maintain(
    generation: u64,
    expected_revision: u64,
    id: EnvironmentId,
    require_unselected: bool,
    run: impl FnOnce() -> Result<Value, String>,
) -> Result<Value, String> {
    struct Clear(EnvironmentId);
    impl Drop for Clear {
        fn drop(&mut self) {
            MAINTAINING.lock().unwrap_or_else(|e| e.into_inner()).retain(|id| id != &self.0);
        }
    }
    let _clear = {
        let _action = ACTION.lock().unwrap_or_else(|e| e.into_inner());
        if expected_revision != generation || !current(generation) {
            return Err("The selected environment changed. Check Settings again.".into());
        }
        if require_unselected {
            admit_lifecycle(&selected().target, &id)?;
        }
        let mut busy = MAINTAINING.lock().unwrap_or_else(|e| e.into_inner());
        if busy.contains(&id) {
            return Err("The environment is already under maintenance.".into());
        }
        busy.push(id.clone());
        Clear(id)
    };
    run()?;
    if !current(generation) {
        return Err("The selected environment changed. Check Settings again.".into());
    }
    list(Value::Null)
}

fn progress_for(generation: u64, args: Value) -> Result<Value, String> {
    if args["expectedRevision"].as_u64() != Some(generation) || !current(generation) {
        return Err("The selected environment changed.".into());
    }
    let id = serde_json::from_value(args["id"].clone()).map_err(|_| "Invalid environment ID")?;
    coordinate(Operation::Progress { id, revision: generation })
}

fn create_for(generation: u64, args: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Args {
        name: EnvironmentName,
    }
    let Args { name } = serde_json::from_value(args).map_err(|e| format!("Invalid environment name: {e}"))?;
    if !current(generation) {
        return Err("the core attachment changed".into());
    }
    coordinate(Operation::Create { name })?;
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
    let attachment = if let Some(id) = &id {
        if MAINTAINING.lock().unwrap_or_else(|e| e.into_inner()).contains(id) {
            return Err("The environment is under maintenance.".into());
        }
        let response = coordinate(Operation::Attach { id: id.clone() })?;
        let attachment = serde_json::from_value(response).map_err(|_| "Invalid environment attachment.")?;
        Some((id.clone(), GuestLink::for_attachment(id.clone(), attachment)))
    } else {
        None
    };
    if let Some(link) = old_guest {
        link.close();
    } else {
        let _attaching = ATTACHING.lock().unwrap_or_else(|e| e.into_inner());
        let origin = corelink::detach_native(generation).inspect_err(|_| {
            if let Some((_, link)) = &attachment {
                link.close();
            }
        })?;
        // Retire this UI reader now. The connection stays alive for
        // coordinator replies while the guest is selected.
        inbox.retire(&origin);
    }
    let generation = expected_revision + 1;
    let guest = attachment.map(|(id, link)| {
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
        || corelink::enqueue_native(origin.epoch, || {
            inbox.scoped_event(origin.clone(), name, payload, bytes, move || {
                current(generation) && corelink::core_state().revision == revision
            })
        })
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
