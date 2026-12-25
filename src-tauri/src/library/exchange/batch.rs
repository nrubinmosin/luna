//! Accept all: one confirmation for every pending edit that a single
//! Accept could take without anything more to read or decide. The plan is
//! built under the Library lock from the inbox, This PC's copies and what
//! layout goes by (settings, accounts, ledger), and its token binds the
//! window's confirmation to exactly that plan: anything that changes in
//! between gives another token, and the batch is refused whole. An edit that
//! needs a look of its own (a conflict, an exclusion, a binary file, a
//! request from a session, a second edit of the same item, the Library
//! limits, a layout that would stop to confirm removal) stays in Review with
//! its reason.
//!
//! A batch goes forward only. Each edit is written as single Accept writes
//! it, and its row leaves Review, on disk, before the next is written; a
//! failure stops the batch there. The edits are written in an order that
//! keeps the Library within its limits after each one, so a batch that stops
//! leaves nothing single Accept would have refused. A journal of the batch,
//! written before the first edit, lets recovery take out of Review the rows
//! of edits a stop it could not record (the core's exit, a failed inbox
//! write) left on This PC.
//!
//! What environments stage is theirs to size, so the plan reads each staged
//! version once however many edits share it and keeps only what it needs to
//! know of it (`Facts`), and the reply is bounded: what a bound leaves out is
//! counted, and said, never dropped.
use super::super::super::{LayoutCheck, Patched};
use super::*;
use luna_window::dto::SKILL_RUNS;
use std::rc::Rc;

pub(crate) const STALE: &str = "Review changed. Refresh the list before accepting.";
const SEVERAL: &str = "Several edits target this item.";
const CASE: &str = "Two names differ only in case. Review them separately.";
const ONLY_HERE: &str = "This item now runs only on This PC. Review it separately.";
const NEWER: &str = "A newer version is on This PC.";
const BINARY: &str = "Contains a binary file.";
const REQUESTED: &str = "A session asked for a decision on this edit. Decide it separately.";
const UNREADABLE: &str = "This edit can't be read. Review it separately.";
const LIMITS: &str = "Accepting this with the others goes over the Library limits. Review it separately.";
const FULL: &str = "One batch takes up to 200 edits. Accept these first, then the rest.";
const LAST_SKILLS: &str = "This layout would remove the last skill copies. Confirm it separately.";
const LAST_INSTRUCTIONS: &str = "This layout would remove the last instructions copies. Confirm it separately.";
const LAST_BOTH: &str = "This layout would remove the last skill and instructions copies. Confirm it separately.";
const REPLACEMENT: &str = "This layout replaces the environment's Library. Confirm it separately.";
const ADDED: &str = "Added files.txt";
/// The edits one batch takes; the rest wait for the next (`FULL`).
const BATCH_EDITS: usize = 200;
/// The files listed of an edit at once: in the plan, and in each page the
/// window asks for after it (`files`).
const SHOWN_PATHS: usize = 100;
/// The room for all the paths of one reply; an edit past it lists fewer, and
/// the window pages the rest.
const PATH_BYTES: usize = 1 << 20;
/// The held edits the plan names; the rest are counted.
const SHOWN_HELD: usize = 500;
/// The accepted edits a failure's message names; the saved versions list
/// every one.
const NAMED: usize = 20;

const KINDS: [&str; 3] = ["Add", "Update", "Delete"];

/// One edit of a batch as its journal has it.
#[derive(Serialize, Deserialize)]
struct Entry {
    id: String,
    key: String,
    from: Option<String>,
    /// The digest of what the edit leaves there.
    new: String,
}

/// A batch's edits, written before the first of them is.
#[derive(Serialize, Deserialize, Default)]
struct Journal {
    edits: Vec<Entry>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(super) struct Unit {
    id: String,
    view: String,
    target: String,
    item: String,
    /// Each file with what the batch does to it (Add, Update or Delete), or,
    /// once accepted, what reversing it takes (Added or Saved): the first
    /// `SHOWN_PATHS` of them.
    paths: Vec<(&'static str, String)>,
    /// How many more there are, in the order of `KINDS`.
    #[serde(skip_serializing_if = "is_none")]
    more: [usize; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Serialize, Debug)]
pub(super) struct Plan {
    token: String,
    accept: Vec<Unit>,
    hold: Vec<Unit>,
    /// The held edits past `SHOWN_HELD`.
    #[serde(rename = "heldMore")]
    held_more: usize,
}

/// What a version of an item is, without its content.
struct Facts {
    files: BTreeMap<String, File>,
    raw: usize,
    json: usize,
    /// Text with nothing in it, which lays out nothing.
    blank: bool,
    runs: Runs,
}

struct File {
    hash: String,
    text: bool,
}

/// Items, bytes, files and bytes on the wire: what the Library's limits count.
type Size = [usize; 4];
/// The limits a scan of the Library takes items up to (disk.rs `inventory`):
/// past any of them it leaves items out.
const ROOM: Size = [MAX_ITEMS, MAX_SOURCE, MAX_FILES, MAX_INVENTORY_WIRE];

fn raw_len(base64: &str) -> usize {
    (base64.len() / 4 * 3).saturating_sub(base64.bytes().rev().take_while(|b| *b == b'=').count())
}

fn size_of(key: &str, content: &Content) -> Result<Size> {
    Ok([1, content.0.values().map(|text| raw_len(text)).sum(), content.0.len(), item_wire_size(key, content)?])
}

impl Facts {
    fn of(content: &Content) -> Result<Self> {
        let mut files = BTreeMap::new();
        let mut blank = false;
        for (path, text) in &content.0 {
            let raw = STANDARD.decode(text)?;
            blank |= path.is_empty() && String::from_utf8_lossy(&raw).trim().is_empty();
            files.insert(path.clone(), File { hash: system::sha256_hex(&raw), text: decode(&raw).is_some() });
        }
        let [_, raw, _, json] = size_of("", content)?;
        Ok(Self { files, raw, json, blank, runs: content.runs()? })
    }

    fn size(&self, key: &str) -> Size {
        [1, self.raw, self.files.len(), self.json + key.len() * 2]
    }
}

/// The versions a plan asks about, each read once: what environments and
/// sessions staged, and This PC's own.
struct Versions<'a> {
    vault: &'a Vault,
    current: &'a Manifest,
    staged: BTreeMap<(String, String), Option<Rc<Facts>>>,
    ours: BTreeMap<String, Rc<Facts>>,
}

impl<'a> Versions<'a> {
    fn new(vault: &'a Vault, current: &'a Manifest) -> Self {
        Self { vault, current, staged: BTreeMap::new(), ours: BTreeMap::new() }
    }

    fn ours(&mut self, key: &str) -> Result<Option<Rc<Facts>>> {
        if let Some(facts) = self.ours.get(key) {
            return Ok(Some(facts.clone()));
        }
        let Some(content) = self.current.items.get(key) else { return Ok(None) };
        let facts = Rc::new(Facts::of(content)?);
        self.ours.insert(key.into(), facts.clone());
        Ok(Some(facts))
    }

    /// What `op` leaves, checked as single Accept checks it: None where the
    /// item goes.
    fn staged(&mut self, op: &Operation) -> Result<Option<Rc<Facts>>> {
        op.validate_record(!op.submitted.is_empty())?;
        if op.submitted.is_empty() {
            return Ok(None);
        }
        // The content's own check goes by the kind of item, and for a system
        // text by which one.
        let kind = if op.key.starts_with("system/") { op.key.as_str() } else { op.key.split('/').next().unwrap_or_default() };
        let slot = (op.submitted.clone(), kind.to_owned());
        if !self.staged.contains_key(&slot) {
            let read = || -> Result<Rc<Facts>> {
                let content = self.vault.blob(&op.submitted)?.ok_or(INVALID)?;
                content.checked(&op.key)?;
                Ok(Rc::new(Facts::of(&content)?))
            };
            let facts = read().ok();
            self.staged.insert(slot.clone(), facts);
        }
        match &self.staged[&slot] {
            Some(facts) => Ok(Some(facts.clone())),
            None => Err(INVALID.into()),
        }
    }
}

/// One edit that is to be applied: what This PC has now and what replaces it.
struct Change {
    id: String,
    key: String,
    from: Option<String>,
    /// The digest of what replaces it, empty where the item goes.
    new: String,
    ours: Option<Rc<Facts>>,
    theirs: Option<Rc<Facts>>,
}

impl Change {
    fn original(&self) -> &str {
        self.from.as_deref().unwrap_or(&self.key)
    }

    fn removes(&self) -> bool {
        self.theirs.is_none() || self.from.is_some()
    }

    /// What leaves the Library, and what comes.
    fn sizes(&self) -> (Size, Size) {
        let size = |facts: &Option<Rc<Facts>>, key: &str| facts.as_ref().map_or([0; 4], |f| f.size(key));
        (size(&self.ours, self.original()), size(&self.theirs, &self.key))
    }

    /// The Library after this edit, where that is within its limits.
    fn after(&self, used: &Size) -> Option<Size> {
        let (gone, come) = self.sizes();
        let next = std::array::from_fn(|n| (used[n] + come[n]).saturating_sub(gone[n]));
        next.iter().zip(ROOM).all(|(n, room)| *n <= room).then_some(next)
    }

    fn grows(&self) -> bool {
        let (gone, come) = self.sizes();
        come.iter().zip(gone).any(|(come, gone)| *come > gone)
    }

    /// The files the edit adds, at their Library paths: what reversing it
    /// removes. A file put back under a name differing only in case is the
    /// added one on a disk that folds case: never listed for removal.
    fn added(&self) -> Vec<String> {
        let paths = |facts: &Option<Rc<Facts>>, key: &str| -> Vec<String> {
            facts.iter().flat_map(|f| f.files.keys()).map(|file| in_library(key, file)).collect()
        };
        let saved: BTreeSet<_> = paths(&self.ours, self.original()).iter().map(|path| path.to_uppercase()).collect();
        paths(&self.theirs, &self.key).into_iter().filter(|path| !saved.contains(&path.to_uppercase())).collect()
    }

    /// What reversing the edit takes, as the window lists it: the files it
    /// added, the very ones `Added files.txt` has, then those it replaced.
    fn saved(&self, mut unit: Unit, room: &mut usize) -> Unit {
        let replaced = self.ours.iter().flat_map(|f| &f.files).filter(|(file, old)| {
            self.from.is_some() || self.theirs.as_ref().and_then(|t| t.files.get(*file)).is_none_or(|new| new.hash != old.hash)
        });
        let mut list = Listing::new(0, room);
        self.added().iter().for_each(|path| list.push(0, "Added", || escaped(path)));
        replaced.for_each(|(file, _)| list.push(2, "Saved", || escaped(&in_library(self.original(), file))));
        (unit.paths, unit.more) = (list.paths, list.more);
        unit
    }
}

fn in_library(key: &str, file: &str) -> String {
    match (item(key).map(|(kind, _)| kind), file.is_empty()) {
        (Ok(Kind::System), true) => format!("{key}/TEXT.md"),
        (_, true) => key.to_owned(),
        _ => format!("{key}/{file}"),
    }
}

/// A run of an edit's files: up to `SHOWN_PATHS` of them past the first
/// `skip`, while there is room, and a count of the rest.
struct Listing<'a> {
    skip: usize,
    room: &'a mut usize,
    paths: Vec<(&'static str, String)>,
    more: [usize; 3],
}

impl<'a> Listing<'a> {
    fn new(skip: usize, room: &'a mut usize) -> Self {
        Self { skip, room, paths: Vec::new(), more: [0; 3] }
    }

    fn push(&mut self, kind: usize, name: &'static str, path: impl FnOnce() -> String) {
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        // Once one is only counted, so are those after it.
        if self.paths.len() < SHOWN_PATHS && is_none(&self.more) {
            let path = path();
            // Its JSON escapes each backslash of the path again.
            let size = path.len() + path.matches('\\').count() + 16;
            if let Some(room) = self.room.checked_sub(size) {
                *self.room = room;
                self.paths.push((name, path));
                return;
            }
        }
        self.more[kind] += 1;
    }
}

fn is_none(more: &[usize; 3]) -> bool {
    more.iter().all(|n| *n == 0)
}

/// What the edit does to each file, as the window lists it: a path within
/// the item (or the item's own file), except for a rename, where both
/// names are spelled out.
fn paths(
    op: &Operation,
    ours: Option<&Facts>,
    theirs: Option<&Facts>,
    skip: usize,
    room: &mut usize,
) -> (Vec<(&'static str, String)>, [usize; 3]) {
    let mut list = Listing::new(skip, room);
    let empty = BTreeMap::new();
    let (a, b) = (ours.map_or(&empty, |f| &f.files), theirs.map_or(&empty, |f| &f.files));
    if op.from.is_some() && ours.is_some() {
        a.keys().for_each(|file| list.push(2, KINDS[2], || shown_name(&in_library(op.original(), file))));
        b.keys().for_each(|file| list.push(0, KINDS[0], || shown_name(&in_library(&op.key, file))));
        return (list.paths, list.more);
    }
    for file in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
        let kind = match (a.get(file), b.get(file)) {
            (None, _) => 0,
            (_, None) => 2,
            (Some(x), Some(y)) if x.hash != y.hash => 1,
            _ => continue,
        };
        list.push(kind, KINDS[kind], || shown_name(if file.is_empty() { &op.key } else { file }));
    }
    (list.paths, list.more)
}

/// Whether a file the edit changes is not text: single Accept asks for a
/// check on each such file, and a batch cannot give one.
fn binary(op: &Operation, ours: Option<&Facts>, theirs: Option<&Facts>) -> bool {
    let changed = |a: Option<&Facts>, b: Option<&Facts>| {
        a.is_some_and(|a| {
            a.files
                .iter()
                .filter(|(_, file)| !file.text)
                .any(|(path, file)| op.from.is_some() || b.and_then(|b| b.files.get(path)).is_none_or(|other| other.hash != file.hash))
        })
    };
    changed(ours, theirs) || changed(theirs, ours)
}

fn folded(row: &Row) -> [String; 2] {
    [row.op.original().to_uppercase(), row.op.key.to_uppercase()]
}

/// The order to write the edits in, by index: each within the Library's
/// limits once those before it are written, so stopping anywhere leaves a
/// Library within them. Those that take room from no limit go first. The
/// others are left with why: no room, or a batch already full.
fn in_order(changes: &[Change], mut used: Size) -> (Vec<usize>, Vec<(usize, &'static str)>) {
    let mut order = Vec::new();
    let mut left: Vec<_> = (0..changes.len()).collect();
    left.sort_by_key(|n| changes[*n].grows());
    // One that has no room now may have it after a later one.
    loop {
        let before = order.len();
        left.retain(|n| match changes[*n].after(&used).filter(|_| order.len() < BATCH_EDITS) {
            Some(next) => {
                used = next;
                order.push(*n);
                false
            }
            None => true,
        });
        if order.len() == before {
            break;
        }
    }
    let left = left.into_iter().map(|n| (n, if changes[n].after(&used).is_some() { FULL } else { LIMITS })).collect();
    (order, left)
}

/// Why an environment's layout waits: the copies it would remove, by the
/// kinds among them.
fn waits(inventory: &Inventory) -> &'static str {
    if inventory.replacement {
        return REPLACEMENT;
    }
    // An account's instructions file, not a skill's folder of that name.
    let instructions = |path: &String| {
        let mut parts = path.rsplit(['/', '\\']);
        matches!(parts.next(), Some("CLAUDE.md" | "AGENTS.md")) && parts.next() != Some("skills")
    };
    match (inventory.items.iter().any(instructions), inventory.items.iter().all(instructions)) {
        (true, true) => LAST_INSTRUCTIONS,
        (true, false) => LAST_BOTH,
        _ => LAST_SKILLS,
    }
}

impl Queue {
    /// The batch as it stands: which rows one confirmation may accept, which
    /// stay, and why. `reasons` are This PC's exclusions by item.
    fn plan(
        &self,
        dirs: &Dirs,
        vault: &Vault,
        current: &Manifest,
        reasons: &BTreeMap<String, &'static str>,
        layout: Option<&LayoutCheck>,
    ) -> Result<(Plan, Vec<Change>)> {
        // Each item as the file system may fold its case, with the rows
        // aimed at it and the names they spell it with.
        let mut targets: BTreeMap<String, (usize, BTreeSet<&str>)> = BTreeMap::new();
        for row in self.pending.values() {
            for (folded, key) in folded(row).into_iter().zip([row.op.original(), row.op.key.as_str()]) {
                targets.entry(folded).or_default().1.insert(key);
            }
            for key in folded(row).into_iter().collect::<BTreeSet<_>>() {
                targets.entry(key).or_default().0 += 1;
            }
        }
        let spelled: BTreeMap<_, _> = current.items.keys().map(|key| (key.to_uppercase(), key.as_str())).collect();
        // Past its limits already, the Library is read as far as they go: an
        // edit of any size, a deletion too, moves where that is, and with it
        // which items sessions have.
        let over = reasons.values().any(|why| *why == OVER_LIMITS);
        let mut versions = Versions::new(vault, current);
        let places = places_now()?;
        let mut changes = Vec::new();
        let mut held: BTreeMap<&str, String> = BTreeMap::new();
        for (id, row) in &self.pending {
            let op = &row.op;
            let excluded = [op.original(), op.key.as_str()].into_iter().find(|key| current.excluded(key));
            let another = |key: &str| spelled.get(&key.to_uppercase()).is_some_and(|there| *there != key && *there != op.original());
            let reason = if let Some(key) = excluded {
                let why =
                    reasons.iter().find(|(k, _)| k.to_uppercase() == key.to_uppercase()).map_or("Item could not be read safely.", |r| *r.1);
                Some(format!("Excluded on This PC. {why}"))
            } else if let Some(why) = row.refused(current, &places) {
                Some(why.into())
            } else if row.elsewhere(current, &places) {
                Some(ONLY_HERE.into())
            } else if folded(row).iter().any(|key| targets[key].0 > 1) {
                let spellings = folded(row).iter().any(|key| targets[key].1.len() > 1);
                Some(if spellings { CASE } else { SEVERAL }.into())
            } else if row.prompt.is_some() {
                Some(REQUESTED.into())
            } else if row.conflicts(current) {
                Some(NEWER.into())
            } else if !op.submitted.is_empty() && another(&op.key) {
                Some(CASE.into())
            } else {
                let ours = versions.ours(op.original())?;
                match versions.staged(op) {
                    Err(_) => Some(UNREADABLE.into()),
                    Ok(theirs) => {
                        let brings = match (&theirs, &ours) {
                            (Some(theirs), Some(ours)) => theirs.runs.since(&ours.runs),
                            (Some(theirs), None) => theirs.runs.since(&Runs::default()),
                            (None, _) => Added::default(),
                        };
                        let other = if binary(op, ours.as_deref(), theirs.as_deref()) { Some(BINARY) } else { over.then_some(LIMITS) };
                        let runs = brings.refused().or_else(|| (!brings.is_empty()).then(|| SKILL_RUNS.into()));
                        let why: Vec<_> = runs.into_iter().chain(other.map(str::to_owned)).collect();
                        if !why.is_empty() {
                            let why = why.join(" ");
                            held.insert(id, why);
                            continue;
                        }
                        let from = op.from.clone().filter(|_| ours.is_some());
                        changes.push(Change { id: id.clone(), key: op.key.clone(), from, new: op.submitted.clone(), ours, theirs });
                        None
                    }
                }
            };
            if let Some(reason) = reason {
                held.insert(id, reason);
            }
        }
        let mut used = [0; 4];
        for (key, content) in &current.items {
            let size = size_of(key, content)?;
            used = std::array::from_fn(|n| used[n] + size[n]);
        }
        // Holding an edit changes what the others leave, so the checks run
        // over the set to be written until none is held: the Library limits,
        // and a layout that would stop to confirm removal (overview.rs
        // `confirm_removal`) where it would not stop now. Removals of the
        // kind go first, then the kind's other edits.
        let (order, left) = loop {
            let (order, left) = in_order(&changes, used);
            let paused = match layout {
                Some(layout) => layout.newly_paused(dirs, &order.iter().map(|n| patched(&changes[*n])).collect::<Vec<_>>()),
                None => [false; 2],
            };
            if paused == [false; 2] {
                break (order, left);
            }
            let before = changes.len();
            for (paused, prefix, why) in [(paused[0], "skills/", LAST_SKILLS), (paused[1], "instructions/", LAST_INSTRUCTIONS)] {
                let of_kind = |c: &Change| paused && c.key.starts_with(prefix);
                let removals = changes.iter().any(|c| of_kind(c) && c.removes());
                changes.retain(|c| {
                    let hold = of_kind(c) && (c.removes() || !removals);
                    if hold {
                        if let Some((id, _)) = self.pending.get_key_value(&c.id) {
                            held.insert(id, why.into());
                        }
                    }
                    !hold
                });
            }
            if changes.len() == before {
                break (order, left);
            }
        };
        for (n, why) in left {
            if let Some((id, _)) = self.pending.get_key_value(&changes[n].id) {
                held.insert(id, why.into());
            }
        }
        let mut changes: Vec<_> = changes.into_iter().map(Some).collect();
        let changes: Vec<_> = order.into_iter().filter_map(|n| changes[n].take()).collect();
        let mut room = PATH_BYTES;
        let accept: Vec<_> = changes
            .iter()
            .map(|c| {
                let row = &self.pending[&c.id];
                let mut unit = Self::unit(&c.id, row, current, None);
                (unit.paths, unit.more) = paths(&row.op, c.ours.as_deref(), c.theirs.as_deref(), 0, &mut room);
                unit
            })
            .collect();
        let held_more = held.len().saturating_sub(SHOWN_HELD);
        let mut hold = Vec::new();
        for (id, reason) in held.into_iter().take(SHOWN_HELD) {
            let row = &self.pending[id];
            let mut unit = Self::unit(id, row, current, Some(reason));
            if let Ok(theirs) = versions.staged(&row.op) {
                let ours = versions.ours(row.op.original())?;
                (unit.paths, unit.more) = paths(&row.op, ours.as_deref(), theirs.as_deref(), 0, &mut room);
            }
            hold.push(unit);
        }
        for (id, layout) in self.layouts.iter().filter(|(_, l)| !l.approved) {
            hold.push(Unit {
                id: id.clone(),
                view: hash(&(id, &layout.inventory)),
                target: layout.name.clone(),
                item: "Layout confirmation".into(),
                paths: Vec::new(),
                more: [0; 3],
                reason: Some(waits(&layout.inventory).into()),
            });
        }
        let token = hash(&(current.revision(), layout.map(LayoutCheck::fingerprint), &accept, &hold, held_more));
        Ok((Plan { token, accept, hold, held_more }, changes))
    }

    fn unit(id: &str, row: &Row, current: &Manifest, reason: Option<String>) -> Unit {
        Unit {
            id: id.into(),
            view: Self::view(row, current),
            target: row.name.clone(),
            item: row.item_label(true),
            paths: Vec::new(),
            more: [0; 3],
            reason,
        }
    }

    /// Applies the plan the window showed. The previous versions go to an
    /// archive of the batch's own and its edits to the journal first; then
    /// each edit is written as single Accept writes it, and its row leaves
    /// Review, on disk, before the next. A failure stops the batch: what was
    /// written stays accepted, the rest stay in Review, and the error names
    /// each accepted edit.
    fn accept_all(
        &mut self,
        dirs: &Dirs,
        vault: &Vault,
        token: &str,
        ids: &[String],
        read_layout: &dyn Fn(&Dirs, &Dir) -> std::result::Result<LayoutCheck, String>,
    ) -> Result<Accepted> {
        let (root, current, reasons) = match recovered_root(dirs)? {
            Some(_) => {
                let (root, current, reasons) = source_inventory(dirs)?;
                (Some(root), current, reasons)
            }
            None => (None, absent(dirs), BTreeMap::new()),
        };
        let layout = root.as_ref().map(|root| read_layout(dirs, root)).transpose()?;
        let (plan, changes) = self.plan(dirs, vault, &current, &reasons, layout.as_ref())?;
        if plan.token != token || plan.accept.is_empty() || plan.accept.iter().map(|u| &u.id).ne(ids.iter()) {
            return Err(STALE.into());
        }
        let root = match root {
            Some(root) => root,
            None => {
                dirs.make_root()?;
                dirs.open_root()?
            }
        };
        let (saved, folder) = vault.save_batch(&changes, &current)?;
        let shown = dirs.data.join("library-conflicts").join(&saved).to_string_lossy().into_owned();
        let entry = |c: &Change| Entry { id: c.id.clone(), key: c.key.clone(), from: c.from.clone(), new: c.new.clone() };
        vault.put(BATCH, &Some(Journal { edits: changes.iter().map(entry).collect() }))?;
        let mut accepted = Vec::new();
        // The edits on This PC, or on their way there.
        let mut written = Vec::new();
        let mut failure = None;
        // A stop that leaves the journal for recovery to settle.
        let mut unsettled = None;
        for (change, unit) in changes.iter().zip(&plan.accept) {
            let label = self
                .pending
                .get(&change.id)
                .map_or_else(String::new, |row| format!("{} from {}", row.item_label(false), escaped(&row.name)));
            let expected = current.digest_of(change.original());
            let write = vault
                .blob(&change.new)
                .and_then(|new| install(dirs, &root, vault, &change.key, change.from.as_deref(), expected, new.as_ref()));
            if let Err(error) = write {
                // A write that stopped partway left its intent: recovery
                // finishes it, or puts a rename back. One it can't finish
                // keeps its intent, and the journal, for the next.
                match recover(dirs, &root, vault) {
                    Ok(()) if installed(&root, &change.key, change.from.as_deref(), &change.new).unwrap_or(false) => {
                        forget_deleted(&change.key, change.from.as_deref(), &change.new);
                    }
                    Ok(()) => {
                        failure = Some(error.to_string());
                        break;
                    }
                    Err(_) => {
                        failure = Some(error.to_string());
                        unsettled = Some(format!(
                            "{label} was left partway: Luna finishes it before the next layout and takes it out of Review. Until then \
                             the copies in accounts stay as they are."
                        ));
                        written.push((change, unit));
                        break;
                    }
                }
            }
            accepted.push(label.clone());
            written.push((change, unit));
            if let Err(error) = self.resolve(vault, &change.id).and_then(|()| self.commit(vault)) {
                failure = Some(error.to_string());
                unsettled = Some(format!("{label} is in the Library, and leaves Review once Luna can save the inbox."));
                break;
            }
        }
        if unsettled.is_none() && vault.put(BATCH, &None::<Journal>).is_err() {
            crate::log::warn("library", "Cannot clear the Review batch journal. Recovery clears it.");
        }
        let mut room = PATH_BYTES;
        let items = written.iter().map(|(change, unit)| change.saved((*unit).clone(), &mut room)).collect();
        let mut done = Accepted { count: accepted.len(), archive: shown, items, error: None };
        let Some(why) = failure else {
            return Ok(done);
        };
        if written.is_empty() {
            return Err(why.into());
        }
        // The folder lists what the batch added, not what it was going to.
        if written.len() < changes.len() && list_added(&folder, written.iter().map(|(change, _)| *change)).is_err() {
            crate::log::warn("library", "Cannot shorten the list of files a stopped Review batch added.");
        }
        let mut error = format!("{} {} of {} edits were accepted", sentence(&why), accepted.len(), changes.len());
        if !accepted.is_empty() {
            let named = accepted.len().min(NAMED);
            error += &format!(": {}", accepted[..named].join(", "));
            if accepted.len() > named {
                error += &format!(" and {} more", accepted.len() - named);
            }
        }
        error += &format!(". The rest stay in Review. The previous versions are in {saved}.");
        if let Some(rest) = unsettled {
            error += &format!(" {rest}");
        }
        done.error = Some(error);
        Ok(done)
    }

    /// The rows of a batch that stopped where it could not record it (the
    /// core's exit, a failed inbox write) leave Review where their edit is on
    /// This PC, under the name it gives; the rest stay. After `recover`,
    /// under the Library lock.
    fn settle_batch(&mut self, root: &Dir, vault: &Vault) -> Result<bool> {
        let Some(journal) = vault.get::<Option<Journal>>(BATCH)? else {
            return Ok(false);
        };
        for edit in &journal.edits {
            if self.pending.contains_key(&edit.id) && installed(root, &edit.key, edit.from.as_deref(), &edit.new).unwrap_or(false) {
                forget_deleted(&edit.key, edit.from.as_deref(), &edit.new);
                self.resolve(vault, &edit.id)?;
            }
        }
        self.commit(vault)?;
        vault.put(BATCH, &None::<Journal>)?;
        Ok(true)
    }
}

/// Finishes what was cut short: an interrupted write (`recover`), then the
/// rows of an interrupted batch. Under the Library lock; whether or not
/// anything is connected, before account layout reads the source.
pub(super) fn settle(dirs: &Dirs, vault: &Vault, queue: &mut Queue) -> Result<bool> {
    let Some(root) = recovered_root(dirs)? else {
        return Ok(false);
    };
    queue.settle_batch(&root, vault)
}

/// The item as the edit leaves it, for the layout check.
fn patched(change: &Change) -> Patched {
    Patched { key: change.key.clone(), from: change.from.clone(), lays: change.theirs.as_ref().map(|facts| !facts.blank) }
}

#[derive(Debug)]
pub(super) struct Accepted {
    count: usize,
    archive: String,
    /// The edits written, with what reversing each takes.
    items: Vec<Unit>,
    error: Option<String>,
}

/// Lists the files `changes` add in the batch's folder, in place of any list
/// there.
fn list_added<'a>(dir: &Dir, changes: impl Iterator<Item = &'a Change>) -> Result<()> {
    let added: String = changes.flat_map(Change::added).map(|path| path + "\n").collect();
    if added.is_empty() && dir.open_file(ADDED)?.is_none() {
        return Ok(());
    }
    save_over(dir, ADDED, added.as_bytes())
}

impl Vault {
    /// A folder of the batch's own under library-conflicts with each item's
    /// previous files at their Library paths, and the files the batch adds
    /// listed in `Added files.txt`: copying the folder's items back and
    /// removing the listed files reverses the batch. Written in full before
    /// any Library file is.
    fn save_batch(&self, changes: &[Change], current: &Manifest) -> Result<(String, Dir)> {
        let stamp = jiff::ZonedDateTime::now();
        let mut n = 1;
        let mut name = batch_folder(&stamp, n);
        while folder(&self.0, &name, false)?.is_some() {
            n += 1;
            if n > 99 {
                return Err(INVALID.into());
            }
            name = batch_folder(&stamp, n);
        }
        let dir = folder(&self.0, &name, true)?.ok_or(INVALID)?;
        for change in changes {
            for (file, bytes) in current.items.get(change.original()).iter().flat_map(|old| &old.0) {
                save_file(&dir, &in_library(change.original(), file), &STANDARD.decode(bytes)?)?;
            }
        }
        list_added(&dir, changes.iter())?;
        Ok((name, dir))
    }
}

/// More of an edit's files than the plan lists, from `from` on, for the view
/// of it the window has.
pub(crate) fn files(id: &str, view: &str, from: usize) -> std::result::Result<Value, String> {
    if crate::core_volume::root().is_some() {
        return Err(INVALID.into());
    }
    let _guard = super::super::super::LOCK.lock().unwrap_or_else(|e| e.into_inner());
    files_in(&Dirs::current(), id, view, from).map_err(|e| e.to_string())
}

pub(super) fn files_in(dirs: &Dirs, id: &str, view: &str, from: usize) -> Result<Value> {
    let vault = Vault::existing(dirs)?.ok_or(CHANGED)?;
    let queue = Queue::load(&vault)?;
    let row = queue.pending.get(id).ok_or(CHANGED)?;
    let current = match super::super::super::open_source(dirs, dirs.is_default)? {
        // The whole of it, as the plan had it: an item's exclusion can turn on
        // those beside it.
        Some(root) => inventory(&root, incarnation(dirs, &root)?)?.0,
        None => absent(dirs),
    };
    if Queue::view(row, &current) != view {
        return Err(CHANGED.into());
    }
    let mut versions = Versions::new(&vault, &current);
    let (ours, theirs) = (versions.ours(row.op.original())?, versions.staged(&row.op)?);
    let mut room = PATH_BYTES;
    let (paths, more) = paths(&row.op, ours.as_deref(), theirs.as_deref(), from, &mut room);
    Ok(json!({"paths":paths,"more":more}))
}

pub(crate) fn plan() -> std::result::Result<Value, String> {
    if crate::core_volume::root().is_some() {
        return Err(INVALID.into());
    }
    let _guard = super::super::super::LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dirs = Dirs::current();
    let read = || -> Result<Value> {
        let Some(vault) = Vault::existing(&dirs)? else {
            return Ok(json!({"token":"","accept":[],"hold":[],"heldMore":0}));
        };
        let mut queue = Queue::load(&vault)?;
        queue.expire(now());
        let (current, reasons, layout) = match super::super::super::open_source(&dirs, dirs.is_default)? {
            Some(root) => {
                let (current, reasons) = inventory(&root, incarnation(&dirs, &root)?)?;
                (current, reasons, Some(LayoutCheck::read(&dirs, &root)?))
            }
            None => (absent(&dirs), BTreeMap::new(), None),
        };
        Ok(serde_json::to_value(queue.plan(&dirs, &vault, &current, &reasons, layout.as_ref())?.0)?)
    };
    read().map_err(|e| e.to_string())
}

pub(crate) fn accept(token: &str, ids: &[String]) -> std::result::Result<Value, String> {
    let mut done = None;
    let saved = update(|dirs, vault, q| {
        done = Some(q.accept_all(dirs, vault, token, ids, &LayoutCheck::read)?);
        // The status bar's count, should the inbox not save after this.
        updated(q);
        Ok(())
    });
    let done = outcome(done, saved, || super::super::super::library_sync(None).map(|overview| overview.source_problem));
    changed();
    let done = done?;
    Ok(json!({"accepted":done.count,"archive":done.archive,"items":done.items,"error":done.error}))
}

/// What a batch came to once the inbox was saved after it and its edits were
/// laid out: neither failing makes what it accepted unaccepted, nor takes the
/// place of what it has to say.
pub(super) fn outcome(
    done: Option<Accepted>,
    saved: Result<()>,
    lay_out: impl FnOnce() -> std::result::Result<Option<String>, String>,
) -> std::result::Result<Accepted, String> {
    let Some(mut done) = done else {
        return Err(saved.err().map_or_else(|| INVALID.to_owned(), |e| e.to_string()));
    };
    if let Err(error) = saved {
        // Each accepted edit's row was saved out of the inbox as it was
        // written, or the batch stopped there and said so.
        crate::log::warn("library", &format!("Cannot save the Library inbox after a Review batch: {error}"));
    }
    let problem = match lay_out() {
        Ok(None) => return Ok(done),
        Ok(Some(problem)) => problem,
        Err(error) => format!("The accepted edits are in the Library but not in the accounts yet. {}", sentence(&error)),
    };
    done.error = Some(done.error.map_or_else(|| problem.clone(), |error| format!("{error} {problem}")));
    Ok(done)
}

/// The layout check over a fixture's own settings and accounts.
#[cfg(test)]
pub(super) fn test_layout(
    lib: &crate::settings::LibrarySettings,
    accounts: &[crate::accounts::AccountInfo],
) -> impl Fn(&Dirs, &Dir) -> std::result::Result<LayoutCheck, String> {
    let (lib, accounts) = (lib.clone(), accounts.to_vec());
    move |dirs, root| LayoutCheck::read_with(dirs, root, lib.clone(), accounts.clone())
}

#[cfg(test)]
pub(super) fn plan_with(
    dirs: &Dirs,
    q: &Queue,
    vault: &Vault,
    layout: &dyn Fn(&Dirs, &Dir) -> std::result::Result<LayoutCheck, String>,
) -> Plan {
    let (root, current, reasons) = source_inventory(dirs).unwrap();
    let layout = layout(dirs, &root).unwrap();
    q.plan(dirs, vault, &current, &reasons, Some(&layout)).unwrap().0
}

#[cfg(test)]
impl Plan {
    pub(super) fn token(&self) -> &str {
        &self.token
    }
    pub(super) fn accepted(&self) -> Vec<(&str, &str)> {
        self.accept.iter().map(|u| (u.id.as_str(), u.item.as_str())).collect()
    }
    pub(super) fn ids(&self) -> Vec<String> {
        self.accept.iter().map(|u| u.id.clone()).collect()
    }
    pub(super) fn held(&self) -> Vec<(&str, &str)> {
        self.hold.iter().map(|u| (u.item.as_str(), u.reason.as_deref().unwrap_or_default())).collect()
    }
    pub(super) fn paths(&self, item: &str) -> Vec<(&str, &str)> {
        self.accept
            .iter()
            .chain(&self.hold)
            .filter(|u| u.item == item)
            .flat_map(|u| u.paths.iter().map(|(k, p)| (*k, p.as_str())))
            .collect()
    }
}

#[cfg(test)]
impl Queue {
    /// The journal a batch of all that waits writes before its first edit.
    pub(super) fn journal(&self, vault: &Vault) {
        let entry = |(id, row): (&String, &Row)| Entry {
            id: id.clone(),
            key: row.op.key.clone(),
            from: row.op.from.clone(),
            new: row.op.submitted.clone(),
        };
        vault.put(BATCH, &Some(Journal { edits: self.pending.iter().map(entry).collect() })).unwrap();
    }
    pub(super) fn accept_all_for(
        &mut self,
        dirs: &Dirs,
        vault: &Vault,
        token: &str,
        ids: &[String],
        layout: &dyn Fn(&Dirs, &Dir) -> std::result::Result<LayoutCheck, String>,
    ) -> Result<Accepted> {
        self.accept_all(dirs, vault, token, ids, layout)
    }
}

#[cfg(test)]
impl Accepted {
    pub(super) fn count(&self) -> usize {
        self.count
    }
    pub(super) fn archive(&self) -> &str {
        &self.archive
    }
    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub(super) fn saved(&self) -> Vec<(&str, &str)> {
        self.items.iter().flat_map(|u| u.paths.iter().map(|(k, p)| (*k, p.as_str()))).collect()
    }
}
