//! A Library item crosses the boundary as data. The guest never picks a
//! host path, supplies a layout token for This PC or decides a return.
use super::skill_runs::{Added, Runs};
use super::{check_name, check_skill_name, system, Dirs, INSTRUCTIONS_DIR};
use crate::held::{Dir, EntryKind};
use crate::settings::{RunPlace, RunPlaces, RunsOn};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};

mod disk;
#[cfg(any(test, target_os = "linux"))]
pub(super) mod guest;
pub(super) mod host;
mod recovery;
mod tools;
use disk::*;
#[cfg(target_os = "linux")]
pub(crate) use guest::{export, respond, seed};
pub(crate) use host::{
    accept_all, batch_files, batch_plan, incoming, legible, outbound, page, pending, received, removal, request, review, target_removed,
    Cursor,
};
use recovery::*;
pub(crate) use tools::{get, list, proposal_fits, propose};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
/// Removes the versions kept in `library-conflicts` whose edits were settled 30
/// days ago (`Vault::expire`), This PC's or this environment's. Called every
/// few hours (pty/probe.rs).
pub(crate) fn expire_archives() {
    if let Err(error) = expire_in(&Dirs::current(), std::time::SystemTime::now()) {
        crate::log::warn("library", &format!("Cannot clean out library-conflicts: {error}"));
    }
}

fn expire_in(dirs: &Dirs, now: std::time::SystemTime) -> Result<Vec<String>> {
    let _guard = super::lock()?;
    let Some(vault) = Vault::existing(dirs)? else { return Ok(Vec::new()) };
    #[cfg(target_os = "linux")]
    if crate::core_volume::root().is_some() {
        return guest::expire(&vault, now);
    }
    host::expire(&vault, now)
}

const INVALID: &str = "Unsafe or invalid Library item.";
const CHANGED: &str = "The Library changed. Review the current diff before deciding.";
const MAX_FILE: usize = 1 << 20;
const MAX_ITEM: usize = 2 << 20;
const MAX_SOURCE: usize = 4 << 20;
pub(crate) const MAX_WIRE: usize = 7 << 20;
const MAX_INVENTORY_WIRE: usize = MAX_WIRE - 512 * 1024;
const MAX_ITEMS: usize = 512;
const PAGE: usize = 128;
const MAX_FILES: usize = 4096;
pub(super) const MAX_PATH: usize = 768;
const SESSION_PENDING: usize = 8;
const ENVIRONMENT_TEXT_KEY: &str = "system/environment";
const SESSION_LIMIT: &str =
    "This session already has 8 Library proposals awaiting review. Wait for a decision or revise one of those proposals.";

fn hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}
fn hash(value: &impl Serialize) -> String {
    system::sha256_hex(&serde_json::to_vec(value).expect("Library records serialize"))
}
fn digest(content: Option<&Content>) -> String {
    content.map(hash).unwrap_or_default()
}
fn item_wire_size(key: &str, content: &Content) -> Result<usize> {
    Ok(serde_json::to_vec(content)?.len() + key.len() * 2 + 100)
}
fn portable(part: &str) -> Result<()> {
    let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    if part.is_empty() || part.len()>255 || part.ends_with([' ','.']) || part.starts_with(".luna-") ||
        part.eq_ignore_ascii_case(".git") || part.ends_with(super::TMP_SUFFIX) ||
        part.chars().any(|c|c.is_control()||matches!(c,'/'|'\\'|':'|'*'|'?'|'"'|'<'|'>'|'|'|'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')) ||
        matches!(stem.as_str(),"CON"|"PRN"|"NUL"|"AUX"|"CONIN$"|"CONOUT$"|"CLOCK$") ||
        ["COM","LPT"].iter().any(|p|stem.strip_prefix(p).is_some_and(|s|s.chars().count()==1&&s.ends_with(|c:char|c.is_ascii_digit()||matches!(c,'¹'|'²'|'³')))) {
        return Err(INVALID.into());
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
enum Kind {
    Skill,
    Instructions,
    System,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Proposal {
    session: String,
    label: String,
    why: String,
}

impl Proposal {
    fn validate(&self) -> Result<()> {
        if self.session.is_empty() || self.session.len() > 128 || self.label.chars().count() > 120 || self.why.chars().count() > 500 {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

const REASONS_PER_ITEM: usize = 8;
const AUTHORS_PER_ITEM: usize = 128;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attribution {
    reasons: Vec<Proposal>,
    other_sessions: BTreeSet<String>,
    direct: bool,
}

impl Attribution {
    fn sessions(&self) -> impl Iterator<Item = &str> {
        self.reasons.iter().map(|p| p.session.as_str()).chain(self.other_sessions.iter().map(String::as_str))
    }

    #[cfg(any(test, target_os = "linux"))]
    fn record(&mut self, author: Proposal) -> Result<()> {
        if let Some(first) = self.reasons.iter_mut().find(|p| p.session == author.session) {
            *first = author;
        } else if !self.other_sessions.contains(&author.session) {
            if self.reasons.len() < REASONS_PER_ITEM {
                self.reasons.push(author);
            } else if self.reasons.len() + self.other_sessions.len() < AUTHORS_PER_ITEM {
                self.other_sessions.insert(author.session);
            } else {
                return Err("This Library item has too many pending authors. Wait for review.".into());
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        let sessions: BTreeSet<_> = self.sessions().collect();
        if self.reasons.is_empty()
            || self.reasons.len() > REASONS_PER_ITEM
            || sessions.len() != self.reasons.len() + self.other_sessions.len()
            || sessions.len() > AUTHORS_PER_ITEM
            || sessions.iter().any(|id| id.is_empty() || id.len() > 128)
        {
            return Err(INVALID.into());
        }
        self.reasons.iter().try_for_each(Proposal::validate)
    }
}
fn item(key: &str) -> Result<(Kind, &str)> {
    let (kind, name) = key.split_once('/').ok_or(INVALID)?;
    portable(name)?;
    let kind = match kind {
        "skills" => {
            check_skill_name(name)?;
            Kind::Skill
        }
        INSTRUCTIONS_DIR => {
            check_name(name.strip_suffix(".md").ok_or(INVALID)?)?;
            Kind::Instructions
        }
        "system" => {
            system::text_of(name)?;
            Kind::System
        }
        _ => return Err(INVALID.into()),
    };
    Ok((kind, name))
}

// Reject a second spelling even when the colliding component is a
// parent directory. Also reject a file used as a directory or vice versa.
#[derive(Default)]
struct Names(BTreeMap<String, (String, bool)>);
impl Names {
    fn check(&mut self, path: &str) -> Result<()> {
        if path.len() > MAX_PATH || path.split('/').count() > 32 {
            return Err(INVALID.into());
        }
        let mut prefix = String::new();
        for part in path.split('/') {
            portable(part)?;
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let dir = prefix.len() != path.len();
            let spelling = self.0.entry(prefix.to_uppercase()).or_insert_with(|| (prefix.clone(), dir));
            if spelling.0 != prefix || spelling.1 != dir {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(transparent)]
struct Content(BTreeMap<String, String>);

impl Content {
    fn checked(&self, key: &str) -> Result<usize> {
        let (kind, name) = item(key)?;
        if self.0.len() > MAX_FILES
            || (kind == Kind::Skill && !self.0.contains_key("SKILL.md"))
            || (kind != Kind::Skill && (self.0.len() != 1 || !self.0.contains_key("")))
        {
            return Err(INVALID.into());
        }
        let mut names = Names::default();
        let mut total = 0;
        for (path, text) in &self.0 {
            if kind == Kind::Skill {
                names.check(path)?;
            }
            let bytes = STANDARD.decode(text)?;
            total += bytes.len();
            if bytes.len() > MAX_FILE || total > MAX_ITEM {
                return Err(INVALID.into());
            }
            if path == "SKILL.md" || path.is_empty() {
                let text = std::str::from_utf8(&bytes)?;
                if kind == Kind::System {
                    system::check_override(name, text)?;
                }
            }
        }
        Ok(total)
    }

    /// What it does beyond its text. Only a skill's files can.
    fn runs(&self) -> Result<Runs> {
        if self.0.contains_key("") {
            return Ok(Runs::default());
        }
        let files = self.0.iter().map(|(path, text)| Ok((path.clone(), STANDARD.decode(text)?)));
        Ok(Runs::of(&files.collect::<Result<_>>()?))
    }
}

/// What replacing `old` with `new` brings that runs or is allowed without
/// asking. What the person has already, unchanged, is not in it.
fn brings(old: Option<&Content>, new: Option<&Content>) -> Result<Added> {
    let runs = |content: Option<&Content>| content.map_or(Ok(Runs::default()), Content::runs);
    Ok(runs(new)?.since(&runs(old)?))
}

/// Where the item at `key` runs. By its name as a file system that folds case
/// would take it: one spelled otherwise on disk is still kept here.
fn runs_on(places: &RunPlaces, key: &str) -> RunsOn {
    let (names, name) = match key.split_once('/') {
        Some(("skills", name)) => (&places.skills, name),
        Some((INSTRUCTIONS_DIR, name)) => (&places.instructions, name.strip_suffix(".md").unwrap_or(name)),
        _ => return RunsOn::Both,
    };
    let folded = || names.iter().find(|(n, _)| n.to_uppercase() == name.to_uppercase()).map(|(_, on)| on);
    names.get(name).or_else(folded).copied().unwrap_or_default()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    source: String,
    hashes: BTreeMap<String, String>,
    items: BTreeMap<String, Content>,
    // Absence due to an excluded item must never authorize a deletion.
    #[serde(default)]
    skipped: BTreeSet<String>,
}
impl Manifest {
    fn for_peer(mut self, environment_text: bool) -> Self {
        if !environment_text {
            self.hashes.remove(ENVIRONMENT_TEXT_KEY);
            self.items.remove(ENVIRONMENT_TEXT_KEY);
            self.skipped.remove(ENVIRONMENT_TEXT_KEY);
        }
        self
    }

    /// Only what runs in environments: this manifest holds neither the files
    /// nor the name of an item for This PC alone. The settings an environment
    /// is given do name it, with where it runs (`environments/seed.rs`). Nor is
    /// it one of the skipped, whose copies an environment keeps: it takes its
    /// own copy out, as of an item deleted here, and returns no deletion for it.
    fn for_environments(mut self, places: &RunPlaces) -> Self {
        let goes = |key: &String| runs_on(places, key).takes(RunPlace::Environments);
        self.hashes.retain(|key, _| goes(key));
        self.items.retain(|key, _| goes(key));
        self.skipped.retain(goes);
        self
    }

    fn from_items(source: String, items: BTreeMap<String, Content>) -> Self {
        let hashes = items.iter().map(|(k, c)| (k.clone(), hash(c))).collect();
        Self { source, hashes, items, skipped: Default::default() }
    }
    pub(crate) fn revision(&self) -> String {
        hash(&(&self.source, &self.hashes, &self.skipped))
    }
    /// The digest of what `key` is here, empty where it is not.
    fn digest_of(&self, key: &str) -> &str {
        self.hashes.get(key).map_or("", String::as_str)
    }
    fn other_spelling(&self, key: &str) -> Option<(&String, &String)> {
        if self.hashes.contains_key(key) {
            return None;
        }
        let folded = key.to_uppercase();
        self.hashes.iter().find(|(k, _)| k.to_uppercase() == folded)
    }

    fn excluded(&self, key: &str) -> bool {
        self.skipped.iter().any(|k| k.to_uppercase() == key.to_uppercase())
    }
    fn validate(&self) -> Result<()> {
        if !hex(&self.source, 64) || self.hashes.len() != self.items.len() || self.items.len() > MAX_ITEMS {
            return Err(INVALID.into());
        }
        let mut names = Names::default();
        let mut total = 0;
        let mut files = 0;
        for (key, value) in &self.items {
            names.check(key)?;
            total += value.checked(key)?;
            if self.hashes.get(key) != Some(&hash(value)) {
                return Err(INVALID.into());
            }
            files += value.0.len();
            if total > MAX_SOURCE || files > MAX_FILES {
                return Err(INVALID.into());
            }
        }
        if serde_json::to_vec(self)?.len() > MAX_WIRE - 256 * 1024 {
            return Err(INVALID.into());
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        Self::from_items("a".repeat(64), BTreeMap::new())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Operation {
    id: String,
    source: String,
    key: String,
    #[serde(default)]
    from: Option<String>,
    base: String,
    submitted: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proposal: Option<Proposal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attribution: Option<Attribution>,
}

impl Operation {
    fn sessions(&self) -> impl Iterator<Item = &str> {
        self.proposal.iter().map(|p| p.session.as_str()).chain(self.attribution.iter().flat_map(Attribution::sessions))
    }

    fn reverted(&self) -> bool {
        self.from.is_none() && self.base == self.submitted
    }

    fn original(&self) -> &str {
        self.from.as_deref().unwrap_or(&self.key)
    }
    fn validate(&self, bytes: Option<&Content>) -> Result<()> {
        self.validate_record(bytes.is_some())?;
        if self.submitted != digest(bytes) {
            return Err(INVALID.into());
        }
        if let Some(value) = bytes {
            value.checked(&self.key)?;
        }
        Ok(())
    }

    /// `validate`, but for the staged content itself.
    fn validate_record(&self, present: bool) -> Result<()> {
        if let Some(proposal) = &self.proposal {
            proposal.validate()?;
        }
        if let Some(attribution) = &self.attribution {
            if self.proposal.is_some() || self.from.is_some() {
                return Err(INVALID.into());
            }
            attribution.validate()?;
        }
        let kind = item(&self.key)?.0;
        if let Some(from) = &self.from {
            if item(from)?.0 != kind || kind == Kind::System || self.base.is_empty() || self.key == *from || !present {
                return Err(INVALID.into());
            }
        }
        if !hex(&self.id, 32) || !hex(&self.source, 64) || !(self.base.is_empty() || hex(&self.base, 64)) {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Return {
    op: Operation,
    bytes: Option<Content>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Ack {
    id: String,
    submitted: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Offer {
    manifest: Option<Manifest>,
    known: Vec<String>,
    decisions: Vec<Ack>,
    confirm: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Receipt {
    revision: String,
    edits: Vec<Return>,
    inventory: Option<Inventory>,
    outstanding: usize,
    skipped: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Inventory {
    token: String,
    replacement: bool,
    items: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportPage {
    first_seed: bool,
    edits: Vec<Return>,
}

pub(crate) fn snapshot(environment_text: bool) -> std::result::Result<Manifest, String> {
    let _guard = super::lock()?;
    let places = super::places_now()?;
    source(&Dirs::current())
        .map(|(_, manifest)| {
            let mut manifest = manifest.for_environments(&places).for_peer(environment_text);
            if !environment_text {
                manifest.skipped.insert(ENVIRONMENT_TEXT_KEY.into());
            }
            manifest
        })
        .map_err(|e| format!("Cannot verify the Library source. {e}"))
}

// Turn trackers and the pane manager hold their own locks. Coalesce
// save points without touching the Library or waiting under those locks.
#[cfg(target_os = "linux")]
static SCAN: std::sync::OnceLock<std::sync::mpsc::SyncSender<()>> = std::sync::OnceLock::new();
pub(crate) fn save_point() {
    #[cfg(target_os = "linux")]
    if let Some(tx) = SCAN.get() {
        let _ = tx.try_send(());
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn watch() {
    if crate::core_volume::root().is_none() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .name("library-guest".into())
        .spawn(move || loop {
            let _ = super::library_sync(None);
            if matches!(rx.recv_timeout(std::time::Duration::from_secs(60)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected)) {
                break;
            }
        })
        .is_ok()
    {
        let _ = SCAN.set(tx);
    }
}

/// Of the copies that are not there, those the next pass brings and those the
/// last one could not write.
pub(super) fn expect(overview: &mut super::Overview) {
    #[cfg(target_os = "linux")]
    guest::expect(overview);
    #[cfg(not(target_os = "linux"))]
    let _ = overview;
}

/// A pass has ended, or could not be made at all: an environment keeps what
/// it left undone.
pub(super) fn passed(seen: std::result::Result<&super::Overview, &String>) {
    #[cfg(target_os = "linux")]
    guest::passed(seen);
    #[cfg(not(target_os = "linux"))]
    let _ = seen;
}

pub(super) fn before_layout(dirs: &Dirs) -> std::result::Result<(), String> {
    #[cfg(target_os = "linux")]
    if crate::core_volume::root().is_some() {
        if guest::capture(dirs).is_err() {
            crate::log::warn("library", "Guest exchange paused. Local layout will check the inventory.");
        }
        return Ok(());
    }
    host::before_layout(dirs);
    Ok(())
}

/// Whether `name` in the Library is a previous version a write set aside: the
/// write is not finished, and what it replaces is not gone.
pub(super) fn set_aside(name: &str) -> bool {
    name.starts_with(".luna-") && name.ends_with(".old")
}

/// Why account layout has to wait for the Library (recovery.rs `unfinished`).
/// An environment's own copy is `guest::capture`'s to watch.
pub(super) fn unfinished(dirs: &Dirs) -> Option<String> {
    if crate::core_volume::root().is_some() {
        return None;
    }
    recovery::unfinished(dirs)
}
