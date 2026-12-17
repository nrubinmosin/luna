//! Only the native window may consume a review token. MCP can request
//! the dialog, but neither a request nor a delivery can accept anything.
use super::*;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
const JOURNAL: &str = "incoming.json";
const TTL: u64 = 120_000;
const HISTORY: usize = 512;
const LOCAL: &str = "this-pc";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prompt {
    caller: String,
    accept: bool,
    until: u64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    target: String,
    name: String,
    op: Operation,
    at: u64,
    prompt: Option<Prompt>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    name: String,
    inventory: Inventory,
    approved: bool,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Queue {
    pending: BTreeMap<String, Row>,
    resolved: BTreeMap<String, String>,
    #[serde(default)]
    recent: std::collections::VecDeque<String>,
    acks: BTreeMap<String, BTreeMap<String, Ack>>,
    layouts: BTreeMap<String, Layout>,
}

fn identity(target: &str, id: &str) -> String {
    hash(&(target, id))
}
fn now() -> u64 {
    crate::throttle::now_ms()
}
fn updated(q: &Queue) {
    let request =
        q.pending.values().find_map(|r| r.prompt.as_ref().map(|p| format!("{} • {} • {}", r.name, escaped(&r.op.key), escaped(&p.caller))));
    crate::emit::to_ui("library://incoming", json!({"request":request}));
}

impl Queue {
    fn load(vault: &Vault) -> Result<Self> {
        let mut queue: Self = vault.get(JOURNAL)?;
        // An older inbox keyed outstanding decisions by item and counted
        // them in the replay history. Protect those before any eviction.
        for (target, acks) in &mut queue.acks {
            if acks.keys().any(|key| key.contains('/')) {
                *acks = std::mem::take(acks).into_values().map(|ack| (identity(target, &ack.id), ack)).collect();
                queue.recent.retain(|id| !acks.contains_key(id));
            }
        }
        Ok(queue)
    }

    fn stage_local(&mut self, vault: &Vault, edit: Return) -> Result<String> {
        let session = &edit.op.proposal.as_ref().ok_or(INVALID)?.session;
        let own: Vec<_> =
            self.pending.values().filter(|r| r.target == LOCAL && r.op.proposal.as_ref().is_some_and(|p| &p.session == session)).collect();
        if own.len() >= SESSION_PENDING && !own.iter().any(|r| r.op.key == edit.op.key) {
            return Err(SESSION_LIMIT.into());
        }
        let id = identity(LOCAL, &edit.op.id);
        self.stage(vault, LOCAL, "This PC", edit, now())?;
        Ok(id)
    }

    fn stage(&mut self, vault: &Vault, target: &str, name: &str, edit: Return, at: u64) -> Result<()> {
        let Return { op, bytes } = edit;
        op.validate(bytes.as_ref())?;
        let id = identity(target, &op.id);
        if let Some(first) = self.pending.get(&id) {
            if first.op != op {
                return Err(INVALID.into());
            }
            return Ok(());
        }
        if self.acks.get(target).is_some_and(|acks| acks.contains_key(&id)) {
            return if self.resolved.get(&id) == Some(&hash(&op)) { Ok(()) } else { Err(INVALID.into()) };
        }
        // Reserve space for the decision before taking a new submission.
        // One complete offline inventory plus tombstones can arrive while
        // a previous batch still awaits its receipt.
        let pending = self.pending.values().filter(|r| r.target == target).count();
        if pending + self.acks.get(target).map_or(0, BTreeMap::len) >= MAX_ITEMS * 4 {
            return Err("Library inbox is full.".into());
        }
        if let Some(previous) = self.resolved.get(&id) {
            if previous != &hash(&op) {
                return Err(INVALID.into());
            }
            // A guest may reconnect from a journal that predates the ack.
            self.recent.retain(|key| key != &id);
            self.acks.entry(target.into()).or_default().insert(id, Ack { id: op.id, submitted: op.submitted });
            return Ok(());
        }
        // Never allow two buttons for different revisions of one item
        // from the same target. Archive the superseded version first.
        let prior = self
            .pending
            .iter()
            .find(|(_, r)| {
                r.target == target
                    && (r.op.original() == op.original() || r.op.key == op.key)
                    && (target != LOCAL || r.op.proposal.as_ref().map(|p| &p.session) == op.proposal.as_ref().map(|p| &p.session))
            })
            .map(|(i, _)| i.clone());
        if let Some(key) = prior {
            self.resolve(vault, &key)?;
        } else if pending >= MAX_ITEMS * 2 {
            return Err("Library inbox is full.".into());
        }
        vault.stage(bytes.as_ref())?;
        let row = Row { target: target.into(), name: name.into(), op, at, prompt: None };
        vault.put(&format!("return-{id}.json"), &row)?;
        self.pending.insert(id, row);
        Ok(())
    }

    fn resolve(&mut self, vault: &Vault, id: &str) -> Result<()> {
        let row = self.pending.get(id).ok_or(CHANGED)?;
        // Persist the losing or superseded submission before acknowledging
        // it, even when no replacement was made on this side.
        vault.archive(vault.blob(&row.op.submitted)?.as_ref())?;
        let row = self.pending.remove(id).ok_or(CHANGED)?;
        self.resolved.insert(id.into(), hash(&row.op));
        let ack = Ack { id: row.op.id, submitted: row.op.submitted };
        let local = row.target == LOCAL;
        self.acks.entry(row.target).or_default().insert(id.into(), ack.clone());
        if local {
            self.acknowledged(LOCAL, &[ack]);
        }
        Ok(())
    }

    fn acknowledged(&mut self, target: &str, sent: &[Ack]) {
        let Some(acks) = self.acks.get_mut(target) else { return };
        // Only a matching receipt from this target starts the replay
        // history clock. Other targets can be offline indefinitely.
        for ack in sent {
            let id = identity(target, &ack.id);
            if acks.get(&id) == Some(ack) {
                acks.remove(&id);
                self.recent.push_back(id);
            }
        }
        if acks.is_empty() {
            self.acks.remove(target);
        }
        while self.recent.len() > HISTORY {
            if let Some(old) = self.recent.pop_front() {
                self.resolved.remove(&old);
            }
        }
    }

    fn commit(&self, vault: &Vault) -> Result<()> {
        vault.put(JOURNAL, self)?;
        let live = self.pending.iter().flat_map(|(id, r)| [id.as_str(), r.op.submitted.as_str()]).collect();
        if vault.prune(&live).is_err() {
            crate::log::warn("library", "Cannot prune old inbox files.");
        }
        Ok(())
    }

    fn expire(&mut self, at: u64) -> bool {
        let mut expired = false;
        for row in self.pending.values_mut() {
            if row.prompt.as_ref().is_some_and(|p| at >= p.until) {
                row.prompt = None;
                expired = true;
            }
        }
        expired
    }

    fn ask(&mut self, caller: &str, id: &str, accept: bool, at: u64) -> Result<()> {
        let row = self.pending.get_mut(id).ok_or(CHANGED)?;
        if row.prompt.is_some() {
            return Err("A review is already open for this edit.".into());
        }
        row.prompt = Some(Prompt {
            caller: caller
                .chars()
                .filter(|c| {
                    !c.is_control() && !matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
                .take(120)
                .collect(),
            accept,
            until: at.saturating_add(TTL),
        });
        Ok(())
    }

    fn view(row: &Row, current: &Manifest) -> String {
        hash(&(
            row,
            &current.source,
            current.excluded(row.op.original()),
            current.excluded(&row.op.key),
            digest(current.items.get(row.op.original())),
            digest(current.items.get(&row.op.key)),
        ))
    }

    fn decide(&mut self, dirs: &Dirs, vault: &Vault, id: &str, view: &str, accept: bool) -> Result<bool> {
        let (root, current) = match verified_root(dirs)? {
            Some(_) => {
                let (root, current) = source(dirs)?;
                (Some(root), current)
            }
            None => (None, absent(dirs)),
        };
        if let Some(row) = self.pending.get(id) {
            if Self::view(row, &current) != view {
                return Err(CHANGED.into());
            }
            if accept {
                let key = &row.op.key;
                let blob = vault.blob(&row.op.submitted)?;
                row.op.validate(blob.as_ref())?;
                let mut expected = current.items.clone();
                if current.excluded(key) || current.excluded(row.op.original()) {
                    return Err(CHANGED.into());
                }
                if let Some(from) = &row.op.from {
                    if current.items.contains_key(key) {
                        return Err("Rename destination already exists. Review the conflict on This PC.".into());
                    }
                    expected.remove(from);
                }
                if let Some(bytes) = &blob {
                    expected.insert(key.clone(), bytes.clone());
                } else {
                    expected.remove(key);
                }
                Manifest::from_items(current.source, expected).validate()?;
                let root = match root {
                    Some(root) => root,
                    None => {
                        // Create the first Library only on the accepted write.
                        std::fs::create_dir(&dirs.root)?;
                        dirs.open_root()?
                    }
                };
                let from = row.op.from.as_deref().filter(|k| current.items.contains_key(*k));
                replace(dirs, &root, vault, key, from, &digest(current.items.get(row.op.original())), blob.as_ref())?;
            }
            self.resolve(vault, id)?;
            return Ok(accept);
        }
        let layout = self.layouts.get_mut(id).ok_or(CHANGED)?;
        if !accept || view != hash(&(id, &layout.inventory)) || layout.approved {
            return Err(CHANGED.into());
        }
        layout.approved = true;
        Ok(false)
    }

    #[cfg(test)]
    fn rows(&self, vault: &Vault, current: &Manifest, window: bool) -> Result<Value> {
        self.show(vault, current, window, None)
    }
    fn show(&self, vault: &Vault, current: &Manifest, window: bool, page: Option<(&str, &str, usize)>) -> Result<Value> {
        let mut rows = Vec::new();
        for (id, row) in &self.pending {
            if page.is_some_and(|p| p.0 != id) {
                continue;
            }
            let view = Self::view(row, current);
            if page.is_some_and(|p| p.1 != view) {
                return Err(CHANGED.into());
            }
            let ours = current.items.get(row.op.original());
            let item = match &row.op.from {
                Some(from) => format!("{} → {}", escaped(from), escaped(&row.op.key)),
                None => escaped(&row.op.key),
            };
            let mut shown = json!({
                "id":id,"target":row.name,"item":item,
                "conflict":current.source!=row.op.source || digest(ours)!=row.op.base || row.op.from.is_some() && current.items.contains_key(&row.op.key),
                "ageSeconds":now().saturating_sub(row.at)/1000,
            });
            if window {
                shown["view"] = json!(view);
                shown["request"] = json!(row.prompt.as_ref().map(|p| format!(
                    "{} requested {}",
                    escaped(&p.caller),
                    if p.accept { "Accept" } else { "Reject" }
                )));
                if let Some(proposal) = &row.op.proposal {
                    shown["session"] = json!(escaped(&proposal.label));
                    shown["why"] = json!(escaped(&proposal.why));
                }
            }
            // The window fetches other pages by view token. Never stuff
            // an entire multi-item backlog into a single IPC reply.
            if current.excluded(row.op.original()) || current.excluded(&row.op.key) {
                shown["excluded"] = json!(true);
                shown["diff"] = json!("Excluded on This PC. Check the item for size, links or unreadable files, then refresh.");
            } else if !window || rows.is_empty() {
                let theirs = vault.blob(&row.op.submitted)?;
                row.op.validate(theirs.as_ref())?;
                let review = diff(row.op.original(), ours, theirs.as_ref(), row.op.from.is_some())?;
                review.show(&mut shown, page.map_or(0, |p| p.2), window)?;
            } else {
                shown["load"] = json!(true);
            }
            rows.push(shown);
        }
        if window {
            for (id, layout) in self.layouts.iter().filter(|(_, l)| !l.approved) {
                if page.is_some_and(|p| p.0 != id) {
                    continue;
                }
                let view = hash(&(id, &layout.inventory));
                if page.is_some_and(|p| p.1 != view) {
                    return Err(CHANGED.into());
                }
                let mut shown = json!({"id":id,"target":layout.name,"item":"Layout confirmation","layout":true,"view":view});
                let mut details = Review::default();
                details.text.push_str(if layout.inventory.replacement {
                    "Confirm this replacement Library in the environment.\n"
                } else {
                    "Remove the following copies from the environment.\n"
                });
                for item in &layout.inventory.items {
                    details.text.push_str(&format!("• {}\n", escaped(item)));
                }
                details.show(&mut shown, page.map_or(0, |p| p.2), true)?;
                rows.push(shown);
            }
        }
        if page.is_some() && rows.is_empty() {
            return Err(CHANGED.into());
        }
        Ok(Value::Array(rows))
    }
}

pub(super) fn escaped(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for c in text.chars() {
        // Rust's printable table excludes Unicode format controls (Cf).
        // Variation selectors are marks and need separate handling.
        if c == '\\' {
            out.push_str("\\\\");
        } else if c.is_control()
            || matches!(c,'\u{180b}'..='\u{180d}'|'\u{180f}'|'\u{fe00}'..='\u{fe0f}'|'\u{e0100}'..='\u{e01ef}')
            || (c.escape_debug().next() == Some('\\') && !matches!(c, '\'' | '"'))
        {
            let _ = write!(out, "{}", c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Default)]
struct Review {
    text: String,
    binary: Vec<(usize, String)>,
}
const PAGE_BYTES: usize = 4096;
impl Review {
    fn show(&self, shown: &mut Value, page: usize, window: bool) -> Result<()> {
        if !window {
            let end = self.text.floor_char_boundary(self.text.len().min(1024));
            shown["diff"] = json!(&self.text[..end]);
            shown["truncated"] = json!(end < self.text.len());
            return Ok(());
        }
        let count = self.text.len().div_ceil(PAGE_BYTES).max(1);
        if page >= count {
            return Err(CHANGED.into());
        }
        let start = self.text.floor_char_boundary(page * PAGE_BYTES);
        let end = self.text.floor_char_boundary(self.text.len().min((page + 1) * PAGE_BYTES));
        shown["diff"] = json!(&self.text[start..end]);
        shown["page"] = json!(page);
        shown["pages"] = json!(count);
        shown["binary"] = json!(self.binary.iter().filter(|(at, _)| *at >= start && *at < end).map(|p| &p.1).collect::<Vec<_>>());
        Ok(())
    }
}

pub(super) fn decode(raw: &[u8]) -> Option<String> {
    let be = raw.starts_with(&[0xfe, 0xff]);
    if be || raw.starts_with(&[0xff, 0xfe]) {
        if !raw.len().is_multiple_of(2) {
            return None;
        }
        let units: Vec<_> =
            raw[2..].as_chunks::<2>().0.iter().map(|p| if be { u16::from_be_bytes(*p) } else { u16::from_le_bytes(*p) }).collect();
        return String::from_utf16(&units).ok();
    }
    if raw.contains(&0) {
        return None;
    }
    std::str::from_utf8(raw).ok().map(str::to_owned)
}

fn diff(key: &str, a: Option<&Content>, b: Option<&Content>, moved: bool) -> Result<Review> {
    use std::fmt::Write as _;
    let empty = Content::default();
    let (a, b) = (a.unwrap_or(&empty), b.unwrap_or(&empty));
    let mut review = Review::default();
    let mut body = String::new();
    for file in a.0.keys().chain(b.0.keys()).collect::<BTreeSet<_>>() {
        let (old, new) = (a.0.get(file), b.0.get(file));
        if old == new && !moved {
            continue;
        }
        let path = escaped(if file.is_empty() { key } else { file });
        let status = if old == new {
            "Moved"
        } else if old.is_none() {
            "Added"
        } else if new.is_none() {
            "Deleted"
        } else {
            "Changed"
        };
        let _ = writeln!(review.text, "{status} {path}");
        let mut binary = false;
        for (symbol, content) in [("-", old), ("+", new)] {
            let Some(content) = content else { continue };
            let raw = STANDARD.decode(content)?;
            let _ = writeln!(review.text, "{symbol} {} bytes · SHA-256 {}", raw.len(), system::sha256_hex(&raw));
            let Some(text) = decode(&raw) else {
                binary = true;
                continue;
            };
            let _ = writeln!(body, "\n{symbol} {path}");
            for line in text.split_inclusive('\n') {
                let _ = writeln!(body, "{symbol} {}{}", escaped(line.trim_end_matches('\n')), if line.ends_with('\n') { "" } else { " ⏎" });
            }
        }
        if binary {
            review.binary.push((review.text.len(), path));
            review.text.push_str("Binary file\n");
        }
    }
    review.text += &body;
    Ok(review)
}

fn update<T>(work: impl FnOnce(&Dirs, &Vault, &mut Queue) -> Result<T>) -> Result<T> {
    if crate::core_volume::root().is_some() {
        return Err("Review is only available on This PC.".into());
    }
    let _guard = super::super::lock()?;
    let dirs = Dirs::current();
    let vault = Vault::open(&dirs)?;
    let mut queue = Queue::load(&vault)?;
    if queue.expire(now()) {
        vault.put(JOURNAL, &queue)?;
        updated(&queue);
    }
    let before = hash(&queue);
    let result = work(&dirs, &vault, &mut queue)?;
    if before != hash(&queue) {
        queue.commit(&vault)?;
        updated(&queue);
    }
    Ok(result)
}

fn list(dirs: &Dirs, window: bool, page: Option<(&str, &str, usize)>) -> Result<Value> {
    let Some(vault) = Vault::existing(dirs)? else {
        return Ok(json!([]));
    };
    let mut q = Queue::load(&vault)?;
    if q.pending.is_empty() && (!window || q.layouts.is_empty()) {
        return Ok(json!([]));
    }
    // Reading does not create a source, write a lock, recover a move
    // or expire a decision. Inspect only the items named by the inbox.
    q.expire(now());
    let keys = q
        .pending
        .iter()
        .filter(|(id, _)| page.is_none_or(|p| p.0 == id.as_str()))
        .flat_map(|(_, row)| [row.op.original(), row.op.key.as_str()])
        .collect();
    let current = match super::super::open_source(dirs, dirs.is_default)? {
        Some(root) => selected(&root, incarnation(dirs, &root)?, keys)?,
        None => absent(dirs),
    };
    q.show(&vault, &current, window, page)
}

pub(super) fn pending_keys(dirs: &Dirs) -> Result<BTreeSet<String>> {
    let Some(vault) = Vault::existing(dirs)? else { return Ok(BTreeSet::new()) };
    Ok(Queue::load(&vault)?.pending.into_values().flat_map(|row| row.op.from.into_iter().chain([row.op.key])).collect())
}

pub(super) fn propose(change: tools::Change, proposal: Proposal) -> Result<String> {
    update(|dirs, vault, queue| {
        let (_, current, _) = tools::read_source(dirs)?;
        let edit = change.edit(&current, proposal)?;
        queue.stage_local(vault, edit)
    })
}
fn read_list(window: bool, page: Option<(&str, &str, usize)>) -> std::result::Result<Value, String> {
    if crate::core_volume::root().is_some() {
        return Err(INVALID.into());
    }
    let _guard = super::super::LOCK.lock().unwrap_or_else(|e| e.into_inner());
    list(&Dirs::current(), window, page).map_err(|e| e.to_string())
}
pub(crate) fn incoming(window: bool) -> std::result::Result<Value, String> {
    read_list(window, None)
}
pub(crate) fn page(id: &str, view: &str, index: usize) -> std::result::Result<Value, String> {
    read_list(true, Some((id, view, index)))
}

pub(crate) fn review(id: &str, view: &str, accept: bool) -> std::result::Result<Value, String> {
    let applied = update(|dirs, vault, q| q.decide(dirs, vault, id, view, accept)).map_err(|e| e.to_string())?;
    if applied {
        super::super::library_sync(None)?;
    }
    changed();
    incoming(true)
}

pub(crate) fn request(caller: &str, id: &str, accept: bool) -> std::result::Result<Value, String> {
    let label = crate::agents::label(caller);
    update(|_, _, q| q.ask(&label, id, accept, now())).map_err(|e| e.to_string())?;
    // One expiry worker for every requester. A burst of superseding
    // returns must not create one sleeping thread per prompt.
    use std::sync::{mpsc, Mutex};
    static WAKE: Mutex<Option<mpsc::SyncSender<()>>> = Mutex::new(None);
    let mut wake = WAKE.lock().unwrap_or_else(|e| e.into_inner());
    if wake.is_none() {
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("library-confirmation".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    loop {
                        let until = update(|_, _, q| Ok(q.pending.values().filter_map(|r| r.prompt.as_ref().map(|p| p.until)).min()));
                        let Ok(Some(deadline)) = until else {
                            break;
                        };
                        let _ = rx.recv_timeout(Duration::from_millis(deadline.saturating_sub(now()).clamp(1, TTL)));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        *wake = Some(tx);
    }
    if let Some(tx) = wake.as_ref() {
        let _ = tx.try_send(());
    }
    Ok(json!({"requested":id,"status":"Waiting for an operator click in Library. No change has been applied.","timeoutSeconds":TTL/1000}))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub(crate) fn removal(target: &str, name: &str, bytes: &[u8]) -> std::result::Result<(), String> {
    let pages: Vec<ExportPage> = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if pages.len() > (MAX_ITEMS * 2).div_ceil(PAGE) {
        return Err(INVALID.into());
    }
    for page in pages {
        if page.edits.len() > PAGE {
            return Err(INVALID.into());
        }
        update(|dirs, vault, q| {
            let first = page.first_seed.then(|| source(dirs).map(|(_, m)| m)).transpose()?;
            for mut edit in page.edits {
                edit.op.validate(edit.bytes.as_ref())?;
                if edit.op.proposal.is_none() && first.as_ref().is_some_and(|m| m.items.get(&edit.op.key) == edit.bytes.as_ref()) {
                    continue;
                }
                if let Some((from, base)) = first.as_ref().and_then(|m| m.other_spelling(&edit.op.key)) {
                    edit.op.from = Some(from.clone());
                    edit.op.base.clone_from(base);
                    edit.op.id = hash(&edit.op)[..32].to_owned();
                }
                q.stage(vault, target, name, edit, now())?;
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) struct Cursor {
    last: Option<Instant>,
    revision: String,
    generation: u64,
    sent: Vec<Ack>,
    layout: Option<String>,
    skipped: Vec<String>,
    guest_skips: Vec<String>,
    offered: bool,
}
use std::sync::atomic::{AtomicU64, Ordering};
static CONNECTED: AtomicU64 = AtomicU64::new(0);
pub(super) fn before_layout(dirs: &Dirs) {
    if CONNECTED.load(Ordering::Relaxed) != 0 {
        // If a checked replacement was interrupted, finish it before
        // account layout reads any of the source.
        let _ = source(dirs);
        changed();
    }
}
impl Cursor {
    pub(crate) fn connected() -> Self {
        CONNECTED.fetch_add(1, Ordering::Relaxed);
        Self {
            last: None,
            revision: String::new(),
            generation: 0,
            sent: Vec::new(),
            layout: None,
            skipped: vec![],
            guest_skips: vec![],
            offered: false,
        }
    }
}
impl Drop for Cursor {
    fn drop(&mut self) {
        CONNECTED.fetch_sub(1, Ordering::Relaxed);
    }
}
static GENERATION: AtomicU64 = AtomicU64::new(1);
pub(super) fn changed() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn outbound(target: &str, cursor: &mut Cursor) -> Result<Vec<u8>> {
    update(|dirs, _, q| {
        let generation = GENERATION.load(Ordering::Relaxed);
        let confirm = q.layouts.get(target).filter(|l| l.approved).map(|l| l.inventory.token.clone());
        let known = q.pending.values().filter(|r| r.target == target).map(|r| r.op.id.clone()).collect();
        let decisions: Vec<_> = q.acks.get(target).into_iter().flat_map(|m| m.values()).take(PAGE).cloned().collect();
        cursor.sent.clone_from(&decisions);
        cursor.layout.clone_from(&confirm);
        let mut offer = Offer { known, confirm, decisions, ..Default::default() };
        if cursor.last.is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
            || cursor.generation != generation
            || !offer.decisions.is_empty()
        {
            let manifest = source(dirs)?.1;
            cursor.skipped = manifest.skipped.iter().cloned().collect();
            let revision = manifest.revision();
            if revision != cursor.revision || !offer.decisions.is_empty() {
                offer.manifest = Some(manifest);
            }
            cursor.revision = revision;
            cursor.last = Some(Instant::now());
            cursor.generation = generation;
        }

        cursor.offered = offer.manifest.is_some();
        let bytes = serde_json::to_vec(&offer)?;
        if bytes.len() > MAX_WIRE {
            return Err(INVALID.into());
        }
        Ok(bytes)
    })
}

pub(crate) fn received(target: &str, name: &str, cursor: &mut Cursor, bytes: &[u8]) -> Result<String> {
    let response: Receipt = serde_json::from_slice(bytes)?;
    if response.revision != cursor.revision
        || response.edits.len() > response.outstanding
        || response.edits.len() > PAGE
        || response.skipped.len() > MAX_ITEMS
    {
        return Err(INVALID.into());
    }

    update(|_, vault, q| {
        q.acknowledged(target, &cursor.sent);
        let same = q.layouts.get(target).filter(|l| l.approved).map(|l| &l.inventory.token) == cursor.layout.as_ref();
        if same {
            if let Some(inventory) = response.inventory {
                if !hex(&inventory.token, 64) || inventory.items.len() > MAX_ITEMS * 2 || inventory.items.iter().any(|i| i.len() > MAX_PATH)
                {
                    return Err(INVALID.into());
                }
                q.layouts.insert(target.into(), Layout { name: name.into(), inventory, approved: false });
            } else {
                q.layouts.remove(target);
            }
        }
        for edit in response.edits {
            q.stage(vault, target, name, edit, now())?;
        }
        if cursor.offered {
            cursor.guest_skips = response.skipped;
            for (origin, names) in [("This PC", &cursor.skipped), ("guest", &cursor.guest_skips)] {
                for item in names.iter().skip(6) {
                    crate::log::info(
                        "library",
                        &format!("Skipped {origin} entry for {name} {:?}", escaped(&item.chars().take(256).collect::<String>())),
                    );
                }
            }
        }
        let mut status =
            if q.layouts.contains_key(target) { "Library pending · Confirm layout".to_owned() } else { "Library applied".to_owned() };
        for (prefix, skips) in [("This PC", &cursor.skipped), ("Guest", &cursor.guest_skips)] {
            if !skips.is_empty() {
                let labels = skips.iter().take(6).map(|s| escaped(&s.chars().take(90).collect::<String>())).collect::<Vec<_>>().join(", ");
                status.push_str(&format!(" · {prefix} skipped {labels}"));
                if skips.len() > 6 {
                    status.push_str(&format!(" and {} more", skips.len() - 6));
                }
            }
        }
        Ok(status)
    })
}
