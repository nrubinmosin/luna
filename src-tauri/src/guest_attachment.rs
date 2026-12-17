//! Per-connection staging for a person's paste or drop into a Linux guest.

use crate::held::Dir;
use base64::{engine::general_purpose::STANDARD, Engine};
use luna_window::guest_attachment::{self as wire, Item, Reply, Request};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

const QUOTA: u64 = 1 << 30;
const MAX_BATCHES: usize = 1024;
const MAX_ACTIVE: usize = 4;
const QUEUE: usize = 16;
const PREPARATION_EXPIRED: &str = "The attachment preparation expired.";
const IDLE: Duration = Duration::from_secs(30);
const MAX_AGE: Duration = Duration::from_secs(300);
const STAGE: &str = ".pending-";
static NEXT: AtomicU64 = AtomicU64::new(1);

fn root(make: bool) -> io::Result<Option<Dir>> {
    Dir::viewer_root(&crate::paths::data_dir())?.private_child("attachments", make)
}

pub(crate) fn start() {
    if crate::core_volume::root().is_some() {
        worker();
    }
}

fn worker() -> &'static SyncSender<Work> {
    static WORKER: OnceLock<SyncSender<Work>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (send, receive) = mpsc::sync_channel(QUEUE);
        std::thread::spawn(move || work(receive));
        send
    })
}

pub(crate) fn delete_chat(chat: &str) {
    if crate::core_volume::root().is_none() || !wire::valid_chat(chat) {
        return;
    }
    // Chat deletion already runs on the blocking pool, outside the reader.
    let (done, deleted) = mpsc::channel();
    if worker().send(Work::Delete { chat: chat.into(), done }).is_ok() {
        let _ = deleted.recv();
    }
}

type CallResult = Result<Value, String>;
type Answer = Box<dyn FnOnce(CallResult) + Send>;

enum Work {
    Call { client: Arc<Client>, args: Value, deadline: Option<Instant>, answer: Answer },
    Delete { chat: String, done: mpsc::Sender<()> },
}

fn work(receive: Receiver<Work>) {
    if root(false).and_then(|root| root.map_or(Ok(()), |root| sweep(&root))).is_err() {
        warn("Unable to sweep attachment staging directories.");
    }
    let mut active = BTreeMap::new();
    loop {
        let next = receive.recv_timeout(Duration::from_secs(2));
        reap(&mut active);
        match next {
            Ok(Work::Call { client, args, deadline, answer }) => {
                let begin = deadline.and_then(|_| args["ticket"].as_str().map(str::to_owned));
                let result = call(&mut active, client.clone(), args, deadline)
                    .and_then(|reply| serde_json::to_value(reply).map_err(|e| e.to_string()));
                if let Some(ticket) = begin.filter(|_| result.is_err()) {
                    client.release(&ticket);
                }
                answer(result);
            }
            Ok(Work::Delete { chat, done }) => {
                active.retain(|_, entry| entry.transfer.chat != chat);
                let remove = || {
                    let Some(root) = root(false)? else { return Ok(()) };
                    let Some(dir) = root.attachment_child(&chat)? else { return Ok(()) };
                    root.remove_attachment_tree(&chat, &dir.id()?)?;
                    Ok::<_, io::Error>(())
                };
                if remove().is_err() {
                    warn("Unable to remove a chat's attachments.");
                }
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

struct Client {
    id: u64,
    state: Mutex<ClientState>,
}

struct ClientState {
    connected: bool,
    ticket: Option<String>,
    canceled: VecDeque<String>,
}

impl Client {
    fn register(&self, ticket: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        if !state.connected || state.ticket.is_some() || state.canceled.iter().any(|past| past == ticket) {
            return false;
        }
        state.ticket = Some(ticket.to_owned());
        true
    }

    fn owns(&self, ticket: &str) -> bool {
        self.state.lock().unwrap().ticket.as_deref() == Some(ticket)
    }

    // Revoke a queued or currently staging Begin without waiting for disk.
    fn release(&self, ticket: &str) {
        let mut state = self.state.lock().unwrap();
        if state.ticket.as_deref() == Some(ticket) {
            state.ticket = None;
        }
    }

    fn cancel(&self, ticket: &str) {
        let mut state = self.state.lock().unwrap();
        if state.ticket.as_deref() == Some(ticket) {
            state.ticket = None;
        }
        // A window can send Cancel before its background Begin reaches us.
        if state.canceled.len() == QUEUE {
            state.canceled.pop_front();
        }
        state.canceled.push_back(ticket.to_owned());
    }
}

pub(crate) struct Connection(Arc<Client>);

fn begin_deadline(received: Instant, args: &Value) -> Option<Instant> {
    let remaining_ms = args["remaining_ms"].as_u64().filter(|&ms| ms > 0)?;
    Some(received + Duration::from_millis(remaining_ms).min(wire::BEGIN_WAIT))
}

impl Connection {
    pub(crate) fn new() -> Self {
        Self(Arc::new(Client {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            state: Mutex::new(ClientState { connected: true, ticket: None, canceled: VecDeque::new() }),
        }))
    }

    pub(crate) fn submit(&self, args: Value, answer: impl FnOnce(CallResult) + Send + 'static) -> Result<(), String> {
        let ticket = args["ticket"].as_str().filter(|ticket| wire::valid_ticket(ticket)).ok_or("Invalid attachment ticket.")?.to_owned();
        let deadline = match args["op"].as_str() {
            Some("begin") => {
                let deadline = begin_deadline(Instant::now(), &args).ok_or(PREPARATION_EXPIRED)?;
                if !self.0.register(&ticket) {
                    return Err(PREPARATION_EXPIRED.into());
                }
                Some(deadline)
            }
            Some("cancel") if args.as_object().is_some_and(|fields| fields.len() == 2) => {
                self.0.cancel(&ticket);
                None
            }
            _ => None,
        };
        let work = Work::Call { client: self.0.clone(), args, deadline, answer: Box::new(answer) };
        worker().try_send(work).map_err(|_| {
            if deadline.is_some() {
                self.0.release(&ticket);
            }
            "The environment's attachment worker is busy.".into()
        })
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        state.connected = false;
        state.ticket = None;
    }
}

struct Active {
    client: Arc<Client>,
    transfer: Transfer,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.client.release(&self.transfer.ticket);
    }
}

fn reap(active: &mut BTreeMap<(u64, String), Active>) {
    active.retain(|_, entry| {
        let t = &mut entry.transfer;
        if t.keep {
            let state = entry.client.state.lock().unwrap();
            if state.canceled.iter().any(|ticket| ticket == &t.ticket) {
                t.keep = false;
                return false;
            }
            state.connected && t.heard.elapsed() < MAX_AGE
        } else {
            entry.client.owns(&t.ticket) && !t.expired() && t.session_live()
        }
    });
}

fn call(
    active: &mut BTreeMap<(u64, String), Active>,
    client: Arc<Client>,
    args: Value,
    deadline: Option<Instant>,
) -> Result<Reply, String> {
    let id = client.id;
    let request = serde_json::from_value(args).map_err(|_| "Invalid attachment request.")?;
    if !client.state.lock().unwrap().connected {
        return Err("The attachment connection closed.".into());
    }
    if let Request::Cancel { ticket } = request {
        if let Some(mut entry) = active.remove(&(id, ticket)) {
            entry.transfer.keep = false;
        }
        return Ok(Reply::Done);
    }
    let _maintenance = crate::environments::update::guest_command()?;
    let (ticket, action) = match request {
        Request::Begin { chat, generation, files, ticket, .. } => {
            let canceled = || deadline.is_none_or(|deadline| Instant::now() >= deadline) || !client.owns(&ticket);
            let begin = || {
                if canceled() {
                    return Err(PREPARATION_EXPIRED.into());
                }
                if active.values().filter(|entry| !entry.transfer.keep).count() >= MAX_ACTIVE {
                    return Err("Another attachment transfer is in progress.".into());
                }
                let transfer = Transfer::begin(chat, generation, files, ticket.clone(), &canceled)?;
                if !transfer.session_live() || canceled() {
                    return Err("The attachment destination closed during preparation.".into());
                }
                Ok(transfer)
            };
            match begin() {
                Ok(transfer) => {
                    active.insert((id, ticket.clone()), Active { client, transfer });
                    return Ok(Reply::Begun { ticket });
                }
                Err(error) => {
                    client.release(&ticket);
                    return Err(error);
                }
            }
        }
        Request::Chunk { ticket, index, data } => (ticket, Action::Chunk(index, data)),
        Request::Publish { ticket } => (ticket, Action::Publish),
        Request::Cancel { .. } => return Err("Invalid attachment ticket.".into()),
    };
    let key = (id, ticket);
    if !client.owns(&key.1) || active.get(&key).is_none_or(|entry| entry.transfer.keep) {
        return Err("The attachment transfer is no longer active.".into());
    }
    let mut entry = active.remove(&key).expect("checked by the worker");
    let transfer = &mut entry.transfer;
    let reply = match action {
        Action::Chunk(index, data) => transfer.chunk(index, &data)?,
        Action::Publish => {
            let reply = transfer.publish(&client)?;
            client.release(&key.1);
            if active.values().filter(|entry| entry.transfer.keep).count() >= MAX_BATCHES {
                if let Some((oldest, _)) =
                    active.iter().filter(|(_, entry)| entry.transfer.keep).min_by_key(|(_, entry)| entry.transfer.heard)
                {
                    let oldest = oldest.clone();
                    active.remove(&oldest);
                }
            }
            reply
        }
    };
    transfer.heard = Instant::now();
    active.insert(key, entry);
    Ok(reply)
}

enum Action {
    Chunk(usize, String),
    Publish,
}

struct Receiving {
    file: File,
    left: u64,
}

struct Transfer {
    ticket: String,
    chat: String,
    generation: u64,
    size: u64,
    chat_dir: Dir,
    stage: String,
    stage_id: String,
    files: Vec<Item>,
    receiving: Vec<Receiving>,
    keep: bool,
    started: Instant,
    heard: Instant,
}

fn disk<T>(result: io::Result<T>) -> Result<T, String> {
    result.map_err(|_| {
        warn("Attachment storage operation failed.");
        "Unable to write the environment's attachments.".into()
    })
}

fn warn(message: &str) {
    crate::log::warn("attachments", message);
}

impl Transfer {
    fn begin(chat: String, generation: u64, files: Vec<Item>, ticket: String, canceled: &impl Fn() -> bool) -> Result<Self, String> {
        if !wire::valid_chat(&chat) || !crate::pty::manager().attachment_session(&chat, generation) {
            return Err("The attachment destination chat ended.".into());
        }
        let size = wire::checked_size(&files)?;
        if files.iter().any(|f| f.name != wire::clean_name(&f.name)) {
            return Err("Invalid attachment file name.".into());
        }
        #[cfg(luna_test)]
        pause_store("begin");
        if canceled() {
            return Err(PREPARATION_EXPIRED.into());
        }
        let root = disk(root(true))?.ok_or("Missing attachments folder.")?;
        Self::stage(&root, chat, generation, files, size, ticket, canceled)
    }

    fn stage(
        root: &Dir,
        chat: String,
        generation: u64,
        files: Vec<Item>,
        size: u64,
        ticket: String,
        canceled: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        if canceled() {
            return Err(PREPARATION_EXPIRED.into());
        }
        let chat_dir = disk(root.private_child(&chat, true))?.ok_or("Missing chat attachments folder.")?;
        if canceled() {
            return Err(PREPARATION_EXPIRED.into());
        }
        let stage = format!("{STAGE}{ticket}");
        disk(chat_dir.create_private_directory(&stage))?;
        let dir = disk(chat_dir.private_child(&stage, false))?.ok_or("Missing attachment staging folder.")?;
        let stage_id = disk(dir.id())?;
        let now = Instant::now();
        let mut transfer = Self {
            ticket,
            chat,
            generation,
            size,
            chat_dir,
            stage,
            stage_id,
            files,
            receiving: Vec::new(),
            keep: false,
            started: now,
            heard: now,
        };
        for (index, item) in transfer.files.iter().enumerate() {
            if canceled() {
                return Err(PREPARATION_EXPIRED.into());
            }
            let file = disk(dir.create_new(&wire::file_name(index, &item.name), true))?;
            transfer.receiving.push(Receiving { file, left: item.size });
        }
        Ok(transfer)
    }

    fn session_live(&self) -> bool {
        crate::pty::manager().attachment_session(&self.chat, self.generation)
    }

    fn expired(&self) -> bool {
        self.started.elapsed() >= MAX_AGE || self.heard.elapsed() >= IDLE
    }

    fn chunk(&mut self, index: usize, encoded: &str) -> Result<Reply, String> {
        if encoded.is_empty() || encoded.len() > wire::CHUNK.div_ceil(3) * 4 {
            return Err("Invalid attachment chunk.".into());
        }
        let file = self.receiving.get_mut(index).ok_or("Invalid attachment index.")?;
        let bytes = STANDARD.decode(encoded).map_err(|_| "Invalid attachment bytes.")?;
        if bytes.is_empty() || bytes.len() > wire::CHUNK || bytes.len() as u64 > file.left {
            return Err("Invalid attachment chunk size.".into());
        }
        disk(file.file.write_all(&bytes))?;
        file.left -= bytes.len() as u64;
        Ok(Reply::Done)
    }

    fn publish(&mut self, client: &Client) -> Result<Reply, String> {
        if self.receiving.iter().any(|f| f.left != 0) {
            return Err("The environment did not receive every attachment byte.".into());
        }
        let paths = wire::paths(&self.chat, &self.ticket, &self.files);
        let root = disk(root(false))?.ok_or("Missing attachments folder.")?;
        let batches = disk(scan(&root))?;
        #[cfg(luna_test)]
        pause_store("publish");
        let stopped = || "The attachment transfer is no longer active.".to_owned();
        if !client.owns(&self.ticket) || self.expired() || !self.session_live() {
            return Err(stopped());
        }
        disk(self.chat_dir.rename_child_dir(&self.stage, &self.ticket, &self.stage_id))?;
        self.stage.clone_from(&self.ticket);
        if !client.owns(&self.ticket) {
            return Err(stopped());
        }
        self.keep = true;
        make_room(&root, batches, QUOTA - self.size, MAX_BATCHES - 1);
        Ok(Reply::Published { paths })
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        if !self.keep && self.chat_dir.remove_attachment_tree(&self.stage, &self.stage_id).is_err() {
            warn("Unable to remove attachment staging files.");
        }
    }
}

fn each_directory(
    parent: &Dir,
    accepts: impl Fn(&str) -> bool,
    ignore: impl Fn(&str) -> bool,
    private: bool,
    mut visit: impl FnMut(&str, &Dir) -> io::Result<()>,
) -> io::Result<()> {
    let mut skipped = false;
    for entry in parent.child_names()? {
        let Some(name) = entry.to_str() else {
            skipped = true;
            continue;
        };
        if ignore(name) {
            continue;
        }
        if !accepts(name) {
            skipped = true;
            continue;
        }
        let child = if private { parent.private_child(name, false) } else { parent.attachment_child(name) };
        match child {
            Ok(Some(dir)) if parent.same_mount(&dir).unwrap_or(false) => skipped |= visit(name, &dir).is_err(),
            Ok(None) => {}
            _ => skipped = true,
        }
    }
    if skipped {
        warn("Skipped an unexpected or unreadable attachment entry.");
    }
    Ok(())
}

fn pending(name: &str) -> bool {
    name.strip_prefix(STAGE).is_some_and(wire::valid_ticket)
}

fn sweep(root: &Dir) -> io::Result<()> {
    each_directory(
        root,
        wire::valid_chat,
        |_| false,
        false,
        |_, chat| {
            each_directory(chat, pending, wire::valid_ticket, true, |name, stage| {
                chat.remove_attachment_tree(name, &stage.id()?)?;
                Ok(())
            })
        },
    )
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Batch {
    modified: SystemTime,
    chat: String,
    name: String,
    id: String,
    size: u64,
}

fn scan(root: &Dir) -> io::Result<Vec<Batch>> {
    #[cfg(luna_test)]
    pause_store("scan");
    let mut batches = Vec::new();
    each_directory(
        root,
        wire::valid_chat,
        |_| false,
        false,
        |chat, dir| {
            each_directory(dir, wire::valid_ticket, pending, false, |name, batch| {
                batches.push(Batch {
                    modified: batch.modified()?,
                    chat: chat.into(),
                    name: name.into(),
                    id: batch.id()?,
                    size: batch.attachment_bytes().unwrap_or_else(|_| {
                        warn("Unable to measure all files in an attachment batch.");
                        QUOTA
                    }),
                });
                Ok(())
            })
        },
    )?;
    batches.sort_unstable();
    Ok(batches)
}

fn make_room(root: &Dir, batches: Vec<Batch>, limit: u64, max_batches: usize) {
    let mut total = batches.iter().fold(0u64, |total, batch| total.saturating_add(batch.size));
    let mut count = batches.len();
    for batch in batches {
        if total <= limit && count <= max_batches {
            break;
        }
        let remove = || {
            let Some(chat) = root.attachment_child(&batch.chat)? else { return Ok(()) };
            let Some(dir) = chat.attachment_child(&batch.name)? else { return Ok(()) };
            if !root.same_mount(&chat)? || !chat.same_mount(&dir)? {
                return Err(io::Error::other("Mounted attachment batch"));
            }
            if dir.id()? != batch.id {
                return Err(io::Error::other("Replaced batch"));
            }
            chat.remove_attachment_tree(&batch.name, &batch.id)?;
            Ok::<_, io::Error>(())
        };
        if remove().is_err() {
            warn("Skipped an attachment batch during eviction.");
            // An unrecognized or unreadable batch is outside the managed quota.
        }
        total = total.saturating_sub(batch.size);
        count -= 1;
    }
}

#[cfg(luna_test)]
fn pause_store(step: &str) {
    let fixture = crate::paths::data_dir().join("test-attachment-store");
    let hold = fixture.join(format!("{step}.hold"));
    if hold.exists() {
        let _ = std::fs::write(fixture.join(format!("{step}.waiting")), b"");
        let deadline = Instant::now() + Duration::from_secs(8);
        while hold.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guest_attachment_begin_budget_starts_on_monotonic_receipt() {
        let first = Instant::now();
        for received in [first, first + Duration::from_secs(3600)] {
            assert_eq!(begin_deadline(received, &json!({"remaining_ms": 250})), Some(received + Duration::from_millis(250)));
            assert_eq!(begin_deadline(received, &json!({"remaining_ms": u64::MAX})), Some(received + wire::BEGIN_WAIT));
        }
        for invalid in [json!({"remaining_ms": 0}), json!({"remaining_ms": -1}), json!({"expires_ms": 4_000_000_000_000_u64})] {
            assert_eq!(begin_deadline(first, &invalid), None);
        }
    }

    fn stage(root: &Dir, chat: &str, size: u64) -> Transfer {
        Transfer::stage(root, chat.into(), 7, vec![Item { name: "photo.png".into(), size }], size, crate::secret::random_hex(16), &|| false)
            .unwrap()
    }

    #[test]
    fn guest_attachment_requester_gone_during_staging_removes_the_batch() {
        let temp = tempfile::tempdir().unwrap();
        let root = Dir::open_itself(temp.path()).unwrap();
        let ticket = crate::secret::random_hex(16);
        let first = temp.path().join("chat").join(format!("{STAGE}{ticket}")).join("1-first");
        let files = ["first", "second"].map(|name| Item { name: name.into(), size: 0 }).into();
        let result = Transfer::stage(&root, "chat".into(), 7, files, 0, ticket, &|| first.exists());
        assert!(matches!(result, Err(error) if error == PREPARATION_EXPIRED));
        assert!(!first.parent().unwrap().exists());
    }

    #[test]
    fn guest_attachment_disconnect_and_failed_finish_remove_staging() {
        let temp = tempfile::tempdir().unwrap();
        let root = Dir::open_itself(temp.path()).unwrap();
        let mut transfer = stage(&root, "chat", 5);
        assert!(transfer.chunk(1, "AQ==").is_err());
        assert!(transfer.chunk(0, "AAAAAAAB").is_err());
        assert!(transfer.chunk(0, "AQ==").is_ok());
        let connection = Connection::new();
        let stage = temp.path().join("chat").join(&transfer.stage);
        let client = connection.0.clone();
        assert!(client.register(&transfer.ticket));
        assert!(transfer.publish(&client).is_err());
        let mut active = BTreeMap::from([((client.id, transfer.ticket.clone()), Active { client, transfer })]);
        drop(connection);
        reap(&mut active);
        assert!(!stage.exists());
    }

    #[test]
    fn guest_attachment_quota_evicts_oldest_complete_batches_by_bytes_and_count() {
        let temp = tempfile::tempdir().unwrap();
        let root = Dir::open_itself(temp.path()).unwrap();
        let committed = |chat: &str, size| {
            let mut t = stage(&root, chat, size);
            t.receiving[0].file.set_len(size).unwrap();
            t.chat_dir.rename_child_dir(&t.stage, &t.ticket, &t.stage_id).unwrap();
            t.keep = true;
            temp.path().join(chat).join(t.ticket.clone())
        };
        let older = committed("older", 5);
        File::open(&older).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(60)).unwrap();
        let newer = committed("newer", 5);
        let empty = committed("empty", 0);
        File::open(&empty).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(120)).unwrap();
        let uploading = stage(&root, "ongoing", 20);
        let stage_path = temp.path().join("ongoing").join(&uploading.stage);
        let planned = scan(&root).unwrap();
        assert!(older.exists() && empty.exists());
        make_room(&root, planned, 5, 1);
        assert!(!older.exists());
        assert!(!empty.exists());
        assert!(newer.exists());
        assert!(stage_path.exists());
    }

    #[test]
    fn guest_attachment_scans_and_sweeps_past_foreign_entries() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let root = Dir::open_itself(temp.path()).unwrap();
        let invalid = OsStr::from_bytes(b"\xff");
        std::fs::write(temp.path().join(invalid), b"keep").unwrap();
        symlink(temp.path(), temp.path().join("linked")).unwrap();
        let mut edited = stage(&root, "chat", 0);
        edited.chat_dir.rename_child_dir(&edited.stage, &edited.ticket, &edited.stage_id).unwrap();
        let batch = temp.path().join("chat").join(&edited.ticket);
        std::fs::write(batch.join(invalid), b"keep").unwrap();
        std::fs::set_permissions(batch.join("1-photo.png"), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(&batch, std::fs::Permissions::from_mode(0o555)).unwrap();
        let mut stale = stage(&root, "chat", 0);
        let stale_name = temp.path().join("chat").join(&stale.stage);
        let mut valid = stage(&root, "chat", 0);
        valid.chat_dir.rename_child_dir(&valid.stage, &valid.ticket, &valid.stage_id).unwrap();
        edited.keep = true;
        stale.keep = true;
        valid.keep = true;
        sweep(&root).unwrap();
        assert!(!stale_name.exists());
        symlink(temp.path(), temp.path().join("chat").join("9".repeat(32))).unwrap();
        let batches = scan(&root).unwrap();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches.iter().find(|entry| entry.name == edited.ticket).unwrap().size, 4);
        make_room(&root, batches, 0, 0);
        assert!(!batch.exists());
        assert!(temp.path().join("linked").is_symlink());
    }

    #[test]
    fn guest_attachment_refuses_linked_chat_and_public_storage() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let root = Dir::open_itself(temp.path()).unwrap();
        symlink(other.path(), temp.path().join("chat")).unwrap();
        assert!(root.private_child("chat", true).is_err());
        assert_eq!(std::fs::read_dir(other.path()).unwrap().count(), 0);
        std::fs::create_dir(temp.path().join("public")).unwrap();
        std::fs::set_permissions(temp.path().join("public"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(root.private_child("public", false).is_err());
    }
}
