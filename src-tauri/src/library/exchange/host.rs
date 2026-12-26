//! Only the native window may consume a review token. MCP can request
//! the dialog, but neither a request nor a delivery can accept anything.
use super::super::places_now;
use super::*;
use luna_window::line_diff::{changes, STEPS};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
const JOURNAL: &str = "incoming.json";
const TTL: u64 = 120_000;
const HISTORY: usize = 512;
const LOCAL: &str = "this-pc";
const LOCAL_BYTES: usize = 768 * 1024;
const GUEST_BYTES: usize = 5 * 1024 * 1024;
const TARGET_BYTES: usize = GUEST_BYTES / 8;
const BLOB_BYTES: usize = 16 * 1024 * 1024;
const ACK_BYTES: usize = 448;
const INBOX_FULL: &str = "The Library inbox has reached its storage limit.";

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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    first_source: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    blob_bytes: Option<usize>,
}
impl Row {
    /// Whether This PC's copy is no longer the one the edit was made from.
    fn conflicts(&self, current: &Manifest) -> bool {
        (!self.first_source && current.source != self.op.source)
            || current.digest_of(self.op.original()) != self.op.base
            || self.op.from.is_some() && current.items.contains_key(&self.op.key)
    }

    /// Whether the edit is an environment's and touches an item This PC has
    /// that runs only here.
    fn elsewhere(&self, current: &Manifest, places: &RunPlaces) -> bool {
        self.target != LOCAL && [self.op.original(), self.op.key.as_str()].into_iter().any(|key| only_here(current, places, key))
    }

    /// Why This PC will not take the edit: an environment never had an item
    /// that runs only here, or has it no more, so its delete or rename says
    /// nothing about the item, and what it made under the name is another.
    /// An edit of the content is for the person to judge only where it names
    /// the version This PC has now, which only one that had it can.
    fn refused(&self, current: &Manifest, places: &RunPlaces) -> Option<&'static str> {
        let there = |key: &str| only_here(current, places, key);
        if self.target == LOCAL {
            None
        } else if self.op.from.is_some() && (there(self.op.original()) || there(&self.op.key)) {
            Some("This item runs only on This PC. An environment cannot rename it or take its name.")
        } else if self.op.submitted.is_empty() && there(&self.op.key) {
            Some("This item runs only on This PC. An environment cannot delete it.")
        } else if self.op.base.is_empty() && there(&self.op.key) {
            Some("This PC has an item of this name that runs only here. An environment cannot replace it.")
        } else if self.conflicts(current) && there(&self.op.key) {
            Some("This item runs only on This PC, and this edit was not made from the version there now. An environment cannot replace it.")
        } else {
            None
        }
    }

    /// What the edit would run or allow without asking that This PC's copy
    /// does not already.
    fn brings(&self, current: &Manifest, theirs: Option<&Content>) -> Result<Added> {
        brings(current.items.get(self.op.original()), theirs)
    }

    fn item_label(&self, loaded: bool) -> String {
        let mut label = match &self.op.from {
            Some(from) => format!("{} → {}", shown_name(from), shown_name(&self.op.key)),
            None => shown_name(&self.op.key),
        };
        if !loaded && label.len() > 512 {
            label.truncate(label.floor_char_boundary(512));
            label.push('…');
        }
        label
    }

    fn budget_bytes(&self) -> Result<usize> {
        let index = serde_json::to_vec(self)?.len() + 70;
        // A window summary escapes names again and may include a notice.
        // Charge the larger representation to the same target.
        let summary = serde_json::to_vec(&(self.item_label(false), &self.name))?.len() + 384;
        // A withdrawal can acknowledge the superseded submission and itself.
        Ok(index.max(summary).max(2 * ACK_BYTES))
    }
}
/// Whether This PC has the item, in any case of its name, and runs it only
/// here.
fn only_here(current: &Manifest, places: &RunPlaces, key: &str) -> bool {
    let folded = key.to_uppercase();
    let mut keys = current.items.keys().chain(&current.skipped);
    runs_on(places, key) == RunsOn::ThisPc && keys.any(|k| k.to_uppercase() == folded)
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
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    superseded: BTreeSet<String>,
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
    crate::emit::to_ui("library://incoming", json!({"request":request,"pending":q.count()}));
}

impl Queue {
    /// The rows Review lists: pending edits and layouts waiting to be confirmed.
    fn count(&self) -> usize {
        self.pending.len() + self.layouts.values().filter(|l| !l.approved).count()
    }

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

    fn stage_local(&mut self, vault: &Vault, edit: Return) -> Result<Option<String>> {
        let author = edit.op.proposal.as_ref().ok_or(INVALID)?;
        if edit.op.reverted() {
            let id = self
                .pending
                .iter()
                .find(|(_, row)| row.target == LOCAL && row.op.key == edit.op.key && row.op.sessions().any(|id| id == author.session))
                .map(|(id, _)| id.clone())
                .ok_or("The proposal makes no change to this Library item.")?;
            self.resolve_as(vault, &id, true)?;
            return Ok(None);
        }
        let id = identity(LOCAL, &edit.op.id);
        self.stage(vault, LOCAL, "This PC", edit, now())?;
        Ok(Some(id))
    }

    fn pending_bytes(&self, target: &str, except: Option<&str>) -> Result<usize> {
        self.pending
            .iter()
            .filter(|(id, row)| row.target == target && Some(id.as_str()) != except)
            .try_fold(0, |sum, (_, row)| -> Result<_> { Ok(sum + row.budget_bytes()?) })
    }

    fn target_bytes(&self, target: &str) -> Result<usize> {
        let acks = self.acks.get(target).map(|a| a.len()).unwrap_or_default();
        let layout = self
            .layouts
            .get(target)
            .map(|layout| -> Result<_> { Ok((serde_json::to_vec(layout)?.len() + 70).max(layout.name.len() + 384)) })
            .transpose()?
            .unwrap_or_default();
        Ok(self.pending_bytes(target, None)? + layout + acks * ACK_BYTES)
    }

    fn targets(&self) -> BTreeSet<&str> {
        self.pending
            .values()
            .map(|r| r.target.as_str())
            .chain(self.acks.keys().map(String::as_str))
            .chain(self.layouts.keys().map(String::as_str))
            .filter(|&t| t != LOCAL)
            .collect()
    }

    fn check_target_growth(&self, target: &str, before: usize) -> Result<()> {
        let bytes = self.target_bytes(target)?;
        if bytes <= before {
            return Ok(());
        }
        let registered = crate::environments::driver::Driver::library_targets()?;
        if bytes > GUEST_BYTES / registered.len().max(8) {
            return Err(INBOX_FULL.into());
        }
        self.check_total()
    }

    fn forget_removed(&mut self, registered: &BTreeSet<String>) {
        self.acks.retain(|target, acks| {
            if registered.contains(target) {
                return true;
            }
            for id in acks.keys() {
                self.resolved.remove(id);
                self.superseded.remove(id);
            }
            false
        });
        self.layouts.retain(|target, _| registered.contains(target));
    }

    fn pending_blobs(&self, vault: &Vault, target: &str, except: Option<&str>, submitted: &str, incoming: usize) -> Result<usize> {
        let mut counted = BTreeSet::from([submitted]);
        let mut size = incoming;
        for (id, row) in &self.pending {
            if row.target == target && Some(id.as_str()) != except && counted.insert(&row.op.submitted) {
                size += match row.blob_bytes {
                    Some(bytes) => bytes,
                    None => blob_bytes(vault.blob(&row.op.submitted)?.as_ref())?,
                };
            }
        }
        Ok(size)
    }

    fn check_total(&self) -> Result<()> {
        let total = self.targets().into_iter().try_fold(0, |sum, target| -> Result<_> { Ok(sum + self.target_bytes(target)?) })?;
        if total > GUEST_BYTES || self.target_bytes(LOCAL)? > LOCAL_BYTES {
            return Err(INBOX_FULL.into());
        }
        Ok(())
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
        if let Some(previous) = self.resolved.get(&id) {
            if previous != &hash(&op) {
                return Err(INVALID.into());
            }
            self.check_row_room(target, 1)?;
            // A guest may reconnect from a journal that predates the ack.
            self.recent.retain(|key| key != &id);
            self.acks.entry(target.into()).or_default().insert(id, Ack { id: op.id, submitted: op.submitted });
            return Ok(());
        }
        // Never allow two buttons for different revisions of one item
        // from the same target. Archive the superseded version first.
        let prior = self.prior(target, &op);
        if target != LOCAL && op.reverted() {
            if let Some(key) = prior {
                self.resolve_as(vault, &key, true)?;
                self.acknowledge_later(target, id, op, true);
                return Ok(());
            }
            self.check_row_room(target, 1)?;
            self.acknowledge_later(target, id, op, true);
            return Ok(());
        }
        self.check_row_room(target, if prior.is_some() { 1 } else { 2 })?;
        for session in op.sessions() {
            if self
                .pending
                .iter()
                .filter(|(id, row)| {
                    row.target == target && prior.as_ref() != Some(*id) && row.op.sessions().any(|author| author == session)
                })
                .count()
                >= SESSION_PENDING
            {
                return Err(SESSION_LIMIT.into());
            }
        }
        let size = blob_bytes(bytes.as_ref())?;
        if self.pending_blobs(vault, target, prior.as_deref(), &op.submitted, size)? > BLOB_BYTES {
            return Err("This target's Library Review has reached its 16 MiB pending file limit.".into());
        }
        let row = Row { target: target.into(), name: name.into(), op, at, prompt: None, first_source: false, blob_bytes: Some(size) };
        let allowance = if target == LOCAL { LOCAL_BYTES } else { TARGET_BYTES };
        if self.pending_bytes(target, prior.as_deref())? + row.budget_bytes()? > allowance {
            return Err(INBOX_FULL.into());
        }
        if let Some(key) = prior {
            self.resolve_as(vault, &key, true)?;
        } else if self.pending.values().filter(|r| r.target == target).count() >= MAX_ITEMS * 2 {
            return Err("Library inbox is full.".into());
        }
        vault.stage(bytes.as_ref())?;
        vault.put(&format!("return-{id}.json"), &row)?;
        self.pending.insert(id, row);
        Ok(())
    }

    fn prior(&self, target: &str, op: &Operation) -> Option<String> {
        self.pending
            .iter()
            .find(|(_, r)| {
                r.target == target
                    && (r.op.original() == op.original() || r.op.key == op.key)
                    && (target != LOCAL || r.op.proposal.as_ref().map(|p| &p.session) == op.proposal.as_ref().map(|p| &p.session))
            })
            .map(|(id, _)| id.clone())
    }

    fn withdraw_first(&mut self, vault: &Vault, target: &str, name: &str, edits: Vec<Return>) -> Result<Vec<Return>> {
        let mut remaining = Vec::new();
        let before = self.pending.len();
        let result = edits.into_iter().try_for_each(|edit| -> Result<()> {
            if edit.op.reverted() && self.prior(target, &edit.op).is_some() {
                self.stage(vault, target, name, edit, now())?;
            } else {
                remaining.push(edit);
            }
            Ok(())
        });
        // A later refusal in this batch cannot leave a withdrawn version actionable.
        if self.pending.len() < before {
            self.commit(vault)?;
            updated(self);
        }
        result?;
        Ok(remaining)
    }

    fn check_row_room(&self, target: &str, additional: usize) -> Result<()> {
        let pending = self.pending.values().filter(|r| r.target == target).count();
        if pending * 2 + self.acks.get(target).map_or(0, BTreeMap::len) + additional > MAX_ITEMS * 4 {
            return Err(INBOX_FULL.into());
        }
        Ok(())
    }

    fn resolve(&mut self, vault: &Vault, id: &str) -> Result<()> {
        self.resolve_as(vault, id, false)
    }

    fn resolve_as(&mut self, vault: &Vault, id: &str, superseded: bool) -> Result<()> {
        let row = self.pending.get(id).ok_or(CHANGED)?;
        // Persist the losing or superseded submission before acknowledging
        // it, even when no replacement was made on this side.
        vault.archive(vault.blob(&row.op.submitted)?.as_ref())?;
        let row = self.pending.remove(id).ok_or(CHANGED)?;
        if row.target != LOCAL {
            self.acknowledge_later(&row.target, id.into(), row.op, superseded);
        }
        Ok(())
    }

    fn acknowledge_later(&mut self, target: &str, id: String, op: Operation, superseded: bool) {
        self.resolved.insert(id.clone(), hash(&op));
        if superseded {
            self.superseded.insert(id.clone());
        }
        self.acks.entry(target.into()).or_default().insert(id, Ack { id: op.id, submitted: op.submitted });
    }

    fn acknowledged(&mut self, target: &str, sent: &[Ack]) {
        let Some(acks) = self.acks.get_mut(target) else { return };
        // Only a matching receipt from this target starts the replay
        // history clock. Other targets can be offline indefinitely.
        for ack in sent {
            let id = identity(target, &ack.id);
            if acks.get(&id) == Some(ack) {
                acks.remove(&id);
                if self.superseded.remove(&id) {
                    self.resolved.remove(&id);
                } else {
                    self.recent.push_back(id);
                }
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
        self.prune_staging(vault);
        Ok(())
    }

    fn prune_staging(&self, vault: &Vault) {
        let live = self.pending.iter().flat_map(|(id, r)| [id.as_str(), r.op.submitted.as_str()]).collect();
        if vault.prune(&live).is_err() {
            crate::log::warn("library", "Cannot prune old inbox files.");
        }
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
        self.check_total()
    }

    fn view(row: &Row, current: &Manifest) -> String {
        hash(&(
            &row.op,
            row.first_source,
            &current.source,
            current.excluded(row.op.original()),
            current.excluded(&row.op.key),
            current.digest_of(row.op.original()),
            current.digest_of(&row.op.key),
        ))
    }

    fn decide(&mut self, dirs: &Dirs, vault: &Vault, id: &str, view: &str, accept: bool) -> Result<bool> {
        let (root, current) = match recovered_root(dirs)? {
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
                if let Some(why) = row.refused(&current, &places_now()?) {
                    return Err(why.into());
                }
                let key = &row.op.key;
                let blob = vault.blob(&row.op.submitted)?;
                row.op.validate(blob.as_ref())?;
                if let Some(why) = row.brings(&current, blob.as_ref())?.refused() {
                    return Err(why.into());
                }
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
                        dirs.make_root()?;
                        dirs.open_root()?
                    }
                };
                let from = row.op.from.as_deref().filter(|k| current.items.contains_key(*k));
                install(dirs, &root, vault, key, from, &digest(current.items.get(row.op.original())), blob.as_ref())?;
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
        let places = places_now()?;
        for (id, row) in &self.pending {
            if page.is_some_and(|p| p.0 != id) {
                continue;
            }
            let view = Self::view(row, current);
            if page.is_some_and(|p| p.1 != view) {
                return Err(CHANGED.into());
            }
            let ours = current.items.get(row.op.original());
            let loaded = !window || page.is_some() || rows.is_empty();
            let item = row.item_label(loaded);
            let mut shown = json!({
                "id":id,"target":row.name,"item":item,
                "conflict":row.conflicts(current),
                "ageSeconds":now().saturating_sub(row.at)/1000,
            });
            if let Some(why) = row.refused(current, &places) {
                shown["refused"] = json!(why);
            }
            if window {
                shown["view"] = json!(view);
                shown["key"] = json!(hash(&(&row.target, row.op.original())));
                shown["request"] = json!(row.prompt.as_ref().map(|p| if loaded {
                    format!("{} requested {}", escaped(&p.caller), if p.accept { "Accept" } else { "Reject" })
                } else {
                    "Review requested".into()
                }));
                if loaded {
                    if let Some(proposal) = &row.op.proposal {
                        shown["session"] = json!(escaped(&proposal.label));
                        shown["why"] = json!(escaped(&proposal.why));
                        if row.target != LOCAL {
                            shown["reportedSession"] = json!(true);
                        }
                    }
                    if let Some(authors) = &row.op.attribution {
                        shown["authors"] = json!(authors
                            .reasons
                            .iter()
                            .map(|p| json!({"session":escaped(&p.label),"why":escaped(&p.why)}))
                            .collect::<Vec<_>>());
                        shown["moreAuthors"] = json!(authors.other_sessions.len());
                        shown["directEdits"] = json!(authors.direct);
                    }
                }
            }
            // The window fetches other pages by view token. Never stuff
            // an entire multi-item backlog into a single IPC reply.
            if current.excluded(row.op.original()) || current.excluded(&row.op.key) {
                shown["excluded"] = json!(true);
                shown["diff"] = json!("Excluded on This PC. Check the item for size, links or unreadable files, then refresh.");
            } else if !loaded {
                shown["load"] = json!(true);
            } else {
                let theirs = vault.blob(&row.op.submitted)?;
                row.op.validate(theirs.as_ref())?;
                let brings = row.brings(current, theirs.as_ref())?;
                match brings.refused() {
                    Some(why) if shown.get("refused").is_none() => shown["refused"] = json!(why),
                    None if window && !brings.is_empty() => shown["runs"] = json!(brings.told()),
                    _ => {}
                }
                let review = diff(row.op.original(), ours, theirs.as_ref(), row.op.from.is_some(), &brings)?;
                review.show(&mut shown, page.map_or(0, |p| p.2), window)?;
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
                if page.is_none() && !rows.is_empty() {
                    shown["load"] = json!(true);
                    rows.push(shown);
                    continue;
                }
                let mut details = Review::default();
                let items = &layout.inventory.items;
                details.text.push_str(&match (layout.inventory.replacement, items.len()) {
                    (true, _) => "Confirm this replacement Library in the environment.\n".to_owned(),
                    (false, 0) => "What is there cannot be read, so its copies stay. Nothing else is copied until you confirm.\n".into(),
                    (false, 1) => "Remove this copy from the environment.\n".into(),
                    (false, n) => format!("Remove these {n} copies from the environment.\n"),
                });
                for item in items {
                    details.text.push_str(&format!("• {}\n", shown_name(item)));
                }
                details.show(&mut shown, page.map_or(0, |p| p.2), true)?;
                rows.push(shown);
            }
        }
        if page.is_some() && rows.is_empty() {
            return Err(CHANGED.into());
        }
        let reply = Value::Array(rows);
        if serde_json::to_vec(&reply)?.len() > MAX_WIRE {
            return Err(INBOX_FULL.into());
        }
        Ok(reply)
    }
}

/// An item's kind and name as the settings have it.
fn named(key: &str) -> Result<(Kind, String)> {
    let (kind, name) = item(key)?;
    Ok((kind, name.strip_suffix(".md").unwrap_or(name).to_owned()))
}

/// An accepted deletion is on This PC: what the settings say of the item goes
/// too (`forget_entry`), whichever way the files went. Not of a system text,
/// whose deletion brings Luna's own back.
fn forget_deleted(key: &str, from: Option<&str>, new: &str) {
    if from.is_some() || !new.is_empty() {
        return;
    }
    let forget = || -> Result<()> {
        match named(key)? {
            (Kind::System, _) => Ok(()),
            (kind, name) => Ok(super::super::forget_entry(kind == Kind::Skill, &name)?),
        }
    };
    if let Err(error) = forget() {
        crate::log::warn("library", &format!("Cannot clear the placement of a deleted Library item: {error}"));
    }
}

/// Writes an accepted edit into the Library (`replace`). A rename takes the
/// item's place with it, before the files move: an environment's new name for
/// an item does not change where it runs. A deletion takes the item's
/// placement after.
fn install(dirs: &Dirs, root: &Dir, vault: &Vault, key: &str, from: Option<&str>, expected: &str, value: Option<&Content>) -> Result<()> {
    let carry = |done: bool| -> Result<()> {
        let Some(from) = from else { return Ok(()) };
        let ((kind, from), (_, to)) = (named(from)?, named(key)?);
        Ok(super::super::carry_place(kind == Kind::Skill, &from, &to, done)?)
    };
    carry(false)?;
    replace(dirs, root, vault, key, from, expected, value)?;
    if let Err(error) = carry(true) {
        crate::log::warn("library", &format!("Cannot clear where a renamed Library item ran: {error}"));
    }
    forget_deleted(key, from, &digest(value));
    Ok(())
}

fn blob_bytes(content: Option<&Content>) -> Result<usize> {
    content.map_or(Ok(0), |value| Ok(serde_json::to_vec(value)?.len()))
}

/// `text` with all that would not show spelled out, and each `\` doubled, so
/// that a spelling cannot be the text's own. Beside what the window spells out
/// everywhere (`unsafe_text`), a mark that joins the letter before it: Review
/// sets two texts side by side, and `é` may be one character or two.
pub(in crate::library) fn escaped(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for c in text.chars() {
        // `escape_debug` spells out the marks, and the quotes, which show.
        let mark = || c.escape_debug().next() == Some('\\') && !matches!(c, '\'' | '"');
        if c == '\\' {
            out.push_str("\\\\");
        } else if luna_window::unsafe_text(c) || mark() {
            let _ = write!(out, "{}", c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// A name or a path as Review shows it: `escaped`, its longer gaps counted. In
/// a line of Luna's they could push the rest to where another line begins.
pub(super) fn shown_name(name: &str) -> String {
    let mut out = String::new();
    let mut rest = name;
    while let Some(at) = rest.find(' ') {
        let gap = rest.len() - at - rest[at..].trim_start_matches(' ').len();
        out.push_str(&escaped(&rest[..at]));
        let outer = out.is_empty() || at + gap == rest.len();
        match gap {
            1 if !outer => out.push(' '),
            1 => out.push_str("[1 space]"),
            _ => out.push_str(&format!("[{gap} spaces]")),
        }
        rest = &rest[at + gap..];
    }
    out + &escaped(rest)
}

/// A name or a path for a session: as it is while every character of it
/// shows, as nearly all are, so that it still opens the file; else `escaped`.
/// One that spells an escape itself is escaped too, or it would read as
/// another name's.
pub(crate) fn legible(text: &str) -> String {
    let safe = escaped(text);
    if safe == text.replace('\\', "\\\\") && !text.contains("\\u{") {
        text.into()
    } else {
        safe
    }
}

#[derive(Default)]
struct Review {
    text: String,
    binary: Vec<(usize, String)>,
}
const PAGE_BYTES: usize = 4096;
/// What a line of a file's text stands behind: gone, come, the same.
const MARKS: [&str; 3] = ["- ", "+ ", "  "];
const GOES_ON: &str = "The last line of the page before goes on: ";
impl Review {
    fn show(&self, shown: &mut Value, page: usize, window: bool) -> Result<()> {
        if !window {
            let end = self.text.floor_char_boundary(self.text.len().min(1024));
            shown["diff"] = json!(&self.text[..end]);
            shown["truncated"] = json!(end < self.text.len());
            return Ok(());
        }
        // A line break goes with the line it ends: a page that began with one
        // would show an empty line of the file's.
        let cut = |page: usize| {
            let at = self.text.floor_char_boundary(self.text.len().min(page * PAGE_BYTES));
            let ends = self.text[at..].starts_with('\n') && !self.text[..at].ends_with('\n');
            if ends {
                at + 1
            } else {
                at
            }
        };
        let mut count = self.text.len().div_ceil(PAGE_BYTES).max(1);
        if count > 1 && cut(count - 1) == self.text.len() {
            count -= 1;
        }
        if page >= count {
            return Err(CHANGED.into());
        }
        let (start, end) = (cut(page), cut(page + 1));
        shown["diff"] = json!(&self.text[start..end]);
        shown["page"] = json!(page);
        shown["pages"] = json!(count);
        // A page that opens within a line of a file says of which side it
        // is, or the rest of that line would read as one of Luna's. Within one
        // of Luna's, which only a long name makes so long, it says that.
        let line = &self.text[self.text[..start].rfind('\n').map_or(0, |at| at + 1)..];
        if start > 0 && !self.text[..start].ends_with('\n') {
            match MARKS.into_iter().find(|mark| line.starts_with(mark)) {
                Some(mark) => shown["within"] = json!(mark),
                None => shown["diff"] = json!(format!("{GOES_ON}{}", &self.text[start..end])),
            }
        }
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

/// Lines the same on both sides that are shown around a change.
const AROUND: usize = 3;

/// What goes and what comes of a file's text, each change by itself. Each of
/// its lines stands behind one of `MARKS`, and each of Luna's own does not: no
/// text can pass for Luna's. Of the lines the same on both sides only the
/// nearest to a change are shown, and the others counted where they stand, so
/// that what is shown and the text before it give the text after. `whole` shows
/// them all.
fn changed_lines(body: &mut String, old: &str, new: &str, steps: &mut usize, whole: bool) {
    let (old, new): (Vec<_>, Vec<_>) = (old.split_inclusive('\n').collect(), new.split_inclusive('\n').collect());
    // Twice of it is asked for between two changes.
    let around = if whole { usize::MAX / 2 } else { AROUND };
    let (mut at, mut after) = (0, if whole { around } else { 0 });
    for change in changes(&old, &new, steps) {
        same_lines(body, &old[at..change.old.start], after, around);
        (at, after) = (change.old.end, around);
        show_lines(body, "- ", &old[change.old]);
        show_lines(body, "+ ", &new[change.new]);
    }
    same_lines(body, &old[at..], after, 0);
}

/// Lines the same on both sides: the `first` and the `last` of them, and how
/// many lie between.
fn same_lines(body: &mut String, lines: &[&str], first: usize, last: usize) {
    use std::fmt::Write as _;
    let Some(between) = lines.len().checked_sub(first + last).filter(|n| *n > 0) else { return show_lines(body, "  ", lines) };
    show_lines(body, "  ", &lines[..first]);
    let _ = writeln!(body, "… {between} {} the same on both sides", if between == 1 { "line" } else { "lines" });
    show_lines(body, "  ", &lines[lines.len() - last..]);
}

fn show_lines(body: &mut String, mark: &str, lines: &[&str]) {
    use std::fmt::Write as _;
    for line in lines {
        let _ = writeln!(body, "{mark}{}", escaped(line.strip_suffix('\n').unwrap_or(line)));
        if !line.ends_with('\n') {
            body.push_str("… no line break at the end of this line\n");
        }
    }
}

/// What an edit does: first every file it changes, adds, deletes or moves,
/// then the text of each. A file that has none to show, or not in UTF-8,
/// where two that differ can read the same, has its size and digest instead,
/// or beside it. Of what the edit brings (`brings`) all is there to read: a
/// line the edit left as it was can be part of what now runs.
fn diff(key: &str, a: Option<&Content>, b: Option<&Content>, moved: bool, brings: &Added) -> Result<Review> {
    use std::fmt::Write as _;
    let empty = Content::default();
    let (a, b) = (a.unwrap_or(&empty), b.unwrap_or(&empty));
    let mut review = Review::default();
    let mut body = String::new();
    let mut steps = STEPS;
    for file in a.0.keys().chain(b.0.keys()).collect::<BTreeSet<_>>() {
        let (old, new) = (a.0.get(file), b.0.get(file));
        if old == new && !moved {
            continue;
        }
        let path = shown_name(if file.is_empty() { key } else { file });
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
        let raw = [old, new].map(|content| content.map(|c| STANDARD.decode(c)).transpose());
        let [old_raw, new_raw] = raw;
        let sides = [("This PC", old_raw?), ("The edit", new_raw?)];
        if sides.iter().any(|(_, raw)| raw.as_ref().is_some_and(|raw| std::str::from_utf8(raw).is_err() || raw.contains(&0))) {
            for (side, raw) in &sides {
                if let Some(raw) = raw {
                    let _ = writeln!(review.text, "{side}: {} bytes · SHA-256 {}", raw.len(), system::sha256_hex(raw));
                }
            }
        }
        let texts = sides.map(|(_, raw)| raw.map(|raw| decode(&raw)));
        if texts.iter().any(|text| matches!(text, Some(None))) {
            review.binary.push((review.text.len(), path.clone()));
            review.text.push_str("Binary file\n");
        }
        let [old_text, new_text] = texts.map(Option::flatten);
        if old != new && (old_text.is_some() || new_text.is_some()) {
            let _ = writeln!(body, "\nIn {path}");
            changed_lines(&mut body, &old_text.unwrap_or_default(), &new_text.unwrap_or_default(), &mut steps, brings.says_less_than(file));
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
    let loaded = hash(&queue);
    let registered = crate::environments::driver::Driver::library_targets().ok();
    if let Some(registered) = &registered {
        queue.forget_removed(registered);
    }
    queue.expire(now());
    // A batch the core's exit cut short is settled before anything reads
    // the inbox for a decision.
    if let Err(error) = batch::settle(&dirs, &vault, &mut queue) {
        crate::log::warn("library", &format!("Cannot settle an interrupted Review batch: {error}"));
    }
    if loaded != hash(&queue) {
        queue.commit(&vault)?;
        updated(&queue);
    }
    let before = hash(&queue);
    let result = match work(&dirs, &vault, &mut queue) {
        Ok(result) => result,
        Err(error) => {
            if before != hash(&queue) {
                if let Ok(saved) = Queue::load(&vault) {
                    if queue.pending.keys().ne(saved.pending.keys()) {
                        saved.prune_staging(&vault);
                    }
                }
            }
            return Err(error);
        }
    };
    if let Some(registered) = &registered {
        queue.forget_removed(registered);
    }
    if before != hash(&queue) {
        queue.commit(&vault)?;
        updated(&queue);
    }
    Ok(result)
}

pub(crate) fn target_removed() {
    let result = Vault::existing(&Dirs::current()).and_then(|vault| {
        if vault.is_some() {
            update(|_, _, _| Ok(()))?;
        }
        Ok(())
    });
    if result.is_err() {
        crate::log::warn("library", "Cannot release removed environment's inbox reservations. Will retry on the next inbox update.");
    }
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

/// `Vault::expire` for This PC's archives. Under the Library lock.
pub(super) fn expire(vault: &Vault, now: std::time::SystemTime) -> Result<Vec<String>> {
    let queue = Queue::load(vault)?;
    let waiting = queue.pending.values().flat_map(|row| [row.op.base.as_str(), row.op.submitted.as_str()]).collect();
    vault.expire(&waiting, now)
}

pub(super) fn propose(change: tools::Change, proposal: Proposal) -> Result<Option<String>> {
    update(|dirs, vault, queue| {
        let (root, current, _) = tools::read_source(dirs)?;
        let edit = change.edit(&current, proposal)?;
        let id = queue.stage_local(vault, edit)?;
        if let Some(id) = id.as_ref().filter(|_| root.is_none()) {
            let row = queue.pending.get_mut(id).ok_or(INVALID)?;
            row.first_source = true;
            vault.put(&format!("return-{id}.json"), row)?;
        }
        Ok(id)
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

/// How many rows wait in Review, for the main window's status bar: read from
/// the inbox alone, without the Library.
pub(crate) fn pending() -> std::result::Result<Value, String> {
    if crate::core_volume::root().is_some() {
        return Err(INVALID.into());
    }
    let _guard = super::super::LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let count = || -> Result<usize> {
        let Some(vault) = Vault::existing(&Dirs::current())? else { return Ok(0) };
        Ok(Queue::load(&vault)?.count())
    };
    count().map(|n| json!({"pending":n})).map_err(|e| e.to_string())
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
    let label = crate::agents::shown(caller);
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

#[path = "batch.rs"]
mod batch;
pub(crate) use batch::{accept as accept_all, files as batch_files, plan as batch_plan};

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub(crate) fn removal(target: &str, name: &str, bytes: &[u8]) -> std::result::Result<(), String> {
    if bytes.len() > MAX_WIRE * 2 {
        return Err(INVALID.into());
    }
    let pages: Vec<ExportPage> = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let mut destinations = BTreeSet::new();
    if target == LOCAL
        || pages.len() > (MAX_ITEMS * 2).div_ceil(PAGE)
        || pages.iter().flat_map(|p| &p.edits).any(|edit| !destinations.insert(&edit.op.key))
    {
        return Err(INVALID.into());
    }
    let proposed: BTreeSet<_> = pages
        .iter()
        .flat_map(|page| &page.edits)
        .filter(|edit| edit.op.sessions().next().is_some())
        .map(|edit| edit.op.key.clone())
        .collect();
    for page in pages {
        if page.edits.len() > PAGE {
            return Err(INVALID.into());
        }
        update(|dirs, vault, q| {
            let edits = q.withdraw_first(vault, target, name, page.edits)?;
            let before = q.target_bytes(target)?;
            let first = page.first_seed.then(|| source(dirs).map(|(_, m)| m)).transpose()?;
            for mut edit in edits {
                edit.op.validate(edit.bytes.as_ref())?;
                if first.as_ref().is_some_and(|m| m.items.get(&edit.op.key) == edit.bytes.as_ref()) {
                    continue;
                }
                if let Some((from, base)) = first
                    .as_ref()
                    .and_then(|m| m.other_spelling(&edit.op.key))
                    .filter(|(from, _)| !proposed.contains(*from) && !proposed.contains(&edit.op.key))
                {
                    edit.op.from = Some(from.clone());
                    edit.op.base.clone_from(base);
                    edit.op.id = hash(&edit.op)[..32].to_owned();
                }
                q.stage(vault, target, name, edit, now())?;
            }
            q.check_target_growth(target, before)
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
    // An interrupted replacement is finished, and an interrupted batch's
    // rows settled, before account layout reads any of the source, whether
    // or not an environment is connected. Layout holds the Library lock.
    let settled = Vault::existing(dirs).and_then(|vault| {
        let Some(vault) = vault else { return Ok(()) };
        let mut queue = Queue::load(&vault)?;
        if batch::settle(dirs, &vault, &mut queue)? {
            updated(&queue);
        }
        Ok(())
    });
    if let Err(error) = settled {
        // Layout then asks `unfinished` whether it may go on.
        crate::log::warn("library", &format!("Cannot finish an interrupted Library write: {error}"));
    }
    if CONNECTED.load(Ordering::Relaxed) != 0 {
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

pub(crate) fn outbound(target: &str, cursor: &mut Cursor, environment_text: bool) -> Result<Vec<u8>> {
    if target == LOCAL {
        return Err(INVALID.into());
    }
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
            let manifest = source(dirs)?.1.for_environments(&places_now()?).for_peer(environment_text);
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

/// `wanted`: asked under the Library's lock, for which this may have waited.
pub(crate) fn received(target: &str, name: &str, cursor: &mut Cursor, bytes: &[u8], wanted: impl FnOnce() -> bool) -> Result<String> {
    if bytes.len() > MAX_WIRE {
        return Err(INVALID.into());
    }
    let response: Receipt = serde_json::from_slice(bytes)?;
    let mut destinations = BTreeSet::new();
    if target == LOCAL
        || response.revision != cursor.revision
        || response.edits.len() > response.outstanding
        || response.edits.len() > PAGE
        || response.skipped.len() > MAX_ITEMS
        || response.edits.iter().any(|edit| !destinations.insert(&edit.op.key))
    {
        return Err(INVALID.into());
    }

    update(|_, vault, q| {
        if !wanted() {
            return Err(CHANGED.into());
        }
        q.acknowledged(target, &cursor.sent);
        let edits = q.withdraw_first(vault, target, name, response.edits)?;
        let before = q.target_bytes(target)?;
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
        for edit in edits {
            q.stage(vault, target, name, edit, now())?;
        }
        q.check_target_growth(target, before)?;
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
