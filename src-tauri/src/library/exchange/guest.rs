//! Guest-owned bases and pending returns. Only an acknowledgment of
//! the exact submitted version can release a dirty item for replacement.
use super::super::{Overview, Status};
use super::*;

const JOURNAL: &str = "guest.json";
const ENVIRONMENT_JOURNAL: &str = "guest-environment.json";

// The content may be published before guest.json is durable. Record
// precisely which new bases this delivery can establish before moving
// any item, so replay can distinguish that window from a new edit.
#[derive(Serialize, Deserialize)]
struct Installing {
    before: String,
    #[serde(default)]
    environment_before: Option<String>,
    next: BTreeMap<String, String>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    source: String,
    revision: String,
    bases: BTreeMap<String, String>,
    pending: BTreeMap<String, Operation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    proposed: BTreeMap<String, Proposed>,
    // A proposed deletion can leave a skill directory holding only
    // local files or empty folders. That shell is absent from exchange.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    preserved: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposed {
    submitted: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    author: Option<Proposal>,
    #[serde(default)]
    attribution: Attribution,
}

// Keep this key out of the v4 journal. A rolled-back core cannot scan
// the item and would otherwise mistake its base for a local deletion.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvironmentJournal {
    base: Option<String>,
    pending: Option<Operation>,
    proposed: Option<Proposed>,
}

impl EnvironmentJournal {
    fn is_empty(&self) -> bool {
        self.base.is_none() && self.pending.is_none() && self.proposed.is_none()
    }

    fn restore(self, journal: &mut Journal) {
        if let Some(base) = self.base {
            journal.bases.insert(ENVIRONMENT_TEXT_KEY.into(), base);
        }
        if let Some(pending) = self.pending {
            journal.pending.insert(ENVIRONMENT_TEXT_KEY.into(), pending);
        }
        if let Some(proposed) = self.proposed {
            journal.proposed.insert(ENVIRONMENT_TEXT_KEY.into(), proposed);
        }
    }
}

// A spelling belongs to one snapshot. Compare logical items across
// snapshots, pairing a missing name with its new spelling first, then
// matching same-category moves by the content at the last delivery.
fn paired(
    bases: &BTreeMap<String, String>,
    items: &BTreeMap<String, String>,
    pending: &BTreeMap<String, Operation>,
    proposed: &BTreeMap<String, Proposed>,
) -> BTreeMap<String, String> {
    let mut names: BTreeMap<_, _> = items.keys().map(|k| (k.clone(), k.clone())).collect();
    let mut additions: BTreeSet<_> =
        items.keys().filter(|k| !bases.contains_key(*k) && !proposed.contains_key(*k) && !k.starts_with("system/")).cloned().collect();
    for pass in 0..3 {
        for (old, base) in bases.iter().filter(|(k, _)| !items.contains_key(*k) && !proposed.contains_key(*k)) {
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
    fn load(vault: &Vault) -> Result<Self> {
        Self::read(vault).map(|(journal, _)| journal)
    }

    fn read(vault: &Vault) -> Result<(Self, bool)> {
        let mut journal: Self = vault.get(JOURNAL)?;
        let legacy = journal.take_environment();
        let migrate = !legacy.is_empty();
        vault.get::<Option<EnvironmentJournal>>(ENVIRONMENT_JOURNAL)?.unwrap_or(legacy).restore(&mut journal);
        for entry in journal.proposed.values_mut() {
            if let Some(author) = entry.author.take() {
                entry.attribution.record(author)?;
            }
        }
        Ok((journal, migrate))
    }

    /// The versions of edits This PC has yet to answer.
    fn waiting(&self) -> BTreeSet<String> {
        let sent = self.pending.values().flat_map(|op| [&op.base, &op.submitted]);
        sent.chain(self.proposed.values().map(|p| &p.submitted)).filter(|digest| !digest.is_empty()).cloned().collect()
    }

    fn take_environment(&mut self) -> EnvironmentJournal {
        EnvironmentJournal {
            base: self.bases.remove(ENVIRONMENT_TEXT_KEY),
            pending: self.pending.remove(ENVIRONMENT_TEXT_KEY),
            proposed: self.proposed.remove(ENVIRONMENT_TEXT_KEY),
        }
    }

    fn save(&mut self, vault: &Vault) -> Result<()> {
        let environment = self.take_environment();
        let saved = (|| {
            // Write the section first so interruption during migration
            // never loses the only copy of a base or pending proposal.
            if !environment.is_empty() || vault.get::<Option<EnvironmentJournal>>(ENVIRONMENT_JOURNAL)?.is_some() {
                vault.put(ENVIRONMENT_JOURNAL, &environment)?;
            }
            vault.put(JOURNAL, self)
        })();
        environment.restore(self);
        saved
    }

    fn before_install(&mut self) -> (String, String) {
        let environment = self.take_environment();
        // The ordinary journal's revision is from the last offer. Ignore
        // it when comparing the separately committed environment section.
        let before = (hash(self), hash(&environment));
        environment.restore(self);
        before
    }

    fn unexclude_deleted(&self, root: &Dir, local: &mut Manifest) {
        for key in &self.preserved {
            if local.skipped.contains(key) && empty_skill(root, key).unwrap_or(false) {
                local.skipped.remove(key);
            }
        }
    }

    fn operations(&self, local: &Manifest, source: &str) -> BTreeMap<String, Operation> {
        let names = paired(&self.bases, &local.hashes, &self.pending, &self.proposed);
        let destinations: BTreeSet<_> = names.values().collect();
        let mut result = BTreeMap::new();
        for key in names.keys().chain(self.bases.keys()).chain(self.pending.keys()).chain(self.proposed.keys()).collect::<BTreeSet<_>>() {
            if !names.contains_key(key) && destinations.contains(key) {
                continue;
            }
            let actual = names.get(key).unwrap_or(key);
            let submitted = local.hashes.get(actual).cloned().unwrap_or_default();
            let base = self.bases.get(key).cloned().unwrap_or_default();
            let prior = self.pending.get(key);
            let attribution = self.proposed.get(actual).map(|p| {
                let mut authors = p.attribution.clone();
                authors.direct |= p.submitted != submitted;
                authors
            });
            if prior.is_none() && base == submitted && key == actual {
                continue;
            }
            let op = match prior {
                Some(op) if op.submitted == submitted && op.key == *actual && op.attribution == attribution => op.clone(),
                _ => Operation {
                    // Stable even for an export between the edit and the
                    // next scan. A subsequent change has a different id.
                    id: hash(&(source, key, actual, &base, &submitted, prior.map(|p| &p.id)))[..32].to_owned(),
                    source: prior.map_or(source, |p| &p.source).into(),
                    key: actual.clone(),
                    from: (key != actual).then(|| key.clone()),
                    base,
                    submitted,
                    proposal: None,
                    attribution,
                },
            };
            result.insert(key.clone(), op);
        }
        result
    }

    fn reconcile(
        &mut self,
        dirs: &Dirs,
        vault: &Vault,
        host: Option<&Manifest>,
        acks: &[Ack],
        environment_text: bool,
    ) -> Result<Vec<String>> {
        if let Some(host) = host {
            host.validate()?;
        }
        if self.source.is_empty() && host.is_none() {
            return Ok(vec![]);
        }
        let (root, mut local) = source(dirs)?;
        let legacy_before = hash(self);
        let (before, environment_before) = self.before_install();
        self.preserved.retain(|key| local.skipped.contains(key));
        self.unexclude_deleted(&root, &mut local);
        if let Some(install) = vault.get::<Option<Installing>>(INSTALL)? {
            for (key, next) in install.next {
                let same = match &install.environment_before {
                    Some(expected) if key == ENVIRONMENT_TEXT_KEY => expected == &environment_before,
                    Some(_) => install.before == before,
                    None => install.before == legacy_before,
                };
                if same {
                    if next.is_empty() && local.excluded(&key) && empty_skill(&root, &key)? {
                        local.skipped.remove(&key);
                        self.preserved.insert(key.clone());
                    }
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
                if let Some((from, base)) =
                    first.other_spelling(key).filter(|(from, _)| !self.proposed.contains_key(key) && !self.proposed.contains_key(*from))
                {
                    self.bases.insert(from.clone(), base.clone());
                }
            }
            &first.source
        } else {
            &self.source
        };
        let dirty = self.operations(&local, origin);
        let here = paired(&self.bases, &local.hashes, &self.pending, &self.proposed);
        // An accepted move may also change the bytes. Both snapshots
        // must agree on the move even when the base hash no longer matches.
        let incoming = host.map(|m| paired(&self.bases, &m.hashes, &self.pending, &self.proposed)).unwrap_or_default();
        self.pending.retain(|key, _| dirty.contains_key(key));
        let keys: BTreeSet<_> = here.keys().chain(self.bases.keys()).chain(dirty.keys()).chain(incoming.keys()).cloned().collect();
        let mut wanted = local.items.clone();
        let mut removals = BTreeMap::new();
        let mut additions = BTreeMap::new();
        let mut moves = Vec::new();
        for key in keys {
            let at = here.get(&key).unwrap_or(&key);
            let dest = incoming.get(&key).unwrap_or(&key);
            if [at, dest, &key]
                .into_iter()
                .any(|k| !environment_text && k == ENVIRONMENT_TEXT_KEY || local.excluded(k) || host.is_some_and(|h| h.excluded(k)))
            {
                continue;
            }
            let there = local.items.get(at);
            let next = host.and_then(|m| m.items.get(dest));
            let equal = host.is_some() && at == dest && there == next;
            if let Some(op) = dirty.get(&key) {
                let ack = host.is_some() && acks.iter().any(|a| a.id == op.id && a.submitted == op.submitted);
                if !ack && (!equal || self.pending.contains_key(&key)) {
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
                if !self.pending.contains_key(&key) {
                    self.proposed.remove(at);
                }
                continue;
            }
            if !equal {
                if there.is_some() && (at != dest || next.is_none()) {
                    wanted.remove(at);
                }
                if let Some(value) = next {
                    wanted.insert(dest.clone(), value.clone());
                    if let Some(old) = there.filter(|_| at != dest) {
                        moves.push((at.clone(), dest.clone(), old, value));
                    } else {
                        additions.insert(dest.clone(), (there, value));
                    }
                } else if let Some(old) = there {
                    removals.insert(at.clone(), old);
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
            if !removals.is_empty() || !additions.is_empty() || !moves.is_empty() {
                let next = removals
                    .keys()
                    .chain(additions.keys())
                    .chain(moves.iter().flat_map(|(from, to, _, _)| [from, to]))
                    .map(|key| (key.clone(), digest(expected.items.get(key))))
                    .collect();
                vault.put(INSTALL, &Installing { before, environment_before: Some(environment_before), next })?;
                for (key, old) in removals {
                    unsealed()?;
                    vault.archive(Some(old))?;
                    patch_item(dirs, &root, &key, Some(old), None, false, || Ok(()))?;
                    if empty_skill(&root, &key)? {
                        self.preserved.insert(key);
                    }
                }
                for (from, to, old, new) in moves {
                    unsealed()?;
                    vault.archive(Some(old))?;
                    vault.archive(Some(new))?;
                    move_item(dirs, &root, &from, &to, old, new)?;
                }
                for (key, (old, new)) in additions {
                    unsealed()?;
                    vault.archive(old)?;
                    vault.archive(Some(new))?;
                    patch_item(dirs, &root, &key, old, Some(new), self.preserved.contains(&key), || Ok(()))?;
                    self.preserved.remove(&key);
                }
                let mut after = source(dirs)?.1;
                self.unexclude_deleted(&root, &mut after);
                if after.items != expected.items {
                    return Err(CHANGED.into());
                }
            }
            self.revision = host.revision();
            self.source.clone_from(&host.source);
        }
        Ok(local.skipped.into_iter().collect())
    }

    fn receipt(&self, vault: &Vault, known: &[String], environment_text: bool) -> Result<Receipt> {
        let mut edits = Vec::new();
        let mut size = 0;
        let mut destinations = BTreeSet::new();
        let available = || self.pending.values().filter(|op| environment_text || op.key != ENVIRONMENT_TEXT_KEY);
        let unseen = || available().filter(|op| !known.contains(&op.id));
        for op in unseen().filter(|op| op.reverted()).chain(unseen().filter(|op| !op.reverted())).take(PAGE) {
            if !destinations.insert(&op.key) {
                return Err(INVALID.into());
            }
            let bytes = vault.blob(&op.submitted)?;
            op.validate(bytes.as_ref())?;
            let edit = Return { op: op.clone(), bytes };
            size += serde_json::to_vec(&edit)?.len() + 1;
            if size > MAX_WIRE - 256 * 1024 {
                break;
            }
            edits.push(edit);
        }
        Ok(Receipt { revision: self.revision.clone(), edits, outstanding: available().count(), inventory: None, skipped: vec![] })
    }
}

#[cfg(test)]
thread_local! {
    /// How many items of a test's delivery come before the seal.
    pub(super) static BEFORE_SEAL: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Refuses the next item once a stop or an update holds the environment's
/// requests. The delivery is finished by the next one (`offered`).
fn unsealed() -> Result<()> {
    #[cfg(test)]
    if let Some(left) = BEFORE_SEAL.get() {
        BEFORE_SEAL.set(Some(left.checked_sub(1).ok_or(CHANGED)?));
    }
    Ok(crate::environments::update::guest_command().map(drop)?)
}

/// `Vault::expire` for an environment's own archives. Under the Library lock.
pub(super) fn expire(vault: &Vault, now: std::time::SystemTime) -> Result<Vec<String>> {
    let waiting = Journal::load(vault)?.waiting();
    vault.expire(&waiting.iter().map(String::as_str).collect(), now)
}

pub(super) fn pending_keys(dirs: &Dirs, local: &Manifest) -> Result<BTreeSet<String>> {
    let Some(vault) = Vault::existing(dirs)? else { return Ok(BTreeSet::new()) };
    let journal = Journal::load(&vault)?;
    Ok(journal
        .operations(local, &journal.source)
        .into_iter()
        .filter(|(_, op)| !journal.source.is_empty() || op.attribution.is_some())
        .flat_map(|(original, op)| [original, op.key])
        .collect())
}

#[cfg(target_os = "linux")]
pub(super) fn unexclude_deleted(dirs: &Dirs, root: &Dir, local: &mut Manifest) -> Result<()> {
    if let Some(vault) = Vault::existing(dirs)? {
        Journal::load(&vault)?.unexclude_deleted(root, local);
    }
    Ok(())
}

pub(super) fn propose(dirs: &Dirs, change: tools::Change, proposal: Proposal) -> Result<(bool, bool)> {
    let (root, mut local) = source(dirs)?;
    let vault = Vault::open(dirs)?;
    let mut journal = Journal::load(&vault)?;
    journal.unexclude_deleted(&root, &mut local);
    let edit = change.edit(&local, proposal.clone())?;
    if edit.op.reverted() {
        return Err("The proposal makes no change to this Library item.".into());
    }
    let key = &edit.op.key;
    let own: BTreeSet<_> = journal
        .operations(&local, &journal.source)
        .into_values()
        .filter(|op| op.sessions().any(|id| id == proposal.session))
        .map(|op| op.key)
        .collect();
    if own.len() >= SESSION_PENDING && !own.contains(key) {
        return Err(SESSION_LIMIT.into());
    }
    // Even before the first seed, bound the journal of offline edits.
    if journal.proposed.len() >= MAX_ITEMS * 2 && !journal.proposed.contains_key(key) {
        return Err("Library inbox is full.".into());
    }
    let base = journal.bases.get(key).map_or("", String::as_str);
    let pending = journal.proposed.entry(key.clone()).or_insert_with(|| Proposed {
        submitted: base.into(),
        author: None,
        attribution: Attribution::default(),
    });
    pending.attribution.direct |= pending.submitted != edit.op.base;
    pending.attribution.record(proposal)?;
    pending.submitted.clone_from(&edit.op.submitted);
    let kind = item(key)?.0;
    let leaves_directory = edit.bytes.is_none() && kind != Kind::Instructions;
    let shell = journal.preserved.contains(key);
    if leaves_directory && kind == Kind::Skill {
        journal.preserved.insert(key.clone());
    }
    let reverted = base == edit.op.submitted && (!journal.source.is_empty() || edit.bytes.is_none());
    let mut started = false;
    patch_item(dirs, &root, key, local.items.get(key), edit.bytes.as_ref(), shell, || {
        vault.archive(local.items.get(key))?;
        journal.save(&vault)?;
        started = true;
        Ok(())
    })
    .map_err(|error| {
        if started {
            format!("The Library patch failed. The next scan will report any files that changed. {error}").into()
        } else {
            error
        }
    })?;
    let keeps_local_files = if leaves_directory {
        let (group, name) = key.split_once('/').ok_or(INVALID)?;
        folder(&root, group, false)?.map(|group| folder(&group, name, false)).transpose()?.flatten().is_some()
    } else {
        false
    };
    Ok((keeps_local_files, reverted))
}

pub(super) fn update(dirs: &Dirs, offer: &Offer, environment_text: bool) -> Result<Receipt> {
    let vault = Vault::open(dirs)?;
    let (mut journal, migrate) = Journal::read(&vault)?;
    let before = hash(&journal);
    let waited = journal.waiting();
    let skipped = journal.reconcile(dirs, &vault, offer.manifest.as_ref(), &offer.decisions, environment_text)?;
    // The base of an edit may have been archived long before it, and an edit
    // sent and answered between two looks was never seen waiting: its count
    // begins again here, while the journal still names it.
    for digest in waited.difference(&journal.waiting()) {
        if let Err(error) = vault.blob(digest).and_then(|content| vault.archive(content.as_ref())) {
            crate::log::warn("library", &format!("Cannot renew archive {digest}: {error}"));
        }
    }
    if migrate || before != hash(&journal) {
        journal.save(&vault)?;
    }
    if vault.get::<Option<Installing>>(INSTALL)?.is_some() {
        vault.put(INSTALL, &None::<Installing>)?;
    }
    let mut receipt = journal.receipt(&vault, &offer.known, environment_text)?;
    receipt.skipped = skipped;
    Ok(receipt)
}

/// `update` for an offer of This PC's. One that was broken off leaves open which
/// of its items are This PC's and which were edited here, and a removal saves no
/// edit until that is known. So it is settled at once, as the next pass would.
#[cfg(target_os = "linux")]
pub(super) fn offered(dirs: &Dirs, offer: &Offer, environment_text: bool) -> Result<Receipt> {
    update(dirs, offer, environment_text).inspect_err(|_| {
        if let Err(error) = update(dirs, &Offer::default(), true) {
            crate::log::warn("library", &format!("A delivery that broke off is not settled yet: {error}"));
        }
    })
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
pub(crate) fn seed(manifest: Option<Manifest>, environment_text: bool) -> Result<()> {
    let _guard = super::super::lock()?;
    let dirs = Dirs::current();
    migrate(&dirs)?;
    if manifest.is_some() {
        update(&dirs, &Offer { manifest, ..Default::default() }, environment_text)?;
    } else if let Ok(Some(vault)) = Vault::existing(&dirs) {
        // A paused host Library still leaves the guest's journal safe
        // for rollback, without attempting to reconcile any files.
        if let Ok((mut journal, true)) = Journal::read(&vault) {
            let _ = journal.save(&vault);
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn capture(dirs: &Dirs) -> Result<()> {
    update(dirs, &Offer::default(), true).map(drop)
}

#[cfg(target_os = "linux")]
static INVENTORY: std::sync::Mutex<Option<Inventory>> = std::sync::Mutex::new(None);
#[cfg(target_os = "linux")]
fn remember(overview: &Overview) {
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

/// What the last pass here did not do. A look finds a copy missing and not
/// why: it is on its way unless that pass tried and could not.
#[derive(Debug, Default, PartialEq)]
struct Left {
    /// The copies it could not write, each with why.
    failed: BTreeMap<String, String>,
    /// It wrote none at all.
    paused: bool,
    /// It ended as a whole before it could say what it did: why.
    broken: Option<String>,
}

fn paused(overview: &Overview) -> bool {
    overview.source_problem.is_some() || overview.removal_confirmation.is_some()
}

impl Left {
    fn by(overview: &Overview) -> Self {
        let failed = overview.places.iter().filter(|p| p.status == Status::Failed);
        let failed = failed.map(|p| (p.dest.clone(), p.problem.clone().unwrap_or_default())).collect();
        Self { failed, paused: paused(overview), broken: None }
    }

    fn tell(&self, overview: &mut Overview) {
        let paused = paused(overview);
        // A look that is paused itself says why at its top.
        let broken = self.broken.as_ref().filter(|_| !paused);
        for place in overview.places.iter_mut().filter(|p| p.status == Status::Missing) {
            match self.failed.get(&place.dest).or(broken) {
                Some(why) => (place.status, place.problem) = (Status::Failed, Some(why.clone())),
                None => place.due = !paused,
            }
        }
    }
}

/// What the last pass left, each test's its own.
#[cfg(target_os = "linux")]
fn last<T>(f: impl FnOnce(&mut Option<Left>) -> T) -> T {
    #[cfg(not(test))]
    {
        static LEFT: std::sync::Mutex<Option<Left>> = std::sync::Mutex::new(None);
        f(&mut LEFT.lock().unwrap_or_else(|e| e.into_inner()))
    }
    #[cfg(test)]
    tests::LEFT.with(|left| f(&mut left.borrow_mut()))
}

/// Keeps what a pass left; whether that is other than what the one before did.
#[cfg(target_os = "linux")]
fn keep(left: Left) -> bool {
    last(|last| {
        let news = last.as_ref() != Some(&left);
        *last = Some(left);
        news
    })
}

/// A pass has ended, or failed as a whole: the window reads the environment
/// again where the copies stand otherwise than it was last told.
#[cfg(target_os = "linux")]
pub(super) fn passed(seen: std::result::Result<&Overview, &String>) {
    if crate::core_volume::root().is_none() && !cfg!(test) {
        return;
    }
    let (left, changed) = match seen {
        Ok(overview) => {
            remember(overview);
            (Left::by(overview), !overview.written.is_empty() || !overview.removed.is_empty())
        }
        Err(why) => (Left { broken: Some(why.clone()), ..Default::default() }, false),
    };
    if keep(left) || changed {
        crate::emit::to_ui("library://laid-out", ());
    }
}

#[cfg(target_os = "linux")]
pub(super) fn expect(overview: &mut Overview) {
    last(|left| left.as_ref().unwrap_or(&Left::default()).tell(overview));
}

#[cfg(target_os = "linux")]
pub(crate) fn respond(bytes: &[u8], connection: u64, environment_text: bool) -> Result<Vec<u8>> {
    if crate::core_volume::root().is_none() {
        return Err(INVALID.into());
    }
    let offer: Offer = serde_json::from_slice(bytes)?;
    if offer.known.len() > MAX_ITEMS * 2 || offer.decisions.len() > MAX_ITEMS || offer.confirm.as_ref().is_some_and(|s| !hex(s, 64)) {
        return Err(INVALID.into());
    }
    // One at a time. A link cut while its offer is still at work here comes
    // again on another, which is told so and does not queue behind it.
    static WORKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _working = match WORKING.try_lock() {
        Ok(working) => working,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return Err("the offer before this one is still at work".into()),
    };
    let waited = crate::diagnostics::time("library-exchange", "guest-lock");
    let _guard = super::super::overview::lock_to_lay_out()?;
    drop(waited);
    // Taken under the lock, so that a stop never waits for one that only waits.
    // While it is held no seal is given, and none is waited for here.
    let _admission = crate::environments::update::guest_command()?;
    let dirs = Dirs::current();
    static NEWEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if NEWEST.fetch_max(connection, std::sync::atomic::Ordering::Relaxed) > connection {
        return Err(CHANGED.into());
    }
    let mut receipt = if offer.manifest.is_some() {
        let _time = crate::diagnostics::time("library-exchange", "guest-write");
        offered(&dirs, &offer, environment_text)?
    } else {
        let vault = Vault::open(&dirs)?;
        Journal::load(&vault)?.receipt(&vault, &offer.known, environment_text)?
    };
    if offer.manifest.is_some() || offer.confirm.is_some() {
        unsealed()?;
        let _time = crate::diagnostics::time("library-exchange", "guest-layout");
        let overview = super::super::overview_confirming(true, offer.confirm.as_deref().map(super::super::Confirmation::Token))?;
        if overview.source_problem.is_some() {
            return Err(INVALID.into());
        }
    }
    receipt.inventory = INVENTORY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !environment_text {
        receipt.skipped.retain(|key| key != ENVIRONMENT_TEXT_KEY);
    }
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
            Journal::load(&v)?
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
    let mut local = scan(&root, source.clone())?;
    j.unexclude_deleted(&root, &mut local);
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

    #[cfg(target_os = "linux")]
    thread_local! {
        pub(super) static LEFT: std::cell::RefCell<Option<Left>> = const { std::cell::RefCell::new(None) };
    }

    #[test]
    fn a_rolled_back_guest_has_no_unknown_base_or_pending_environment_edit() {
        let fixture = super::super::super::testkit::Fixture::new("environment-journal-rollback");
        std::fs::create_dir_all(&fixture.dirs.data).unwrap();
        let dir = fixture.dirs.root.join(ENVIRONMENT_TEXT_KEY);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("TEXT.md");
        std::fs::write(&path, "Installed baseline").unwrap();
        let legacy = source(&fixture.dirs).unwrap().1;
        let vault = Vault::open(&fixture.dirs).unwrap();
        // Model the previous v5 release's combined journal.
        let journal = Journal { source: legacy.source.clone(), bases: legacy.hashes, ..Default::default() };
        vault.put(JOURNAL, &journal).unwrap();
        std::fs::write(&path, "Pending override").unwrap();
        let receipt = update(&fixture.dirs, &Offer::default(), true).unwrap();
        assert_eq!(receipt.edits[0].op.key, ENVIRONMENT_TEXT_KEY);

        // The v4 binary loads just guest.json and cannot inventory this item.
        let rolled_back: Journal = vault.get(JOURNAL).unwrap();
        assert!(!rolled_back.bases.contains_key(ENVIRONMENT_TEXT_KEY));
        assert!(!rolled_back.pending.contains_key(ENVIRONMENT_TEXT_KEY));
        let old_inventory = source(&fixture.dirs).unwrap().1.for_peer(false);
        assert!(rolled_back.operations(&old_inventory, &rolled_back.source).is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "Pending override");
        assert_eq!(Journal::load(&vault).unwrap().pending[ENVIRONMENT_TEXT_KEY], receipt.edits[0].op);
    }

    /// A new account's copies are on their way until a pass that could not
    /// write one says why, and none is while the library is paused.
    #[test]
    fn a_missing_copy_is_due_unless_the_last_pass_could_not_write_it() {
        use crate::library::{overview::overview_for, testkit, LibrarySettings};
        let f = testkit::Fixture::new("due-copies");
        std::fs::create_dir_all(&f.dirs.data).unwrap();
        f.skill("review", "v1");
        f.instructions("main", "Be brief.\n");
        let lib =
            LibrarySettings { instructions: testkit::first(testkit::all()), skills: testkit::skills(&["review"]), ..Default::default() };
        let see = |act: bool| overview_for(&f.dirs, lib.clone(), f.accounts.clone(), act, None).unwrap();
        let told = |left: &Left, mut o: Overview| {
            left.tell(&mut o);
            o.places.into_iter().map(|p| (p.status, p.due, p.problem)).collect::<Vec<_>>()
        };
        let mut pass = see(false);
        assert!(pass.places.len() > 2 && pass.places.iter().all(|p| p.status == Status::Missing && !p.due));
        let due = (Status::Missing, true, None);
        assert!(told(&Left::default(), see(false)).iter().all(|p| *p == due));
        (pass.places[0].status, pass.places[0].problem) = (Status::Failed, Some("disk full".into()));
        let after = told(&Left::by(&pass), see(false));
        assert_eq!(after[0], (Status::Failed, false, Some("disk full".into())));
        assert!(after[1..].iter().all(|p| *p == due));
        let mut held = see(false);
        held.source_problem = Some("The library folder is not there.".into());
        assert!(Left::by(&held) != Left::default(), "and that is news");
        assert!(told(&Left::default(), held).iter().all(|p| *p == (Status::Missing, false, None)));
        let done = see(true);
        assert!(Left::by(&done) == Left::default() && told(&Left::default(), done).iter().all(|p| p.0 == Status::Current));
    }

    /// A pass that failed as a whole, over the lock, the settings or its own
    /// ledger, leaves no copy on its way: each missing one says why, until a
    /// pass comes through.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_pass_that_failed_as_a_whole_says_why_no_copy_came() {
        use crate::library::{library_overview, library_sync, overview, testkit, DATA_AT, LOCK_AT, SAVE_FAILS};
        let f = testkit::Fixture::new("due-broken");
        f.skill("review", "v1");
        let data = f.dirs.data.clone();
        std::fs::create_dir_all(data.join("no-lock")).unwrap();
        let lock_at = |name: &str| LOCK_AT.with(|l| *l.borrow_mut() = Some(data.join(name)));
        lock_at("lock");
        DATA_AT.with(|p| *p.borrow_mut() = Some(data.clone()));
        let settings = data.join("settings.json");
        let good = serde_json::json!({
            "accountsRoot": f.base.join("accounts"),
            "library": { "source": f.dirs.root, "skills": { "review": ["all"] } }
        })
        .to_string();
        std::fs::write(&settings, &good).unwrap();
        let look = || {
            let mut seen = library_overview().unwrap();
            expect(&mut seen);
            assert!(!seen.places.is_empty());
            seen.places.into_iter().map(|p| (p.status, p.due, p.problem)).collect::<Vec<_>>()
        };
        let coming = |seen: Vec<_>| seen.iter().all(|p| *p == (Status::Missing, true, None));
        let says = |why: String| look().iter().all(|p| *p == (Status::Failed, false, Some(why.clone())));
        assert!(coming(look()));

        // Refused the lock, by Sync's way and by a session's start's.
        lock_at("no-lock");
        let by_sync = library_sync(None).err().unwrap();
        assert!(by_sync.contains("no lock on") && says(by_sync));
        last(|left| *left = None);
        let by_start = overview(true).err().unwrap();
        assert!(says(by_start));
        lock_at("lock");

        std::fs::write(&settings, &good[..28]).unwrap();
        let unread = library_sync(None).err().unwrap();
        let paused = look();
        assert!(paused.iter().all(|p| *p == (Status::Missing, false, None)), "said once, at the top: {paused:?}");
        std::fs::write(&settings, &good).unwrap();
        assert!(unread.contains("settings.json") && says(unread.clone()));
        assert!(!keep(Left { broken: Some(unread), ..Default::default() }), "the same again is no news");

        SAVE_FAILS.with(|fails| fails.set(true));
        let unsaved = library_sync(None).err().unwrap();
        SAVE_FAILS.with(|fails| fails.set(false));
        assert!(unsaved.contains("will not write"), "{unsaved}");
        assert!(last(|left| left.as_ref().unwrap().broken == Some(unsaved)) && look().iter().all(|p| !p.1));

        library_sync(None).unwrap();
        assert!(last(|left| *left == Some(Left::default())), "nothing is left undone");
        assert!(look().iter().all(|p| p.0 == Status::Current));
        LOCK_AT.with(|l| *l.borrow_mut() = None);
        DATA_AT.with(|p| *p.borrow_mut() = None);
        crate::settings::forget_for_test();
    }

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
            let page = j.receipt(&v, &known, true).unwrap();
            assert_eq!(page.edits.len(), size);
            known.extend(page.edits.into_iter().map(|edit| edit.op.id));
        }
    }
}
