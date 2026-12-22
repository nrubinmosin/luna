//! Per-connection staging for a person's paste or drop into a Linux guest.

use crate::held::Dir;
use base64::{engine::general_purpose::STANDARD, Engine};
use luna_window::guest_attachment::{self as wire, Item, Reply, Request};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{self, Read, Write};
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
const RETENTION: Duration = Duration::from_secs(5 * 24 * 60 * 60);
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
const STAGE: &str = ".pending-";
const REMOVING: &str = ".removing-";
const SHORT: &str = "short-";
const PAYLOAD: &str = "payload";
const PAYLOAD_INODE: &str = ".payload-inode";
const RECORD: &str = ".published";
const RECORD_TEMP: &str = ".publishing";
const LEGACY_RECORD: &str = ".legacy-published";
static NEXT: AtomicU64 = AtomicU64::new(1);

fn root(make: bool, short: bool) -> io::Result<Option<Dir>> {
    let name = if short { "attachment-records" } else { "attachments" };
    Dir::viewer_root(&crate::paths::data_dir())?.private_child(name, make)
}

fn pasted_root(make: bool) -> io::Result<Option<Dir>> {
    let Some(home) = crate::core_volume::root() else { return Ok(None) };
    Dir::viewer_root(home)?.private_child(wire::PASTED, make)
}

fn prepare_pasted(home: &Dir) -> Result<Dir, String> {
    home.private_child(wire::PASTED, true).ok().flatten().ok_or_else(|| wire::UNUSABLE_PASTED.into())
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
    if let Err(why) = migrate_records() {
        warn(&why);
    }
    sweep_stores(true);
    let mut last_sweep = Instant::now();
    let mut active = BTreeMap::new();
    loop {
        let next = receive.recv_timeout(Duration::from_secs(2));
        reap(&mut active);
        if last_sweep.elapsed() >= SWEEP_INTERVAL {
            sweep_stores(false);
            last_sweep = Instant::now();
        }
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
                for short in [false, true] {
                    let remove = || {
                        let Some(root) = root(false, short)? else { return Ok(()) };
                        delete(&root, &pasted_root(false), &chat)
                    };
                    if remove().is_err() {
                        warn("Some of a chat's attachments could not be removed.");
                    }
                }
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn sweep_stores(startup: bool) {
    let now = SystemTime::now();
    let pasted = pasted_root(false);
    let results = [false, true].map(|short| {
        let Some(root) = root(false, short)? else { return Ok(false) };
        sweep(&root, &pasted, startup, now)
    });
    if results.into_iter().any(|result| !matches!(result, Ok(false))) {
        warn("Skipped an unexpected or unreadable attachment entry during the sweep.");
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
            Some("begin" | "begin_short") => {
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
    let request = serde_json::from_value(args).map_err(|_| wire::INVALID_REQUEST)?;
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
    let short = matches!(&request, Request::BeginShort { .. });
    let (ticket, action) = match request {
        Request::Begin { chat, generation, files, ticket, .. } | Request::BeginShort { chat, generation, files, ticket, .. } => {
            let canceled = || deadline.is_none_or(|deadline| Instant::now() >= deadline) || !client.owns(&ticket);
            let begin = || {
                if canceled() {
                    return Err(PREPARATION_EXPIRED.into());
                }
                if active.values().filter(|entry| !entry.transfer.keep).count() >= MAX_ACTIVE {
                    return Err("Another attachment transfer is in progress.".into());
                }
                let transfer = Transfer::begin(chat, generation, files, ticket.clone(), short, &canceled)?;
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
    name: String,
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
    stage_dir: Dir,
    stage_id: String,
    files: Vec<Item>,
    short_path: bool,
    short: Option<(Dir, Dir)>, // The public root and the payload opened at preparation.
    published: Option<(Dir, Published)>,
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
    fn begin(
        chat: String,
        generation: u64,
        files: Vec<Item>,
        ticket: String,
        short: bool,
        canceled: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        if !wire::valid_chat(&chat) || !crate::pty::manager().attachment_session(&chat, generation) {
            return Err("The attachment destination chat ended.".into());
        }
        #[cfg(luna_test)]
        pause_store("begin");
        if canceled() {
            return Err(PREPARATION_EXPIRED.into());
        }
        let pasted = if short {
            let home = crate::core_volume::root().ok_or("Missing environment home.")?;
            Some(prepare_pasted(&disk(Dir::viewer_root(home))?)?)
        } else {
            None
        };
        let root = disk(root(true, short))?.ok_or("Missing attachments folder.")?;
        Self::stage(&root, chat, generation, files, ticket, pasted, canceled)
    }

    fn stage(
        root: &Dir,
        chat: String,
        generation: u64,
        files: Vec<Item>,
        ticket: String,
        pasted: Option<Dir>,
        canceled: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        let size = wire::checked_size(&files)?;
        let clean = if pasted.is_some() { wire::short_name } else { wire::clean_name };
        if files.iter().any(|f| f.name != clean(&f.name)) {
            return Err("Invalid attachment file name.".into());
        }
        if canceled() {
            return Err(PREPARATION_EXPIRED.into());
        }
        let chat_dir = disk(root.private_child(&chat, true))?.ok_or("Missing chat attachments folder.")?;
        if canceled() {
            return Err(PREPARATION_EXPIRED.into());
        }
        let stage = format!("{STAGE}{}{ticket}", if pasted.is_some() { SHORT } else { "" });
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
            stage_dir: dir,
            stage_id,
            files,
            short_path: pasted.is_some(),
            short: None,
            published: None,
            receiving: Vec::new(),
            keep: false,
            started: now,
            heard: now,
        };
        let (dir, names) = if let Some(pasted) = pasted {
            disk(transfer.stage_dir.create_private_directory(PAYLOAD))?;
            let payload = disk(transfer.stage_dir.private_child(PAYLOAD, false))?.ok_or("Missing attachment payload folder.")?;
            transfer.short = Some((pasted, payload));
            let payload = &transfer.short.as_ref().expect("held payload").1;
            disk(record_payload(&transfer.stage_dir, payload))?;
            (payload, wire::short_names(&transfer.files))
        } else {
            let names = transfer.files.iter().enumerate().map(|(index, item)| wire::file_name(index, &item.name)).collect();
            (&transfer.stage_dir, names)
        };
        for (name, item) in names.into_iter().zip(&transfer.files) {
            if canceled() {
                return Err(PREPARATION_EXPIRED.into());
            }
            let file = disk(dir.create_new(&name, true))?;
            transfer.receiving.push(Receiving { name, file, left: item.size });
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
        let store = disk(root(false, self.short_path))?.ok_or("Missing attachments folder.")?;
        let pasted = pasted_root(false);
        let other = if self.short_path || pasted.is_ok() { disk(root(false, !self.short_path))? } else { None };
        let mut batches = disk(scan(&store, &pasted, self.short_path || pasted.is_ok()))?;
        if let Some(other) = &other {
            let mut other_batches = disk(scan(other, &pasted, true))?;
            other_batches.iter_mut().for_each(|batch| batch.other = true);
            batches.extend(other_batches);
            batches.sort_unstable();
        }
        #[cfg(luna_test)]
        pause_store("publish");
        let stopped = || "The attachment transfer is no longer active.".to_owned();
        if !client.owns(&self.ticket) || self.expired() || !self.session_live() {
            return Err(stopped());
        }
        let paths = if let Some((held, payload)) = &self.short {
            let current = pasted.as_ref().ok().and_then(Option::as_ref).ok_or("The environment's pasted folder changed.")?;
            if disk(current.id())? != disk(held.id())? {
                return Err(stopped());
            }
            let held_pasted = disk(held.try_clone())?;
            disk(self.chat_dir.sync())?;
            let published = disk(publish_short(&self.stage_dir, payload, held, &self.receiving, &self.ticket))?;
            let paths = wire::short_paths(&published.name, &self.files);
            self.published = Some((held_pasted, published));
            disk(held.sync())?;
            paths
        } else {
            disk(check_payload(&self.stage_dir, &self.receiving))?;
            disk(write_inode(&self.stage_dir, LEGACY_RECORD, disk(self.stage_dir.attachment_inode())?))?;
            wire::paths(&self.chat, &self.ticket, &self.files)
        };
        let committed = if self.short_path { format!("{SHORT}{}", self.ticket) } else { self.ticket.clone() };
        disk(self.chat_dir.publish_attachment_dir(&self.stage, &self.stage_dir, &self.chat_dir, &committed))?;
        self.stage = committed;
        if self.short_path {
            disk(self.chat_dir.sync())?;
        }
        if !client.owns(&self.ticket) {
            return Err(stopped());
        }
        if !make_room(&store, other.as_ref(), &pasted, batches, QUOTA - self.size, MAX_BATCHES - 1) {
            return Err("The environment could not free enough attachment storage.".into());
        }
        if let Some((held, published)) = &self.published {
            let current = pasted_root(false);
            let root = current.as_ref().ok().and_then(Option::as_ref).ok_or_else(stopped)?;
            if !root.same_directory(held) || disk(published.dir(&current))?.is_none() {
                return Err(stopped());
            }
        }
        self.keep = true;
        Ok(Reply::Published { paths })
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        let remove = || {
            if self.short_path {
                if let Some((_, payload)) = &self.short {
                    check_payload(payload, &self.receiving)?;
                }
                let pasted = self.short.as_ref().map(|(root, _)| root.try_clone()).transpose();
                let expected = self.short.as_ref().map(|(_, payload)| payload.attachment_inode()).transpose()?;
                let staged = staged_payload(&self.stage_dir, expected)?.is_some();
                let record = Published::read(&self.stage_dir, &self.ticket)?;
                if let Some((record, _)) = &record {
                    if Some(record.inode) != expected {
                        return Err(io::Error::other("The attachment record changed"));
                    }
                }
                let removing = mark_short_removal(&self.chat_dir, &self.stage, &self.stage_dir)?;
                if staged {
                    self.stage_dir.remove_single_file(RECORD)?;
                    self.stage_dir.sync()?;
                } else if let Some((root, published)) = &self.published {
                    published.remove(&root.try_clone().map(Some))?;
                } else if let Some((record, _)) = record {
                    record.remove(&pasted)?;
                }
                remove_short_stage(&self.chat_dir, &removing, &self.stage_dir, expected)?;
                return Ok(false);
            }
            self.chat_dir.remove_attachment_tree(&self.stage, &self.stage_id)
        };
        if remove().is_err() {
            warn("Unable to remove attachment staging files.");
        }
    }
}

#[derive(Clone, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Published {
    name: String,
    inode: u64,
}

impl Published {
    fn read(batch: &Dir, ticket: &str) -> io::Result<Option<(Self, SystemTime)>> {
        let Some(file) = batch.open_file(RECORD)? else { return Ok(None) };
        batch.check_attachment_file(RECORD, &file)?;
        let published = file.metadata()?.modified()?;
        let mut bytes = Vec::new();
        file.take(1025).read_to_end(&mut bytes)?;
        if bytes.len() > 1024 {
            return Err(io::Error::other("Oversized attachment record"));
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Record {
            name: String,
            inode: Option<u64>,
            id: Option<String>,
        }
        let value: Record = serde_json::from_slice(&bytes)?;
        let inode = match (value.inode, value.id) {
            (Some(inode), None) => Some(inode),
            (None, Some(id)) => id.split_once(':').and_then(|(device, inode)| {
                u64::from_str_radix(device, 16).ok()?;
                u64::from_str_radix(inode, 16).ok()
            }),
            _ => None,
        };
        let inode = inode.filter(|n| *n != 0).ok_or_else(|| io::Error::other("Invalid attachment identity"))?;
        if !wire::short_ids(ticket).any(|name| name == value.name) {
            return Err(io::Error::other("Invalid attachment record"));
        }
        Ok(Some((Self { name: value.name, inode }, published)))
    }

    fn dir(&self, pasted: &io::Result<Option<Dir>>) -> io::Result<Option<Dir>> {
        let pasted = pasted
            .as_ref()
            .map_err(|why| io::Error::other(why.to_string()))?
            .as_ref()
            .ok_or_else(|| io::Error::other("The published attachment root is missing"))?;
        match pasted.attachment_child(&self.name) {
            Ok(Some(dir)) if dir.attachment_inode()? == self.inode => Ok(Some(dir)),
            Ok(Some(_)) => Err(io::Error::other("The published attachment directory changed")),
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn remove(&self, pasted: &io::Result<Option<Dir>>) -> io::Result<()> {
        let dir = self.dir(pasted)?;
        let Some(pasted) = pasted.as_ref().ok().and_then(Option::as_ref) else {
            return Err(io::Error::other("The published attachment root is missing"));
        };
        if let Some(dir) = dir {
            pasted.remove_attachment_tree(&self.name, &dir.id()?)?;
        }
        pasted.sync()
    }
}

fn check_payload(payload: &Dir, files: &[Receiving]) -> io::Result<()> {
    if payload.child_names()?.len() != files.len() {
        return Err(io::Error::other("The attachment payload changed"));
    }
    files.iter().try_for_each(|file| payload.check_attachment_file(&file.name, &file.file))
}

fn publish_short(stage: &Dir, payload: &Dir, pasted: &Dir, files: &[Receiving], ticket: &str) -> io::Result<Published> {
    check_payload(payload, files)?;
    let inode = payload.attachment_inode()?;
    for candidate in wire::short_ids(ticket) {
        let record = Published { name: candidate.into(), inode };
        let mut file = stage.create_new(RECORD_TEMP, true)?;
        serde_json::to_writer(&mut file, &record)?;
        // Recovery reads only a complete record. It has to be in place
        // before the payload moves out of the staging directory.
        file.sync_all()?;
        stage.move_file(RECORD_TEMP, stage, RECORD)?;
        stage.sync()?;
        check_payload(payload, files)?;
        match stage.publish_attachment_dir(PAYLOAD, payload, pasted, candidate) {
            Ok(()) => {
                check_payload(payload, files)?;
                return Ok(record);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => stage.remove_single_file(RECORD)?,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("No free attachment folder"))
}

fn each_directory(
    parent: &Dir,
    accepts: impl Fn(&str) -> bool,
    ignore: impl Fn(&str) -> bool,
    private: bool,
    mut visit: impl FnMut(&str, &Dir) -> io::Result<()>,
) -> io::Result<bool> {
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
    Ok(skipped)
}

fn pending(name: &str) -> bool {
    name.strip_prefix(STAGE).is_some_and(committed)
}

fn short_ticket(name: &str) -> Option<&str> {
    name.strip_prefix(SHORT).filter(|ticket| wire::valid_ticket(ticket))
}

fn committed(name: &str) -> bool {
    wire::valid_ticket(name) || short_ticket(name).is_some()
}

fn removing_short(name: &str) -> bool {
    name.strip_prefix(REMOVING).and_then(|original| short_ticket(original.strip_prefix(STAGE).unwrap_or(original))).is_some()
}

fn batch_name(name: &str) -> bool {
    committed(name) || pending(name) || removing_short(name)
}

fn migrate_records() -> Result<(), String> {
    let Some(legacy) = disk(root(false, false))? else { return Ok(()) };
    disk(migrate_records_from(&legacy, || root(true, true)?.ok_or(io::ErrorKind::NotFound.into())))
}

fn migrate_records_from(legacy: &Dir, index: impl Fn() -> io::Result<Dir>) -> io::Result<()> {
    if each_directory(
        legacy,
        wire::valid_chat,
        |_| false,
        true,
        |chat, dir| {
            for entry in dir.child_names()? {
                let Some(name) = entry.to_str().filter(|name| short_ticket(name.strip_prefix(STAGE).unwrap_or(name)).is_some()) else {
                    continue;
                };
                let Some(batch) = dir.private_child(name, false)? else { continue };
                let index = index()?;
                let target = index.private_child(chat, true)?.ok_or(io::ErrorKind::NotFound)?;
                dir.publish_attachment_dir(name, &batch, &target, name)?;
            }
            Ok(())
        },
    )? {
        return Err(io::Error::other("Some attachment records could not be migrated"));
    }
    Ok(())
}

fn record_payload(stage: &Dir, payload: &Dir) -> io::Result<()> {
    write_inode(stage, PAYLOAD_INODE, payload.attachment_inode()?)
}

fn write_inode(dir: &Dir, name: &str, inode: u64) -> io::Result<()> {
    let mut file = dir.create_new(name, true)?;
    file.write_all(&inode.to_le_bytes())?;
    file.sync_all()?;
    dir.sync()
}

fn mark_short_removal(parent: &Dir, name: &str, stage: &Dir) -> io::Result<String> {
    let removing = if removing_short(name) {
        name.to_owned()
    } else {
        let removing = format!("{REMOVING}{name}");
        parent.publish_attachment_dir(name, stage, parent, &removing)?;
        removing
    };
    // The marker must survive an interruption after the publication record is gone.
    parent.sync()?;
    Ok(removing)
}

fn staged_payload(stage: &Dir, expected: Option<u64>) -> io::Result<Option<Dir>> {
    let payload = stage.attachment_child(PAYLOAD)?;
    if let Some(payload) = &payload {
        if Some(payload.attachment_inode()?) != expected {
            return Err(io::Error::other("The staged attachment directory changed"));
        }
    }
    Ok(payload)
}

fn remove_short_stage(parent: &Dir, name: &str, stage: &Dir, expected: Option<u64>) -> io::Result<()> {
    if let Some(payload) = staged_payload(stage, expected)? {
        stage.remove_attachment_tree(PAYLOAD, &payload.id()?)?;
    }
    for record in [RECORD_TEMP, PAYLOAD_INODE, RECORD] {
        stage.remove_single_file(record)?;
    }
    parent.remove_empty_child(name, &stage.id()?)
}

fn staged_inode(stage: &Dir) -> io::Result<Option<u64>> {
    Ok(read_inode(stage, PAYLOAD_INODE)?.map(|(inode, _)| inode))
}

fn read_inode(dir: &Dir, name: &str) -> io::Result<Option<(u64, SystemTime)>> {
    let Some(mut file) = dir.open_file(name)? else { return Ok(None) };
    dir.check_attachment_file(name, &file)?;
    let meta = file.metadata()?;
    let mut bytes = [0; 8];
    if meta.len() != bytes.len() as u64 {
        return Err(io::Error::other("Invalid attachment identity record"));
    }
    file.read_exact(&mut bytes)?;
    Ok(Some((u64::from_le_bytes(bytes), meta.modified()?)))
}

fn remove_batch(parent: &Dir, name: &str, dir: &Dir, pasted: &io::Result<Option<Dir>>) -> io::Result<()> {
    let original = name.strip_prefix(REMOVING).unwrap_or(name);
    if let Some(ticket) = short_ticket(original.strip_prefix(STAGE).unwrap_or(original)) {
        let inode = staged_inode(dir)?;
        let still_staged = staged_payload(dir, inode)?.is_some() && pending(original);
        let record = if still_staged {
            None
        } else {
            match Published::read(dir, ticket)? {
                Some((record, _)) if inode.is_none_or(|expected| expected == record.inode) => Some(record),
                None if pending(original) || removing_short(name) => None,
                _ => return Err(io::Error::other("The attachment record is missing or changed")),
            }
        };
        let removing = mark_short_removal(parent, name, dir)?;
        if still_staged {
            // This record only describes an intended move. Retire it while
            // the staged inode still proves the move never happened.
            dir.remove_single_file(RECORD)?;
            dir.sync()?;
        }
        if let Some(record) = record {
            record.remove(pasted)?;
        }
        remove_short_stage(parent, &removing, dir, inode)?;
    } else {
        legacy_record(dir)?;
        parent.remove_attachment_tree(name, &dir.id()?)?;
    }
    Ok(())
}

fn delete(root: &Dir, pasted: &io::Result<Option<Dir>>, chat: &str) -> io::Result<()> {
    let Some(dir) = root.private_child(chat, false)? else { return Ok(()) };
    let mut failed = false;
    for entry in dir.child_names()? {
        let Some(name) = entry.to_str().filter(|name| batch_name(name)) else { continue };
        if let Ok(Some(batch)) = dir.attachment_child(name) {
            failed |= remove_batch(&dir, name, &batch, pasted).is_err();
        }
    }
    if failed {
        return Err(io::Error::other("An attachment batch could not be removed"));
    }
    root.remove_attachment_tree(chat, &dir.id()?)?;
    Ok(())
}

fn legacy_record(dir: &Dir) -> io::Result<Option<SystemTime>> {
    let Some((inode, published)) = read_inode(dir, LEGACY_RECORD)? else { return Ok(None) };
    if inode != dir.attachment_inode()? {
        return Err(io::Error::other("The legacy attachment directory changed"));
    }
    Ok(Some(published))
}

fn expire_legacy(parent: &Dir, name: &str, dir: &Dir, expired: impl Fn(SystemTime) -> bool) -> io::Result<()> {
    let recorded = legacy_record(dir)?;
    if recorded.is_some_and(|published| !expired(published)) {
        return Ok(());
    }
    let mut files = Vec::new();
    for entry in dir.child_names()? {
        let Some(name) = entry.to_str() else { continue };
        let Some((prefix, suffix)) = name.split_once('-') else { continue };
        let Some(index) = prefix.parse::<usize>().ok().filter(|index| (1..=wire::MAX_FILES).contains(index)) else { continue };
        if name != wire::file_name(index - 1, &wire::clean_name(suffix)) {
            continue;
        }
        if let Ok(Some(file)) = dir.open_file(name) {
            dir.check_attachment_file(name, &file)?;
            files.push((name.to_owned(), file));
        }
    }
    if recorded.is_none() {
        // The original layout had no timestamp. A foreign file changes the
        // folder's mtime, so use the newest Luna-numbered file instead.
        let mut newest = None;
        for (_, file) in &files {
            let modified = file.metadata()?.modified()?;
            newest = Some(newest.map_or(modified, |time: SystemTime| time.max(modified)));
        }
        if !newest.is_some_and(expired) {
            return Ok(());
        }
    }
    for (name, file) in files {
        dir.remove_staged(&file, &name);
    }
    if dir.child_names()?.iter().all(|entry| recorded.is_some() && entry == LEGACY_RECORD) {
        dir.remove_single_file(LEGACY_RECORD)?;
        parent.remove_empty_child(name, &dir.id()?)?;
    }
    Ok(())
}

fn sweep(root: &Dir, pasted: &io::Result<Option<Dir>>, startup: bool, now: SystemTime) -> io::Result<bool> {
    let mut skipped = false;
    let chat_skipped = each_directory(
        root,
        wire::valid_chat,
        |_| false,
        true,
        |_, chat| {
            skipped |= each_directory(
                chat,
                batch_name,
                |name| !startup && pending(name),
                true,
                |name, batch| {
                    if pending(name) || removing_short(name) {
                        return remove_batch(chat, name, batch, pasted);
                    }
                    let expired = |published| now.duration_since(published).is_ok_and(|age| age >= RETENTION);
                    if let Some(ticket) = short_ticket(name) {
                        let (_, published) =
                            Published::read(batch, ticket)?.ok_or_else(|| io::Error::other("Missing attachment record"))?;
                        if expired(published) {
                            remove_batch(chat, name, batch, pasted)?;
                        }
                    } else {
                        expire_legacy(chat, name, batch, expired)?;
                    }
                    Ok(())
                },
            )?;
            Ok(())
        },
    )?;
    Ok(skipped || chat_skipped)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Batch {
    modified: SystemTime,
    chat: String,
    name: String,
    id: String,
    size: u64,
    unreadable: bool,
    other: bool,
}

fn scan(root: &Dir, pasted: &io::Result<Option<Dir>>, include_short: bool) -> io::Result<Vec<Batch>> {
    #[cfg(luna_test)]
    pause_store("scan");
    let mut batches = Vec::new();
    let mut skipped = false;
    let chat_skipped = each_directory(
        root,
        wire::valid_chat,
        |_| false,
        false,
        |chat, dir| {
            skipped |= each_directory(
                dir,
                batch_name,
                |_| false,
                false,
                |name, batch| {
                    let original = name.strip_prefix(REMOVING).unwrap_or(name);
                    let short = short_ticket(original.strip_prefix(STAGE).unwrap_or(original));
                    if short.is_some() && !include_short || short.is_none() && pending(name) {
                        return Ok(());
                    }
                    if pending(name)
                    && batch.open_file(RECORD).is_ok_and(|record| record.is_none())
                    && batch.attachment_child(PAYLOAD).is_ok_and(|payload| {
                        payload.is_none_or(|dir| matches!((dir.attachment_inode(), staged_inode(batch)), (Ok(actual), Ok(Some(expected))) if actual == expected))
                    })
                {
                    return Ok(());
                }
                    let measure = || {
                        let Some(ticket) = short else { return batch.attachment_bytes() };
                        match Published::read(batch, ticket)? {
                            Some((record, _)) => record.dir(pasted)?.map_or(Ok(0), |dir| dir.attachment_bytes()),
                            None if pending(name) => batch.attachment_bytes(),
                            None => Err(io::Error::other("Missing attachment record")),
                        }
                    };
                    let measured = measure();
                    let unreadable = measured.is_err() || removing_short(name);
                    skipped |= unreadable;
                    let size = measured.unwrap_or_else(|_| batch.attachment_bytes().unwrap_or(0));
                    batches.push(Batch {
                        modified: batch.modified()?,
                        chat: chat.into(),
                        name: name.into(),
                        id: batch.id()?,
                        size,
                        unreadable,
                        other: false,
                    });
                    Ok(())
                },
            )?;
            Ok(())
        },
    )?;
    if skipped || chat_skipped {
        warn("Skipped an unexpected or unreadable attachment entry.");
    }
    batches.sort_unstable();
    Ok(batches)
}

fn make_room(
    root: &Dir,
    other: Option<&Dir>,
    pasted: &io::Result<Option<Dir>>,
    batches: Vec<Batch>,
    limit: u64,
    max_batches: usize,
) -> bool {
    let mut total = batches.iter().fold(0u64, |total, batch| total.saturating_add(batch.size));
    let mut count = batches.len();
    let mut readable_bytes = 0u64;
    let mut readable_count = 0;
    for batch in batches.iter().filter(|batch| !batch.unreadable) {
        readable_bytes = readable_bytes.saturating_add(batch.size);
        readable_count += 1;
    }
    for batch in batches {
        if total <= limit && count <= max_batches {
            break;
        }
        if batch.unreadable {
            continue;
        }
        let remove = || {
            let root = if batch.other { other.expect("batch has another store") } else { root };
            let Some(chat) = root.private_child(&batch.chat, false)? else { return Ok(()) };
            let Some(dir) = chat.attachment_child(&batch.name)? else { return Ok(()) };
            if !root.same_mount(&chat)? || !chat.same_mount(&dir)? {
                return Err(io::Error::other("Mounted attachment batch"));
            }
            if dir.id()? != batch.id {
                return Err(io::Error::other("Replaced batch"));
            }
            remove_batch(&chat, &batch.name, &dir, pasted)
        };
        readable_bytes = readable_bytes.saturating_sub(batch.size);
        readable_count -= 1;
        if remove().is_err() {
            warn("Skipped an attachment batch during eviction.");
            continue;
        }
        total = total.saturating_sub(batch.size);
        count -= 1;
    }
    // Unknown or undeletable entries can put pressure on eviction, but only
    // managed batches can make a new upload exceed its usable quota.
    readable_bytes <= limit && readable_count <= max_batches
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
        Transfer::stage(root, chat.into(), 7, vec![Item { name: "photo.png".into(), size }], crate::secret::random_hex(16), None, &|| false)
            .unwrap()
    }

    #[test]
    fn guest_attachment_requester_gone_during_staging_removes_the_batch() {
        let temp = tempfile::tempdir().unwrap();
        let root = Dir::open_itself(temp.path()).unwrap();
        let ticket = crate::secret::random_hex(16);
        let first = temp.path().join("chat").join(format!("{STAGE}{ticket}")).join("1-first");
        let files = ["first", "second"].map(|name| Item { name: name.into(), size: 0 }).into();
        let result = Transfer::stage(&root, "chat".into(), 7, files, ticket, None, &|| first.exists());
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
        let planned = scan(&root, &Ok(None), true).unwrap();
        assert!(older.exists() && empty.exists());
        assert!(make_room(&root, None, &Ok(None), planned, 5, 1));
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
        sweep(&root, &Ok(None), true, SystemTime::now()).unwrap();
        assert!(!stale_name.exists());
        symlink(temp.path(), temp.path().join("chat").join("9".repeat(32))).unwrap();
        let batches = scan(&root, &Ok(None), true).unwrap();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches.iter().find(|entry| entry.name == edited.ticket).unwrap().size, 4);
        assert!(make_room(&root, None, &Ok(None), batches, 0, 0));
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

    #[test]
    fn guest_attachment_short_batches_retry_collisions_and_recover_with_legacy_batches() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let home = Dir::open_itself(temp.path()).unwrap();
        let root = home.private_child("attachments", true).unwrap().unwrap();
        let pasted = home.private_child(wire::PASTED, true).unwrap().unwrap();
        let outside = temp.path().join("linked");
        symlink(&outside, temp.path().join("pasted/aabbcc")).unwrap();
        let mut legacy = stage(&root, "chat", 0);
        legacy.chat_dir.rename_child_dir(&legacy.stage, &legacy.ticket, &legacy.stage_id).unwrap();
        std::fs::write(temp.path().join("attachments/chat").join(&legacy.ticket).join(RECORD), b"a guest edit").unwrap();
        legacy.keep = true;

        let short = |chat: &str, ticket: &str| {
            let mut t = stage_short(&root, &pasted, chat, ticket);
            t.receiving[0].file.write_all(b"ok").unwrap();
            let published = publish_short(&t.stage_dir, &t.short.as_ref().unwrap().1, &pasted, &t.receiving, ticket).unwrap();
            (t, published)
        };
        let (mut committed, first) = short("chat", "aabbcc11223344556677889900112233");
        assert_eq!(first.name, "112233");
        let stored = format!("{SHORT}{}", committed.ticket);
        committed.chat_dir.rename_child_dir(&committed.stage, &stored, &committed.stage_id).unwrap();
        committed.keep = true;
        let path = temp.path().join("pasted/112233/photo.png");
        assert_eq!(std::fs::read(&path).unwrap(), b"ok");
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(path.parent().unwrap().metadata().unwrap().permissions().mode() & 0o777, 0o700);

        let (mut interrupted, orphan) = short("chat", "aabbcc11223344556677999900112233");
        assert_eq!(orphan.name, "445566");
        interrupted.keep = true; // Simulate exit between the move and the commit.
        assert!(temp.path().join("pasted/445566/photo.png").exists());

        let mut unfinished = stage_short(&root, &pasted, "chat", &"b".repeat(32));
        let incomplete = temp.path().join("attachments/chat").join(&unfinished.stage);
        std::fs::write(incomplete.join(RECORD_TEMP), b"{").unwrap();
        unfinished.keep = true; // Simulate exit while writing the record.
        let pasted = Ok(Some(pasted));
        sweep(&root, &pasted, true, SystemTime::now()).unwrap();
        assert!(!incomplete.exists());
        assert!(!temp.path().join("pasted/445566").exists());
        let batches = scan(&root, &pasted, true).unwrap();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches.iter().find(|batch| short_ticket(&batch.name).is_some()).unwrap().size, 2);
        assert!(path.exists());
        delete(&root, &pasted, "chat").unwrap();
        assert!(!path.exists());
        assert!(!temp.path().join("attachments/chat").exists());
        assert!(temp.path().join("pasted/aabbcc").is_symlink());
    }

    fn stage_short(root: &Dir, pasted: &Dir, chat: &str, ticket: &str) -> Transfer {
        Transfer::stage(
            root,
            chat.into(),
            7,
            vec![Item { name: "photo.png".into(), size: 2 }],
            ticket.into(),
            Some(pasted.try_clone().unwrap()),
            &|| false,
        )
        .unwrap()
    }

    #[test]
    fn guest_attachment_publish_requires_the_original_payload_and_file_handles() {
        let temp = tempfile::tempdir().unwrap();
        let home = Dir::open_itself(temp.path()).unwrap();
        let store = home.private_child("attachment-records", true).unwrap().unwrap();
        let pasted = prepare_pasted(&home).unwrap();
        for replace_dir in [false, true] {
            let ticket = if replace_dir { "a".repeat(32) } else { "b".repeat(32) };
            let t = stage_short(&store, &pasted, "chat", &ticket);
            let stage = temp.path().join("attachment-records/chat").join(&t.stage);
            let payload = stage.join(PAYLOAD);
            if replace_dir {
                std::fs::rename(&payload, stage.join("displaced")).unwrap();
                std::fs::create_dir(&payload).unwrap();
            } else {
                std::fs::rename(payload.join("photo.png"), stage.join("displaced")).unwrap();
            }
            std::fs::write(payload.join("photo.png"), b"replacement").unwrap();
            assert!(publish_short(&t.stage_dir, &t.short.as_ref().unwrap().1, &pasted, &t.receiving, &ticket).is_err());
            assert!(pasted.child_names().unwrap().is_empty());
            drop(t);
            assert_eq!(std::fs::read(payload.join("photo.png")).unwrap(), b"replacement");
        }
    }

    #[test]
    fn guest_attachment_migration_retains_records_across_a_legacy_delete_and_device_change() {
        let temp = tempfile::tempdir().unwrap();
        let home = Dir::open_itself(temp.path()).unwrap();
        let legacy = home.private_child("attachments", true).unwrap().unwrap();
        let index = home.private_child("attachment-records", true).unwrap().unwrap();
        let pasted = prepare_pasted(&home).unwrap();
        let ticket = "c".repeat(32);
        let mut t = stage_short(&legacy, &pasted, "chat", &ticket);
        t.receiving[0].file.write_all(b"ok").unwrap();
        let record = publish_short(&t.stage_dir, &t.short.as_ref().unwrap().1, &pasted, &t.receiving, &ticket).unwrap();
        let stored = format!("{SHORT}{ticket}");
        t.chat_dir.rename_child_dir(&t.stage, &stored, &t.stage_id).unwrap();
        t.keep = true;
        let old = temp.path().join("attachments/chat").join(stored).join(RECORD);
        std::fs::write(old, json!({"name":record.name,"id":format!("0:{:x}", record.inode)}).to_string()).unwrap();
        migrate_records_from(&legacy, || index.try_clone()).unwrap();
        // A downgraded core removes the old chat directory as a tree.
        let dir = legacy.attachment_child("chat").unwrap().unwrap();
        legacy.remove_attachment_tree("chat", &dir.id().unwrap()).unwrap();
        assert!(pasted.attachment_child(&record.name).unwrap().is_some());
        let public = Ok(Some(pasted.try_clone().unwrap()));
        assert_eq!(scan(&index, &public, true).unwrap()[0].size, 2);
        delete(&index, &public, "chat").unwrap();
        assert!(pasted.child_names().unwrap().is_empty());
    }

    #[test]
    fn guest_attachment_an_unusable_pasted_root_leaves_legacy_sweep_and_delete_available() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let home = Dir::open_itself(temp.path()).unwrap();
        let legacy = home.private_child("attachments", true).unwrap().unwrap();
        let path = temp.path().join(wire::PASTED);
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(prepare_pasted(&home).err().as_deref(), Some(wire::UNUSABLE_PASTED));
        std::fs::remove_dir(&path).unwrap();
        symlink(temp.path(), path).unwrap();
        assert_eq!(prepare_pasted(&home).err().as_deref(), Some(wire::UNUSABLE_PASTED));
        let inaccessible = home.private_child(wire::PASTED, false);
        let mut pending = stage(&legacy, "chat", 0);
        pending.keep = true;
        sweep(&legacy, &inaccessible, true, SystemTime::now()).unwrap();
        assert!(!temp.path().join("attachments/chat").join(&pending.stage).exists());
        let mut committed = stage(&legacy, "chat", 0);
        committed.chat_dir.rename_child_dir(&committed.stage, &committed.ticket, &committed.stage_id).unwrap();
        committed.keep = true;
        delete(&legacy, &inaccessible, "chat").unwrap();
        assert!(!temp.path().join("attachments/chat").exists());
    }

    #[test]
    fn guest_attachment_retention_covers_both_layouts_and_only_recorded_batches() {
        let temp = tempfile::tempdir().unwrap();
        let home = Dir::open_itself(temp.path()).unwrap();
        let legacy = home.private_child("attachments", true).unwrap().unwrap();
        let index = home.private_child("attachment-records", true).unwrap().unwrap();
        let pasted = prepare_pasted(&home).unwrap();
        let now = SystemTime::now();
        let expired = now - RETENTION - Duration::from_secs(60);
        let fresh = now - RETENTION + Duration::from_secs(60);
        let unrecorded = pasted.private_child("abcdef", true).unwrap().unwrap();
        unrecorded.create_new("secrets.txt", true).unwrap().set_modified(expired).unwrap();

        let mut paths = Vec::new();
        for (chat, time) in [("expired", expired), ("fresh", fresh), ("original-legacy", expired)] {
            let mut t = stage(&legacy, chat, 0);
            t.chat_dir.rename_child_dir(&t.stage, &t.ticket, &t.stage_id).unwrap();
            t.keep = true;
            let path = temp.path().join("attachments").join(chat).join(&t.ticket);
            if chat == "original-legacy" {
                File::open(path.join("1-photo.png")).unwrap().set_modified(time).unwrap();
                std::fs::write(path.join("foreign.txt"), b"keep").unwrap();
                paths.push((path.join("1-photo.png"), false));
                paths.push((path.join("foreign.txt"), true));
                continue;
            } else {
                write_inode(&t.stage_dir, LEGACY_RECORD, t.stage_dir.attachment_inode().unwrap()).unwrap();
                File::options().write(true).open(path.join(LEGACY_RECORD)).unwrap().set_modified(time).unwrap();
            }
            paths.push((path, time == fresh));
        }

        for (digit, time) in [("a", expired), ("b", fresh), ("c", expired)] {
            let ticket = digit.repeat(32);
            let mut t = stage_short(&index, &pasted, "chat", &ticket);
            let record = publish_short(&t.stage_dir, &t.short.as_ref().unwrap().1, &pasted, &t.receiving, &ticket).unwrap();
            let stored = format!("{SHORT}{ticket}");
            t.chat_dir.rename_child_dir(&t.stage, &stored, &t.stage_id).unwrap();
            t.keep = true;
            let marker = temp.path().join("attachment-records/chat").join(stored).join(RECORD);
            let path = temp.path().join(wire::PASTED).join(record.name);
            if digit == "c" {
                // A same-name folder with a different inode is somebody else's.
                std::fs::rename(&path, temp.path().join("displaced")).unwrap();
                std::fs::create_dir(&path).unwrap();
            }
            File::options().write(true).open(marker).unwrap().set_modified(time).unwrap();
            paths.push((path, time == fresh || digit == "c"));
        }

        let foreign = legacy.private_child("elsewhere", true).unwrap().unwrap();
        let ticket = "d".repeat(32);
        foreign.private_child(&ticket, true).unwrap().unwrap().create_new("important", true).unwrap();
        let path = temp.path().join("attachments/elsewhere").join(ticket);
        File::open(&path).unwrap().set_modified(expired).unwrap();
        paths.push((path, true));

        let active = stage(&legacy, "active", 0);
        let pending = temp.path().join("attachments/active").join(&active.stage);
        let public = Ok(Some(pasted.try_clone().unwrap()));
        assert!(sweep(&index, &public, true, now).unwrap()); // The replacement fails its identity check.
        assert!(!sweep(&legacy, &public, false, now).unwrap());
        for (path, remains) in paths {
            assert_eq!(path.exists(), remains, "{}", path.display());
        }
        assert!(pasted.attachment_child("abcdef").unwrap().is_some());
        assert!(pending.exists());
    }

    #[test]
    fn guest_attachment_malformed_records_count_only_measured_bytes_and_do_not_veto_eviction() {
        let temp = tempfile::tempdir().unwrap();
        let home = Dir::open_itself(temp.path()).unwrap();
        let store = home.private_child("attachment-records", true).unwrap().unwrap();
        let pasted = prepare_pasted(&home).unwrap();
        for digit in ["a", "b"] {
            let ticket = digit.repeat(32);
            let mut t = stage_short(&store, &pasted, "chat", &ticket);
            publish_short(&t.stage_dir, &t.short.as_ref().unwrap().1, &pasted, &t.receiving, &ticket).unwrap();
            let stored = format!("{SHORT}{ticket}");
            t.chat_dir.rename_child_dir(&t.stage, &stored, &t.stage_id).unwrap();
            t.keep = true;
            if digit == "a" {
                std::fs::write(temp.path().join("attachment-records/chat").join(stored).join(RECORD), b"{").unwrap();
            }
        }
        let pasted = Ok(Some(pasted));
        let batches = scan(&store, &pasted, true).unwrap();
        let broken = batches.iter().find(|batch| batch.unreadable).unwrap();
        assert_eq!(broken.size, 9);
        assert!(make_room(&store, None, &pasted, batches, 0, 0));
        assert!(!temp.path().join("pasted/bbbbbb").exists());
        assert!(temp.path().join("pasted/aaaaaa").exists());
    }

    #[test]
    fn guest_attachment_removal_resumes_after_missing_root_and_interrupted_record_unlink() {
        let temp = tempfile::tempdir().unwrap();
        let home = Dir::open_itself(temp.path()).unwrap();
        let store = home.private_child("attachment-records", true).unwrap().unwrap();
        let pasted = prepare_pasted(&home).unwrap();
        let ticket = "a".repeat(32);
        let mut t = stage_short(&store, &pasted, "chat", &ticket);
        let published = publish_short(&t.stage_dir, &t.short.as_ref().unwrap().1, &pasted, &t.receiving, &ticket).unwrap();
        let stored = format!("{SHORT}{ticket}");
        t.chat_dir.rename_child_dir(&t.stage, &stored, &t.stage_id).unwrap();
        t.keep = true;
        let removing = format!("{REMOVING}{stored}");
        let path = temp.path().join("attachment-records/chat").join(&removing);
        let public_path = temp.path().join(wire::PASTED);
        std::fs::rename(&public_path, temp.path().join("away")).unwrap();
        assert!(delete(&store, &home.private_child(wire::PASTED, false), "chat").is_err());
        assert!(path.join(RECORD).exists());
        std::fs::rename(temp.path().join("away"), &public_path).unwrap();
        let pasted = home.private_child(wire::PASTED, false);
        assert!(!sweep(&store, &pasted, true, SystemTime::now()).unwrap());
        assert!(!public_path.join(published.name).exists());
        assert!(!path.exists());

        t.chat_dir.create_private_directory(&removing).unwrap();
        let partial = t.chat_dir.private_child(&removing, false).unwrap().unwrap();
        partial.create_new(RECORD_TEMP, true).unwrap();
        assert!(!sweep(&store, &pasted, true, SystemTime::now()).unwrap());
        assert!(!path.exists());
    }
}
