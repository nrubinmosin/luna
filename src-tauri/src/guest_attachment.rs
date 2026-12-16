//! Per-connection staging for a person's paste or drop into a Linux guest.

use crate::held::{Dir, EntryKind};
use base64::{engine::general_purpose::STANDARD, Engine};
use luna_window::guest_attachment::{self as wire, Item, Reply, Request};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

const QUOTA: u64 = 1 << 30;
const MAX_ACTIVE: usize = 4;
const IDLE: Duration = Duration::from_secs(30);
const MAX_AGE: Duration = Duration::from_secs(300);
const STAGE: &str = ".pending-";
static NEXT: AtomicU64 = AtomicU64::new(1);
static ACTIVE: Mutex<BTreeMap<u64, Transfer>> = Mutex::new(BTreeMap::new());

fn active() -> MutexGuard<'static, BTreeMap<u64, Transfer>> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
}

fn root(make: bool) -> io::Result<Option<Dir>> {
    Dir::viewer_root(&crate::paths::data_dir())?.private_child("attachments", make)
}

pub(crate) fn start() {
    if crate::core_volume::root().is_none() {
        return;
    }
    if let Err(e) = sweep() {
        crate::log::warn("attachments", &format!("staging cleanup: {e}"));
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(2));
        active().retain(|_, t| !t.expired() && t.session_live());
    });
}

fn sweep() -> io::Result<()> {
    let Some(root) = root(false)? else { return Ok(()) };
    for chat in root.named_directories(wire::valid_chat)? {
        let Some(dir) = root.private_child(&chat, false)? else { continue };
        for stage in dir.named_directories(|n| n.strip_prefix(STAGE).is_some_and(wire::valid_ticket))? {
            let _ = dir.remove_tree(&stage, None)?;
        }
    }
    Ok(())
}

pub(crate) fn delete_chat(chat: &str) {
    if crate::core_volume::root().is_none() || !wire::valid_chat(chat) {
        return;
    }
    let mut transfers = active();
    transfers.retain(|_, t| t.chat != chat);
    if let Err(e) = root(false).and_then(|root| root.map_or(Ok(false), |root| root.remove_tree(chat, None))) {
        crate::log::warn("attachments", &format!("chat cleanup: {e}"));
    }
}

pub(crate) struct Connection(u64);

impl Connection {
    pub(crate) fn new() -> Self {
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) fn call(&self, args: Value) -> Result<Value, String> {
        if crate::core_volume::root().is_none() {
            return Err("Attachments require an environment core.".into());
        }
        let _maintenance = crate::environments::update::guest_command()?;
        let mut transfers = active();
        let request = match serde_json::from_value(args) {
            Ok(request) => request,
            Err(_) => {
                transfers.remove(&self.0);
                return Err("Invalid attachment request.".into());
            }
        };
        let reply = self.apply(&mut transfers, request)?;
        serde_json::to_value(reply).map_err(|e| e.to_string())
    }

    fn apply(&self, transfers: &mut BTreeMap<u64, Transfer>, request: Request) -> Result<Reply, String> {
        let (ticket, action) = match request {
            Request::Begin { chat, generation, files } => {
                if transfers.len() >= MAX_ACTIVE || transfers.contains_key(&self.0) {
                    return Err("Another attachment transfer is in progress.".into());
                }
                let reserved = transfers.values().map(|t| t.size).sum();
                let transfer = Transfer::begin(chat, generation, files, reserved)?;
                let ticket = transfer.ticket.clone();
                transfers.insert(self.0, transfer);
                return Ok(Reply::Begun { ticket });
            }
            Request::Chunk { ticket, index, data } => (ticket, Action::Chunk(index, data)),
            Request::Ready { ticket } => (ticket, Action::Ready),
            Request::Insert { ticket, bracketed } => (ticket, Action::Insert(bracketed)),
            Request::Cancel { ticket } => (ticket, Action::Cancel),
        };
        if transfers.get(&self.0).is_none_or(|t| t.ticket != ticket) {
            return Err("The attachment transfer is no longer active.".into());
        }
        let mut transfer = transfers.remove(&self.0).expect("transfer checked under lock");
        if matches!(action, Action::Cancel) {
            return Ok(Reply::Done);
        }
        if transfer.expired() || !transfer.session_live() {
            return Err("The attachment destination chat ended or the transfer timed out.".into());
        }
        let reply = match action {
            Action::Chunk(index, data) => transfer.chunk(index, &data)?,
            Action::Ready => transfer.ready()?,
            Action::Insert(bracketed) => return transfer.insert(bracketed),
            Action::Cancel => unreachable!(),
        };
        transfer.heard = Instant::now();
        transfers.insert(self.0, transfer);
        Ok(reply)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        active().remove(&self.0);
    }
}

enum Action {
    Chunk(usize, String),
    Ready,
    Insert(bool),
    Cancel,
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
    result.map_err(|e| {
        crate::log::warn("attachments", &format!("storage: {e}"));
        "Unable to write the environment's attachments.".into()
    })
}

impl Transfer {
    fn begin(chat: String, generation: u64, files: Vec<Item>, reserved: u64) -> Result<Self, String> {
        if !wire::valid_chat(&chat) || !crate::pty::manager().attachment_session(&chat, generation) {
            return Err("The attachment destination chat ended.".into());
        }
        let size = wire::checked_size(&files)?;
        if files.iter().any(|f| f.name != wire::clean_name(&f.name)) {
            return Err("Invalid attachment file name.".into());
        }
        let root = disk(root(true))?.ok_or("Missing attachments folder.")?;
        disk(make_room(&root, QUOTA - reserved - size))?;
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

    fn insert(mut self, bracketed: bool) -> Result<Reply, String> {
        if !self.ready {
            return Err("The attachment transfer is incomplete.".into());
        }
        let paths = wire::paths(&self.chat, &self.ticket, &self.files);
        let text = wire::paste_text(&paths, bracketed).ok_or("Invalid attachment paths.")?;
        disk(self.chat_dir.rename_child_dir(&self.stage, &self.ticket, &self.stage_id))?;
        self.stage.clone_from(&self.ticket);
        crate::pty::write_attachment_paste(self.chat.clone(), self.generation, text)?;
        self.keep = true;
        Ok(Reply::Done)
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        if !self.keep {
            if let Err(e) = self.chat_dir.remove_tree(&self.stage, Some(&self.stage_id)) {
                crate::log::warn("attachments", &format!("staging cleanup: {e}"));
            }
        }
    }
}

fn make_room(root: &Dir, limit: u64) -> io::Result<()> {
    let mut total = 0u64;
    let mut batches = Vec::new();
    for chat in root.named_directories(wire::valid_chat)? {
        let Some(dir) = root.private_child(&chat, false)? else { continue };
        for name in dir.named_directories(wire::valid_ticket)? {
            let Some(batch) = dir.private_child(&name, false)? else { continue };
            let mut size = 0u64;
            for (file, kind) in batch.entries()? {
                if kind == EntryKind::File {
                    if let Some(file) = batch.open_file(&file)? {
                        size = size.saturating_add(file.metadata()?.len());
                    }
                }
            }
            total = total.saturating_add(size);
            batches.push((batch.modified().unwrap_or(SystemTime::UNIX_EPOCH), chat.clone(), name, batch.id()?, size));
        }
    }
    batches.sort_unstable();
    for (_, chat, name, id, size) in batches {
        if total <= limit {
            break;
        }
        if let Some(dir) = root.private_child(&chat, false)? {
            dir.remove_tree(&name, Some(&id))?;
        }
        total = total.saturating_sub(size);
    }
    Ok(())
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
        let stage = transfer.stage.clone();
        active().insert(connection.0, transfer);
        drop(connection);
        assert!(!temp.path().join("chat").join(stage).exists());
    }

    #[test]
    fn guest_attachment_quota_evicts_oldest_committed_batch_and_keeps_staging() {
        let temp = tempfile::tempdir().unwrap();
        let root = Dir::open_itself(temp.path()).unwrap();
        let committed = |chat: &str| {
            let mut t = stage(&root, chat, 5);
            t.receiving[0].file.set_len(5).unwrap();
            t.chat_dir.rename_child_dir(&t.stage, &t.ticket, &t.stage_id).unwrap();
            t.keep = true;
            temp.path().join(chat).join(t.ticket.clone())
        };
        let older = committed("older");
        File::open(&older).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(60)).unwrap();
        let newer = committed("newer");
        let uploading = stage(&root, "ongoing", 20);
        let stage_path = temp.path().join("ongoing").join(&uploading.stage);
        make_room(&root, 5).unwrap();
        assert!(!older.exists());
        assert!(newer.exists());
        assert!(stage_path.exists());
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
