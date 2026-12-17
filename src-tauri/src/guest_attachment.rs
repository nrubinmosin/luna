//! Per-connection staging for a person's paste or drop into a Linux guest.

use crate::held::Dir;
use base64::{engine::general_purpose::STANDARD, Engine};
use luna_window::guest_attachment::{self as wire, Item, Reply, Request};
use serde_json::Value;
use std::collections::BTreeMap;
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
    Call { client: Arc<Client>, args: Value, answer: Answer },
    Cancel { answer: Answer },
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
            Ok(Work::Call { client, args, answer }) => {
                let result = call(&mut active, client, args).and_then(|reply| serde_json::to_value(reply).map_err(|e| e.to_string()));
                answer(result);
            }
            Ok(Work::Cancel { answer }) => answer(Ok(Value::Null)),
            Ok(Work::Delete { chat, done }) => {
                active.retain(|_, entry| entry.transfer.chat != chat);
                let remove = || {
                    let Some(root) = root(false)? else { return Ok(()) };
                    let Some(dir) = root.private_child(&chat, false)? else { return Ok(()) };
                    root.remove_tree(&chat, Some(&dir.id()?))?;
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
}

impl Client {
    fn register(&self, ticket: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        if !state.connected {
            return false;
        }
        state.ticket = Some(ticket.to_owned());
        true
    }

    fn owns(&self, ticket: &str) -> bool {
        self.state.lock().unwrap().ticket.as_deref() == Some(ticket)
    }

    // Cancel and Insert compete for this ticket. The worker does all disk
    // work before claiming it, so neither the reader nor disconnect can wait
    // on storage, and a canceled ticket cannot make a late PTY write.
    fn release(&self, ticket: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.ticket.as_deref() == Some(ticket) {
            state.ticket = None;
            true
        } else {
            false
        }
    }
}

pub(crate) struct Connection(Arc<Client>);

impl Connection {
    pub(crate) fn new() -> Self {
        Self(Arc::new(Client {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            state: Mutex::new(ClientState { connected: true, ticket: None }),
        }))
    }

    pub(crate) fn submit(&self, args: Value, answer: impl FnOnce(CallResult) + Send + 'static) -> Result<(), String> {
        let is_cancel = args["op"] == "cancel" && args.as_object().is_some_and(|fields| fields.len() == 2);
        let answer = Box::new(answer);
        let work = if let Some(ticket) = args["ticket"].as_str().filter(|ticket| is_cancel && wire::valid_ticket(ticket)) {
            if !self.0.release(ticket) {
                return Err("The attachment transfer is no longer active.".into());
            }
            // The reader revoked the ticket. The worker reaps it before replying.
            Work::Cancel { answer }
        } else {
            Work::Call { client: self.0.clone(), args, answer }
        };
        worker().try_send(work).map_err(|_| "The environment's attachment worker is busy.".into())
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

fn reap(active: &mut BTreeMap<u64, Active>) {
    active.retain(|_, entry| {
        let t = &entry.transfer;
        entry.client.owns(&t.ticket) && !t.expired() && t.session_live()
    });
}

fn call(active: &mut BTreeMap<u64, Active>, client: Arc<Client>, args: Value) -> Result<Reply, String> {
    let id = client.id;
    let request = serde_json::from_value(args).map_err(|_| {
        active.remove(&id);
        "Invalid attachment request."
    })?;
    if !client.state.lock().unwrap().connected {
        return Err("The attachment connection closed.".into());
    }
    let _maintenance = crate::environments::update::guest_command()?;
    let (ticket, action) = match request {
        Request::Begin { chat, generation, files } => {
            if active.len() >= MAX_ACTIVE || active.contains_key(&id) {
                return Err("Another attachment transfer is in progress.".into());
            }
            let transfer = Transfer::begin(chat, generation, files)?;
            let ticket = transfer.ticket.clone();
            if !transfer.session_live() || !client.register(&ticket) {
                return Err("The attachment destination closed during preparation.".into());
            }
            active.insert(id, Active { client, transfer });
            return Ok(Reply::Begun { ticket });
        }
        Request::Chunk { ticket, index, data } => (ticket, Action::Chunk(index, data)),
        Request::Ready { ticket } => (ticket, Action::Ready),
        Request::Insert { ticket, bracketed } => (ticket, Action::Insert(bracketed)),
        Request::Cancel { .. } => return Err("Invalid attachment ticket.".into()),
    };
    if !client.owns(&ticket) || active.get(&id).is_none_or(|entry| entry.transfer.ticket != ticket) {
        return Err("The attachment transfer is no longer active.".into());
    }
    let mut entry = active.remove(&id).expect("checked by the worker");
    let transfer = &mut entry.transfer;
    let reply = match action {
        Action::Chunk(index, data) => transfer.chunk(index, &data)?,
        Action::Ready => transfer.ready()?,
        Action::Insert(bracketed) => return transfer.insert(&client, bracketed),
    };
    transfer.heard = Instant::now();
    active.insert(id, entry);
    Ok(reply)
}

enum Action {
    Chunk(usize, String),
    Ready,
    Insert(bool),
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
    ready: bool,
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
    fn begin(chat: String, generation: u64, files: Vec<Item>) -> Result<Self, String> {
        if !wire::valid_chat(&chat) || !crate::pty::manager().attachment_session(&chat, generation) {
            return Err("The attachment destination chat ended.".into());
        }
        let size = wire::checked_size(&files)?;
        if files.iter().any(|f| f.name != wire::clean_name(&f.name)) {
            return Err("Invalid attachment file name.".into());
        }
        #[cfg(luna_test)]
        pause_store("begin");
        let root = disk(root(true))?.ok_or("Missing attachments folder.")?;
        Self::stage(&root, chat, generation, files, size)
    }

    fn stage(root: &Dir, chat: String, generation: u64, files: Vec<Item>, size: u64) -> Result<Self, String> {
        let chat_dir = disk(root.private_child(&chat, true))?.ok_or("Missing chat attachments folder.")?;
        let ticket = crate::secret::random_hex(16);
        let stage = format!("{STAGE}{ticket}");
        let dir = disk(chat_dir.private_child(&stage, true))?.ok_or("Missing attachment staging folder.")?;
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
            ready: false,
            keep: false,
            started: now,
            heard: now,
        };
        for (index, item) in transfer.files.iter().enumerate() {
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
        if self.ready || encoded.is_empty() || encoded.len() > wire::CHUNK.div_ceil(3) * 4 {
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

    fn ready(&mut self) -> Result<Reply, String> {
        if self.receiving.iter().any(|f| f.left != 0) {
            return Err("The environment did not receive every attachment byte.".into());
        }
        self.ready = true;
        Ok(Reply::Ready { paths: wire::paths(&self.chat, &self.ticket, &self.files) })
    }

    fn insert(&mut self, client: &Client, bracketed: bool) -> Result<Reply, String> {
        if !self.ready {
            return Err("The attachment transfer is incomplete.".into());
        }
        let paths = wire::paths(&self.chat, &self.ticket, &self.files);
        let text = wire::paste_text(&paths, bracketed).ok_or("Invalid attachment paths.")?;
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
        if !client.release(&self.ticket) {
            return Err(stopped());
        }
        crate::pty::write_attachment_paste(self.chat.clone(), self.generation, text)?;
        self.keep = true;
        // Only a published batch whose paste reached its PTY can evict others.
        make_room(&root, batches, QUOTA - self.size, MAX_BATCHES - 1);
        Ok(Reply::Done)
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        if !self.keep && self.chat_dir.remove_tree(&self.stage, Some(&self.stage_id)).is_err() {
            warn("Unable to remove attachment staging files.");
        }
    }
}

fn each_private(
    parent: &Dir,
    accepts: impl Fn(&str) -> bool,
    ignore: impl Fn(&str) -> bool,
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
        match parent.private_child(name, false) {
            Ok(Some(dir)) => skipped |= visit(name, &dir).is_err(),
            Ok(None) => {}
            Err(_) => skipped = true,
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

fn batch_size(batch: &Dir, staging: bool) -> io::Result<u64> {
    let entries = batch.child_names()?;
    let invalid = || io::Error::other("Invalid batch contents");
    if entries.len() > wire::MAX_FILES || (entries.is_empty() && !staging) {
        return Err(invalid());
    }
    let mut size = 0;
    let mut seen = 0u32;
    for entry in &entries {
        let file = entry.to_str().ok_or_else(invalid)?;
        let (index, name) = file.split_once('-').ok_or_else(invalid)?;
        let index = index.parse::<usize>().ok().filter(|i| (1..=entries.len()).contains(i)).ok_or_else(invalid)?;
        let bit = 1 << (index - 1);
        if seen & bit != 0 || wire::clean_name(name) != name || wire::file_name(index - 1, name) != file {
            return Err(invalid());
        }
        seen |= bit;
        let bytes = batch.private_file_len(file)?;
        if bytes > wire::MAX_FILE {
            return Err(invalid());
        }
        size += bytes;
    }
    if size > wire::MAX_BATCH {
        return Err(invalid());
    }
    Ok(size)
}

fn sweep(root: &Dir) -> io::Result<()> {
    each_private(
        root,
        wire::valid_chat,
        |_| false,
        |_, chat| {
            each_private(chat, pending, wire::valid_ticket, |name, stage| {
                batch_size(stage, true)?;
                chat.remove_tree(name, Some(&stage.id()?))?;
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
    each_private(
        root,
        wire::valid_chat,
        |_| false,
        |chat, dir| {
            each_private(dir, wire::valid_ticket, pending, |name, batch| {
                batches.push(Batch {
                    modified: batch.modified()?,
                    chat: chat.into(),
                    name: name.into(),
                    id: batch.id()?,
                    size: batch_size(batch, false)?,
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
            let Some(chat) = root.private_child(&batch.chat, false)? else { return Ok(()) };
            let Some(dir) = chat.private_child(&batch.name, false)? else { return Ok(()) };
            if dir.id()? != batch.id {
                return Err(io::Error::other("Replaced batch"));
            }
            batch_size(&dir, false)?;
            chat.remove_tree(&batch.name, Some(&batch.id))?;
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

    fn stage(root: &Dir, chat: &str, size: u64) -> Transfer {
        Transfer::stage(root, chat.into(), 7, vec![Item { name: "photo.png".into(), size }], size).unwrap()
    }

    #[test]
    fn guest_attachment_disconnect_and_failed_finish_remove_staging() {
        let temp = tempfile::tempdir().unwrap();
        let root = Dir::open_itself(temp.path()).unwrap();
        let mut transfer = stage(&root, "chat", 5);
        assert!(transfer.chunk(1, "AQ==").is_err());
        assert!(transfer.chunk(0, "AAAAAAAB").is_err());
        assert!(transfer.chunk(0, "AQ==").is_ok());
        assert!(transfer.ready().is_err());
        let connection = Connection::new();
        let stage = temp.path().join("chat").join(&transfer.stage);
        let client = connection.0.clone();
        assert!(client.register(&transfer.ticket));
        let mut active = BTreeMap::from([(client.id, Active { client, transfer })]);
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
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = Dir::open_itself(temp.path()).unwrap();
        let invalid = OsStr::from_bytes(b"\xff");
        std::fs::write(temp.path().join(invalid), b"keep").unwrap();
        symlink(temp.path(), temp.path().join("linked")).unwrap();
        let mut bad = stage(&root, "chat", 0);
        let bad_name = temp.path().join("chat").join(&bad.stage);
        std::fs::write(bad_name.join(invalid), b"keep").unwrap();
        let mut stale = stage(&root, "chat", 0);
        let stale_name = temp.path().join("chat").join(&stale.stage);
        let mut valid = stage(&root, "chat", 0);
        valid.chat_dir.rename_child_dir(&valid.stage, &valid.ticket, &valid.stage_id).unwrap();
        bad.keep = true;
        stale.keep = true;
        valid.keep = true;
        sweep(&root).unwrap();
        assert!(!stale_name.exists());
        assert!(bad_name.exists());
        bad.chat_dir.rename_child_dir(&bad.stage, &bad.ticket, &bad.stage_id).unwrap();
        symlink(temp.path(), temp.path().join("chat").join("9".repeat(32))).unwrap();
        assert_eq!(scan(&root).unwrap().len(), 1);
        assert!(temp.path().join("chat").join(&bad.ticket).join(invalid).exists());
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
