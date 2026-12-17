//! Guest-owned bases and pending returns. Only an acknowledgment of
//! the exact submitted version can release a dirty item for replacement.
use super::*;

const JOURNAL: &str = "guest.json";
const INSTALL: &str = "pending-bases.json";

// The content may be published before guest.json is durable. Record
// precisely which new bases this delivery can establish before moving
// any item, so replay can distinguish that window from a new edit.
#[derive(Serialize, Deserialize)]
struct Installing {
    before: String,
    next: BTreeMap<String, String>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    source: String,
    revision: String,
    bases: BTreeMap<String, String>,
    pending: BTreeMap<String, Operation>,
    // Recorded before publish. A scan or stopped-volume export attaches
    // the reason only if it finds exactly the bytes the session proposed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    proposed: BTreeMap<String, Proposed>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposed {
    submitted: String,
    author: Proposal,
}

// A spelling belongs to one snapshot. Compare logical items across
// snapshots, pairing a missing name with its new spelling first, then
// matching same-category moves by the content at the last delivery.
fn paired(
    bases: &BTreeMap<String, String>,
    items: &BTreeMap<String, String>,
    pending: &BTreeMap<String, Operation>,
) -> BTreeMap<String, String> {
    let mut names: BTreeMap<_, _> = items.keys().map(|k| (k.clone(), k.clone())).collect();
    let mut additions: BTreeSet<_> = items.keys().filter(|k| !bases.contains_key(*k) && !k.starts_with("system/")).cloned().collect();
    for pass in 0..3 {
        for (old, base) in bases.iter().filter(|(k, _)| !items.contains_key(*k)) {
            if names.contains_key(old) {
                continue;
            }
            let Some(new) = additions
                .iter()
                .find(|k| match pass {
                    0 => old.to_uppercase() == k.to_uppercase(),
                    1 => pending.get(old).is_some_and(|p| &p.key == *k),
                    _ => base == &items[*k] && old.split('/').next() == k.split('/').next(),
                })
                .cloned()
            else {
                continue;
            };
            additions.remove(&new);
            names.remove(&new);
            names.insert(old.clone(), new);
        }
    }
    names
}

impl Journal {
    fn operations(&self, local: &Manifest, source: &str) -> BTreeMap<String, Operation> {
        let names = paired(&self.bases, &local.hashes, &self.pending);
        let mut result = BTreeMap::new();
        for key in names.keys().chain(self.bases.keys()).chain(self.pending.keys()).chain(self.proposed.keys()).collect::<BTreeSet<_>>() {
            let actual = names.get(key).unwrap_or(key);
            let submitted = local.hashes.get(actual).cloned().unwrap_or_default();
            let base = self.bases.get(key).cloned().unwrap_or_default();
            let prior = self.pending.get(key);
            let proposal = self.proposed.get(actual).filter(|p| p.submitted == submitted).map(|p| &p.author);
            if prior.is_none() && proposal.is_none() && base == submitted && key == actual {
                continue;
            }
            let op = match prior {
                Some(op) if op.submitted == submitted && op.key == *actual && (proposal.is_none() || op.proposal.as_ref() == proposal) => {
                    op.clone()
                }
                _ => Operation {
                    // Stable even for an export between the edit and the
                    // next scan. A subsequent change has a different id.
                    id: hash(&(source, key, actual, &base, &submitted, prior.map(|p| &p.id)))[..32].to_owned(),
                    source: prior.map_or(source, |p| &p.source).into(),
                    key: actual.clone(),
                    from: (key != actual).then(|| key.clone()),
                    base,
                    submitted,
                    proposal: proposal.cloned(),
                },
            };
            result.insert(key.clone(), op);
        }
        result
    }

    fn reconcile(&mut self, dirs: &Dirs, vault: &Vault, host: Option<&Manifest>, acks: &[Ack]) -> Result<Vec<String>> {
        if let Some(host) = host {
            host.validate()?;
        }
        if self.source.is_empty() && host.is_none() {
            return Ok(vec![]);
        }
        let (root, local) = source(dirs)?;
        let before = hash(self);
        self.proposed.retain(|key, p| local.excluded(key) || digest(local.items.get(key)) == p.submitted);
        if let Some(install) = vault.get::<Option<Installing>>(INSTALL)? {
            if install.before == before {
                for (key, next) in install.next {
                    if !local.excluded(&key) && digest(local.items.get(&key)) == next {
                        self.pending.remove(&key);
                        if next.is_empty() {
                            self.bases.remove(&key);
                        } else {
                            self.bases.insert(key, next);
                        }
                    }
                }
            }
        }
        let origin = if self.source.is_empty() {
            let first = host.ok_or(INVALID)?;
            // No prior journal can pair these names. An existing guest
            // spelling is a proposed move against today's host item.
            for key in local.items.keys() {
                if let Some((from, base)) = first.other_spelling(key) {
                    self.bases.insert(from.clone(), base.clone());
                }
            }
            &first.source
        } else {
            &self.source
        };
        let dirty = self.operations(&local, origin);
        let here = paired(&self.bases, &local.hashes, &self.pending);
        // An accepted move may also change the bytes. Both snapshots
        // must agree on the move even when the base hash no longer matches.
        let incoming = host.map(|m| paired(&self.bases, &m.hashes, &self.pending)).unwrap_or_default();
        let keys: BTreeSet<_> = here.keys().chain(self.bases.keys()).chain(dirty.keys()).chain(incoming.keys()).cloned().collect();
        let mut wanted = local.items.clone();
        let mut removals = BTreeMap::new();
        let mut additions = BTreeMap::new();
        for key in keys {
            let at = here.get(&key).unwrap_or(&key);
            let dest = incoming.get(&key).unwrap_or(&key);
            if [at, dest, &key].into_iter().any(|k| local.excluded(k) || host.is_some_and(|h| h.excluded(k))) {
                continue;
            }
            let there = local.items.get(at);
            let next = host.and_then(|m| m.items.get(dest));
            let equal = host.is_some() && at == dest && there == next;
            if let Some(op) = dirty.get(&key) {
                let ack = host.is_some() && acks.iter().any(|a| a.id == op.id && a.submitted == op.submitted);
                if !ack && (!equal || self.pending.contains_key(&key) || op.proposal.is_some()) {
                    if self.pending.get(&key) != Some(op) {
                        vault.archive(there)?;
                        let mut op = op.clone();
                        // A new edit after a prior decision needs a fresh identity.
                        op.id = crate::secret::random_hex(16);
                        self.pending.insert(key, op);
                    }
                    continue;
                }
            }
            if host.is_none() {
                continue;
            }
            if !equal {
                if there.is_some() && (at != dest || next.is_none()) {
                    wanted.remove(at);
                    removals.insert(at.clone(), digest(there));
                }
                if let Some(value) = next {
                    wanted.insert(dest.clone(), value.clone());
                    additions.insert(dest.clone(), if at == dest { digest(there) } else { String::new() });
                }
            }
            self.pending.remove(&key);
            self.proposed.remove(at);
            self.bases.remove(&key);
            if let Some(v) = next {
                self.bases.insert(dest.clone(), hash(v));
            }
        }
        if let Some(host) = host {
            let mut expected = Manifest::from_items(local.source, wanted);
            expected.skipped.clone_from(&local.skipped);
            // The combined inventory may contain both a full batch of
            // local edits and the incoming items. Validate each snapshot
            // independently, never use the union as a wire budget.
            if !removals.is_empty() || !additions.is_empty() {
                let next = removals.keys().chain(additions.keys()).map(|key| (key.clone(), digest(expected.items.get(key)))).collect();
                vault.put(INSTALL, &Installing { before, next })?;
                for (key, old) in removals {
                    replace(dirs, &root, vault, &key, None, &old, None)?;
                }
                for (key, old) in additions {
                    replace(dirs, &root, vault, &key, None, &old, host.items.get(&key))?;
                }
                let after = source(dirs)?.1;
                if after.items != expected.items {
                    return Err(CHANGED.into());
                }
            }
            self.revision = host.revision();
            self.source.clone_from(&host.source);
        }
        Ok(local.skipped.into_iter().collect())
    }

    fn receipt(&self, vault: &Vault, known: &[String]) -> Result<Receipt> {
        let mut edits = Vec::new();
        let mut size = 0;
        for op in self.pending.values().filter(|op| !known.contains(&op.id)).take(PAGE) {
            let bytes = vault.blob(&op.submitted)?;
            op.validate(bytes.as_ref())?;
            let edit = Return { op: op.clone(), bytes };
            size += serde_json::to_vec(&edit)?.len() + 1;
            if size > MAX_WIRE - 256 * 1024 {
                break;
            }
            edits.push(edit);
        }
        Ok(Receipt { revision: self.revision.clone(), edits, outstanding: self.pending.len(), inventory: None, skipped: vec![] })
    }
}

pub(super) fn pending_keys(dirs: &Dirs, local: &Manifest) -> Result<BTreeSet<String>> {
    let Some(vault) = Vault::existing(dirs)? else { return Ok(BTreeSet::new()) };
    let journal: Journal = vault.get(JOURNAL)?;
    Ok(journal
        .operations(local, &journal.source)
        .into_iter()
        .filter(|(_, op)| !journal.source.is_empty() || op.proposal.is_some())
        .flat_map(|(original, op)| [original, op.key])
        .collect())
}

pub(super) fn propose(dirs: &Dirs, change: tools::Change, proposal: Proposal) -> Result<()> {
    let (root, local) = source(dirs)?;
    let vault = Vault::open(dirs)?;
    let mut journal: Journal = vault.get(JOURNAL)?;
    let edit = change.edit(&local, proposal.clone())?;
    let key = &edit.op.key;
    let own: BTreeSet<_> = journal
        .operations(&local, &journal.source)
        .into_values()
        .filter(|op| op.proposal.as_ref().is_some_and(|p| p.session == proposal.session))
        .map(|op| op.key)
        .collect();
    if own.len() >= SESSION_PENDING && !own.contains(key) {
        return Err(SESSION_LIMIT.into());
    }
    // Even before the first seed, bound the journal of offline edits.
    journal.proposed.retain(|k, p| local.excluded(k) || digest(local.items.get(k)) == p.submitted);
    if journal.proposed.len() >= MAX_ITEMS * 2 && !journal.proposed.contains_key(key) {
        return Err("Library inbox is full.".into());
    }
    journal.proposed.insert(key.clone(), Proposed { submitted: edit.op.submitted, author: proposal });
    vault.put(JOURNAL, &journal)?;
    replace(dirs, &root, &vault, key, None, &edit.op.base, edit.bytes.as_ref())
}

pub(super) fn update(dirs: &Dirs, offer: &Offer) -> Result<Receipt> {
    let vault = Vault::open(dirs)?;
    let mut journal: Journal = vault.get(JOURNAL)?;
    let before = hash(&journal);
    let skipped = journal.reconcile(dirs, &vault, offer.manifest.as_ref(), &offer.decisions)?;
    if before != hash(&journal) {
        vault.put(JOURNAL, &journal)?;
    }
    if vault.get::<Option<Installing>>(INSTALL)?.is_some() {
        vault.put(INSTALL, &None::<Installing>)?;
    }
    let mut receipt = journal.receipt(&vault, &offer.known)?;
    receipt.skipped = skipped;
    Ok(receipt)
}

#[cfg(target_os = "linux")]
fn migrate(dirs: &Dirs) -> Result<()> {
    let volume = crate::core_volume::root().ok_or(INVALID)?;
    let parent = Dir::open_itself(volume)?;
    let data = Dir::open_itself(&dirs.data)?;
    if !data.same_device(&parent)? {
        return Err(INVALID.into());
    }
    if let Some(old) = folder(&data, "library", false)? {
        if !old.entries()?.is_empty() {
            let id = old.id()?;
            drop(old);
            data.move_child_dir("library", &parent, "library", &id)?;
            folder(&data, "library", true)?;
        }
    }
    // SAFETY: geteuid has no preconditions.
    crate::secret::claim_private(&dirs.root, unsafe { libc::geteuid() })?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn seed(manifest: Option<Manifest>) -> Result<()> {
    let _guard = super::super::lock()?;
    let dirs = Dirs::current();
    migrate(&dirs)?;
    if manifest.is_some() {
        update(&dirs, &Offer { manifest, ..Default::default() })?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn capture(dirs: &Dirs) -> Result<()> {
    update(dirs, &Offer::default()).map(drop)
}

#[cfg(target_os = "linux")]
static INVENTORY: std::sync::Mutex<Option<Inventory>> = std::sync::Mutex::new(None);
#[cfg(target_os = "linux")]
pub(crate) fn remember(overview: &super::super::Overview) {
    if crate::core_volume::root().is_some() && overview.source_problem.is_none() {
        *INVENTORY.lock().unwrap_or_else(|e| e.into_inner()) = overview.removal_confirmation.as_ref().map(|r| Inventory {
            token: r.token.clone(),
            replacement: r.replacement,
            items: if r.replacement {
                overview
                    .skills
                    .iter()
                    .map(|s| format!("skills/{}", s.name))
                    .chain(overview.instructions.iter().map(|i| format!("instructions/{}.md", i.name)))
                    .collect()
            } else {
                r.copies.clone()
            },
        });
    }
}
#[cfg(target_os = "linux")]
pub(crate) fn respond(bytes: &[u8], connection: u64) -> Result<Vec<u8>> {
    if crate::core_volume::root().is_none() {
        return Err(INVALID.into());
    }
    let offer: Offer = serde_json::from_slice(bytes)?;
    if offer.known.len() > MAX_ITEMS * 2 || offer.decisions.len() > MAX_ITEMS || offer.confirm.as_ref().is_some_and(|s| !hex(s, 64)) {
        return Err(INVALID.into());
    }
    let _guard = super::super::lock()?;
    let dirs = Dirs::current();
    static NEWEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if NEWEST.fetch_max(connection, std::sync::atomic::Ordering::Relaxed) > connection {
        return Err(CHANGED.into());
    }
    let mut receipt = if offer.manifest.is_some() {
        update(&dirs, &offer)?
    } else {
        let vault = Vault::open(&dirs)?;
        vault.get::<Journal>(JOURNAL)?.receipt(&vault, &offer.known)?
    };
    if offer.manifest.is_some() || offer.confirm.is_some() {
        let overview = super::super::overview_confirming(true, offer.confirm.as_deref().map(super::super::Confirmation::Token))?;
        if overview.source_problem.is_some() {
            return Err(INVALID.into());
        }
    }
    receipt.inventory = INVENTORY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(serde_json::to_vec(&receipt)?)
}

// Removal reads a stopped volume, including edits made since the
// last scan. Derive a stable id for changes that have no journal entry
// so a lost reply followed by a retry cannot add a second return.
#[cfg(target_os = "linux")]
pub(crate) fn export(data: &std::path::Path) -> Result<Vec<u8>> {
    let volume = Dir::open_itself(data.parent().ok_or(INVALID)?)?;
    let data_dir = data.file_name().and_then(|name| name.to_str()).filter(|name| matches!(*name, ".luna" | "luna")).ok_or(INVALID)?;
    let data = folder(&volume, data_dir, false)?.ok_or(INVALID)?;
    let vault = Vault::for_export(&data)?;
    let j: Journal = match vault {
        None => Journal::default(),
        Some(v) => {
            if v.get::<Option<Installing>>(INSTALL)?.is_some() {
                return Err(CHANGED.into());
            }
            v.get(JOURNAL)?
        }
    };
    let legacy = folder(&data, "library", false)?;
    let root = match folder(&volume, "library", false)? {
        Some(dir) => {
            if let Some(d) = &legacy {
                if !d.entries()?.is_empty() {
                    return Err(INVALID.into());
                }
            }
            dir
        }
        None if j.source.is_empty() => match legacy {
            Some(d) => d,
            None => return Ok(b"[]".to_vec()),
        },
        None => return Err(INVALID.into()),
    };
    let source = if j.source.is_empty() { hash(&root.id()?) } else { j.source.clone() };
    let local = scan(&root, source.clone())?;
    if !local.skipped.is_empty() {
        return Err(INVALID.into());
    }
    let mut edits = Vec::new();
    for op in j.operations(&local, &source).into_values() {
        let bytes = local.items.get(&op.key).cloned();
        op.validate(bytes.as_ref())?;
        edits.push(Return { op, bytes });
    }
    let pages: Vec<_> = edits.chunks(PAGE).map(|p| ExportPage { first_seed: j.source.is_empty(), edits: p.to_vec() }).collect();
    let bytes = serde_json::to_vec(&pages)?;
    if bytes.len() > MAX_WIRE * 2 {
        return Err(INVALID.into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_rename_batch_compacts_and_drains_in_pages() {
        let f = crate::library::testkit::Fixture::new("rename-page");
        std::fs::create_dir_all(&f.dirs.data).unwrap();
        let v = Vault::open(&f.dirs).unwrap();
        let c = Content(BTreeMap::from([("SKILL.md".into(), STANDARD.encode("demo"))]));
        v.archive(Some(&c)).unwrap();
        let mut j = Journal::default();
        let mut items = BTreeMap::new();
        for i in 0..257 {
            j.bases.insert(format!("skills/old-{i}"), hash(&c));
            items.insert(format!("skills/new-{i}"), c.clone());
        }
        let m = Manifest::from_items("b".repeat(64), items);
        j.pending = j.operations(&m, &m.source);
        assert_eq!(j.pending.len(), 257);
        let mut known = vec![];
        for size in [PAGE, PAGE, 1, 0] {
            let page = j.receipt(&v, &known).unwrap();
            assert_eq!(page.edits.len(), size);
            known.extend(page.edits.into_iter().map(|edit| edit.op.id));
        }
    }
}
