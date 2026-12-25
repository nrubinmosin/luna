//! The same allowlisted settings document travels in a launch envelope
//! and in bounded live transfers. No settings values go in argv or errors.
use super::{
    facts::Facts,
    store::{Entry, Extra},
};
use crate::{
    ipc,
    settings::{self, CopyOnSelect, LibrarySettings, Settings},
};
use luna_window::dto::WaitingTexts;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Mutex;

pub(crate) const FRAME: u8 = 9;
pub(crate) const MAX: usize = 512 << 10;
/// Bytes of all that a start is given: each part has its own share.
const LONGEST: usize = exchange::MAX_WIRE + MAX + crate::library::HOOKS_SHARE;
pub(super) const VERSION: u16 = 4;
const PREVIOUS_ENVIRONMENT_VERSION: u16 = 5;
pub(super) const ENVIRONMENT_CORE: &str = "environment_seed_core";
const WAITING_TEXTS_CORE: &str = "waiting_texts_core";
const HOOKS_CORE: &str = "library_hooks_core";
/// What a core can take beyond the first v4 envelope, each kept with the hash of
/// the core that can.
const CAPABILITIES: [&str; 3] = [ENVIRONMENT_CORE, WAITING_TEXTS_CORE, HOOKS_CORE];
/// Which Luna put the core in (`build_mark`).
const BUILD: &str = "core_build";
/// All that is kept with an entry of the core in it.
pub(super) const OF_THE_CORE: [&str; 4] = [ENVIRONMENT_CORE, WAITING_TEXTS_CORE, HOOKS_CORE, BUILD];
const PART: u8 = 12;
const SLICE: usize = 64 * 1024;
use crate::library::exchange;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Failure {
    Refresh,
    Invalid,
    Unreadable,
    Busy,
    Apply,
    Stale,
    TooLarge,
    Library,
}

impl Failure {
    /// Only known reasons may survive the Docker CLI's error wrapper.
    pub(super) fn reported(error: &str) -> Option<Self> {
        [Self::Refresh, Self::Invalid, Self::Unreadable, Self::Busy, Self::Apply, Self::Stale, Self::TooLarge, Self::Library]
            .into_iter()
            .find(|f| error.trim_end().ends_with(f.message()))
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Refresh => "This guest needs an update before it can receive Luna settings.",
            Self::Invalid => "The guest settings envelope is incomplete or invalid.",
            Self::Unreadable => "This PC could not read Luna settings.",
            Self::Busy => "Guest settings are busy. Try again.",
            Self::Apply => "The guest could not write and verify Luna settings.",
            Self::Stale => "The settings revision has been superseded.",
            Self::Library => "The Library snapshot could not be verified. Check the source and guest files.",
            Self::TooLarge => "The Luna settings snapshot exceeds the transfer limit.",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Shared {
    agent_blocked_accounts: Vec<String>,
    max_helpers: u32,
    delegate_auto_compact_tokens: u32,
    copy_on_select: CopyOnSelect,
    /// Only for a core that takes it (`takes_waiting_texts`): an older one
    /// refuses the whole document over a member it does not know, its start
    /// included. So does any member added here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waiting_texts: Option<WaitingTexts>,
    library: LibrarySettings,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Skipped {
    accounts_root: bool,
    trusted_roots: usize,
    library_source: bool,
    library_folders: usize,
}

impl Shared {
    fn project(s: Settings, waiting_texts: bool) -> (Self, Skipped) {
        // The guest already resolves its own accounts and Library under
        // its private volume. There is no host project mount to map.
        let library = s.library;
        // What runs only on This PC keeps its reach here: an environment gets
        // neither the item (exchange.rs `Manifest::for_environments`) nor any
        // reach, so one too old to know `runsOn` lays none out. It is told
        // which those are all the same, for its own folder rules and copy.
        let shared = library.at(settings::RunPlace::Environments);
        let skipped = Skipped {
            accounts_root: s.accounts_root.is_some(),
            trusted_roots: s.codex_trusted_roots.len(),
            library_source: library.source.is_some(),
            library_folders: library.folders.len(),
        };
        (
            Self {
                agent_blocked_accounts: s.agent_blocked_accounts,
                max_helpers: s.max_helpers,
                delegate_auto_compact_tokens: s.delegate_auto_compact_tokens,
                copy_on_select: s.copy_on_select,
                waiting_texts: waiting_texts.then_some(s.waiting_texts),
                library: LibrarySettings {
                    instructions: shared.instructions,
                    no_instructions: shared.no_instructions,
                    skills: shared.skills,
                    audience: shared.audience,
                    runs_on: library.runs_on,
                    ..LibrarySettings::default()
                },
            },
            skipped,
        )
    }

    #[cfg(any(test, target_os = "linux"))]
    fn merge(self, local: &mut Settings) {
        local.agent_blocked_accounts = self.agent_blocked_accounts;
        local.max_helpers = self.max_helpers;
        local.delegate_auto_compact_tokens = self.delegate_auto_compact_tokens;
        local.copy_on_select = self.copy_on_select;
        // Left out by a Luna rolled back to one without them: its own again.
        local.waiting_texts = self.waiting_texts.unwrap_or_default();
        local.library.instructions = self.library.instructions;
        local.library.no_instructions = self.library.no_instructions;
        local.library.skills = self.library.skills;
        local.library.audience = self.library.audience;
        local.library.runs_on = self.library.runs_on;
        local.keep_awake = false;
    }
}

/// What a delivery takes from the environment: the settings and entries held
/// there that it drops or changes, and that This PC had not sent in the
/// delivery before (`sent`). Names alone, never a value.
#[cfg(any(test, target_os = "linux"))]
fn replaced(held: &Settings, now: &Settings, sent: &Settings) -> Vec<String> {
    let (now, sent) = (delivered(now), delivered(sent));
    delivered(held)
        .into_iter()
        .filter(|(name, value)| now.get(name) != Some(value) && sent.get(name) != Some(value))
        .map(|(name, _)| name)
        .collect()
}

/// Every value [`Shared::merge`] replaces, by the name a log line gives it:
/// the setting, and the entry of a map or a list.
#[cfg(any(test, target_os = "linux"))]
fn delivered(s: &Settings) -> std::collections::BTreeMap<String, String> {
    fn entries<'a, T: std::fmt::Debug + 'a>(
        out: &mut std::collections::BTreeMap<String, String>,
        setting: &str,
        entries: impl IntoIterator<Item = (&'a String, T)>,
    ) {
        // Quoted and cut: an entry written by hand may hold anything.
        out.extend(
            entries
                .into_iter()
                .map(|(name, value)| (format!("{setting} {:?}", name.chars().take(80).collect::<String>()), format!("{value:?}"))),
        );
    }
    let library = &s.library;
    let mut out = std::collections::BTreeMap::from([
        ("maxHelpers".to_owned(), s.max_helpers.to_string()),
        ("delegateAutoCompactTokens".to_owned(), s.delegate_auto_compact_tokens.to_string()),
        ("copyOnSelect".to_owned(), format!("{:?}", s.copy_on_select)),
        ("waitingTexts".to_owned(), format!("{:?}", s.waiting_texts)),
    ]);
    entries(&mut out, "agentBlockedAccounts", s.agent_blocked_accounts.iter().map(|a| (a, ())));
    entries(&mut out, "library.instructions", &library.instructions);
    entries(&mut out, "library.noInstructions", library.no_instructions.iter().map(|a| (a, ())));
    entries(&mut out, "library.skills", &library.skills);
    entries(&mut out, "library.audience.instructions", &library.audience.instructions);
    entries(&mut out, "library.audience.skills", &library.audience.skills);
    entries(&mut out, "library.runsOn.instructions", &library.runs_on.instructions);
    entries(&mut out, "library.runsOn.skills", &library.runs_on.skills);
    out
}

/// One line for the environment's log, however much was replaced.
#[cfg(any(test, target_os = "linux"))]
fn replaced_line(names: &[String]) -> String {
    const NAMED: usize = 20;
    let more = names.len().saturating_sub(NAMED);
    let more = if more == 0 { String::new() } else { format!(" and {more} more") };
    format!(
        "Shared settings from This PC replaced what was set in this environment: {}{more}. Change these on This PC.",
        names[..names.len().min(NAMED)].join(", ")
    )
}

/// What the window's "could not write and verify" stands for, for the log.
/// The error's own text may hold a path, so its kind and code stand in.
#[cfg(any(test, target_os = "linux"))]
fn failed_line(step: &str, error: &std::io::Error) -> String {
    let code = error.raw_os_error().map(|code| format!(", OS error {code}")).unwrap_or_default();
    format!("Settings from This PC could not be applied: {step} failed ({:?}{code})", error.kind())
}

/// Writes a delivery into the environment's settings and keeps a copy of it,
/// which the next one reads to tell an ordinary change on This PC from a
/// value set here.
#[cfg(any(test, target_os = "linux"))]
fn write_delivery(snapshot: &Snapshot, shared: Shared, dir: &std::path::Path, mut report: impl FnMut(&str)) -> Result<(), Failure> {
    let path = dir.join("guest-settings.json");
    // No copy before the first delivery: a value still at its default is
    // nobody's choice.
    let sent: Settings = crate::secret::read_private(&path, MAX as u64)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_slice::<Snapshot>(&raw).ok())
        .and_then(|last| serde_json::from_str(&last.payload).ok())
        .unwrap_or_default();
    let mut names = Vec::new();
    let change = |s: &mut Settings| {
        let held = s.clone();
        shared.merge(s);
        names = replaced(&held, s, &sent);
    };
    let mut failed = |step: &str, error: std::io::Error| {
        report(&failed_line(step, &error));
        Failure::Apply
    };
    settings::apply_guest_snapshot(&dir.join("settings.json"), change, private_copy).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::WouldBlock {
            Failure::Busy
        } else {
            failed(e.step, e.error)
        }
    })?;
    // Said as soon as the settings are written: a retry finds nothing left.
    if !names.is_empty() {
        report(&replaced_line(&names));
    }
    let bytes = snapshot.encode()?;
    let mut failed = |step: &str, error: std::io::Error| {
        report(&failed_line(step, &error));
        Failure::Apply
    };
    private_copy(&path, &bytes).map_err(|e| failed("writing the copy of the delivery", e))?;
    const VERIFY: &str = "verifying the copy of the delivery";
    if crate::secret::read_private(&path, MAX as u64).map_err(|e| failed(VERIFY, e))?.as_deref() != Some(&bytes) {
        return Err(failed(VERIFY, std::io::ErrorKind::InvalidData.into()));
    }
    Ok(())
}

#[cfg(any(test, target_os = "linux"))]
fn private_copy(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use crate::secret::{read_private, write_private_synced};
    if read_private(path, 2 << 20)?.as_deref() != Some(bytes) {
        write_private_synced(path, bytes)?;
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Revision {
    pub sequence: u64,
    pub hash: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Desired {
    settings: Revision,
    library: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Snapshot {
    version: u16,
    coordinator: String,
    desired: Desired,
    drain_epoch: Option<u64>,
    payload: String,
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Snapshot {
    pub fn revision(&self) -> &Revision {
        &self.desired.settings
    }

    #[cfg(test)]
    pub(super) fn from_settings(settings: Settings, current: &mut Option<Revision>) -> Result<(Self, Skipped), Failure> {
        Self::for_core(settings, true, current)
    }

    fn for_core(settings: Settings, waiting_texts: bool, current: &mut Option<Revision>) -> Result<(Self, Skipped), Failure> {
        let (shared, skipped) = Shared::project(settings, waiting_texts);
        let payload = serde_json::to_string(&shared).map_err(|_| Failure::Invalid)?;
        let hash = hash(payload.as_bytes());
        let sequence = current.as_ref().map_or(1, |r| r.sequence + u64::from(hash != r.hash));
        let settings = Revision { sequence, hash };
        *current = Some(settings.clone());
        let doc = Self {
            version: VERSION,
            coordinator: ipc::incarnation(),
            desired: Desired { settings, library: None },
            drain_epoch: None,
            payload,
        };
        // Leave room for launch and environment IDs on the same frame.
        if doc.encode()?.len() > MAX - 512 {
            return Err(Failure::TooLarge);
        }
        Ok((doc, skipped))
    }

    /// The settings as they are now, for a core that takes the waiting texts
    /// or one that does not.
    pub fn current(waiting_texts: bool) -> Result<(Self, Skipped), Failure> {
        // Allocate revisions in read order, including edits by the
        // window or another local writer. A failed read is never a reset.
        // The two documents differ, so each has a sequence of its own.
        static CURRENT: Mutex<[Option<Revision>; 2]> = Mutex::new([None, None]);
        let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        let s = settings::snapshot().map_err(|_| Failure::Unreadable)?;
        Self::for_core(s, waiting_texts, &mut current[usize::from(waiting_texts)])
    }

    pub fn encode(&self) -> Result<Vec<u8>, Failure> {
        serde_json::to_vec(self).map_err(|_| Failure::Invalid)
    }

    #[cfg(any(test, target_os = "linux"))]
    fn validate(&self) -> Result<Shared, Failure> {
        if self.version != VERSION
            || self.desired.library.as_deref().is_some_and(|s| !super::hex(s, 64))
            || self.drain_epoch.is_some_and(|e| e < 3 || e & 1 == 0)
        {
            return Err(Failure::Refresh);
        }
        if !super::hex(&self.coordinator, 32) || self.revision().sequence == 0 || self.revision().hash != hash(self.payload.as_bytes()) {
            return Err(Failure::Invalid);
        }
        let shared: Shared = serde_json::from_str(&self.payload).map_err(|_| Failure::Invalid)?;
        if shared.library.source.is_some() || !shared.library.folders.is_empty() {
            return Err(Failure::Invalid);
        }
        Ok(shared)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Envelope {
    start_id: String,
    environment: String,
    snapshot: Snapshot,
    library: Option<exchange::Manifest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    facts: Option<Facts>,
    /// The Library's hooks ticked for it, for a core that takes them. None too
    /// where they could not be read: it goes on with those it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hooks: Option<crate::library::HookList>,
}

impl Envelope {
    pub(super) fn frame(entry: &Entry, root: &std::path::Path) -> Result<(String, Vec<u8>), Failure> {
        let current = environment_seed(entry);
        let id = &entry.record.id;
        let facts = current.then(|| {
            let folders = super::store::Store::host_read_folders(root, id);
            Facts::new(id.clone(), entry.record.name.clone(), folders)
        });
        let (mut snapshot, _) = Snapshot::current(takes_waiting_texts(entry))?;
        let epoch = crate::power::epoch();
        snapshot.drain_epoch = (epoch & 1 == 1).then_some(epoch);
        // A paused inventory carries no revision. Never publish an empty
        // replacement in its place or deny unrelated sessions a start.
        let library = exchange::snapshot(current).inspect_err(|why| crate::log::warn("library", why)).ok();
        snapshot.desired.library = library.as_ref().map(exchange::Manifest::revision);
        let start_id = crate::secret::random_hex(16);
        let hooks = takes_hooks(entry).then(|| crate::library::hooks_for_start(id.as_str())).flatten();
        let seed = Self { start_id: start_id.clone(), environment: id.as_str().into(), snapshot, library, facts, hooks };
        Ok((start_id, seed.encode()?))
    }

    fn encode(&self) -> Result<Vec<u8>, Failure> {
        let bytes = serde_json::to_vec(self).map_err(|_| Failure::Invalid)?;
        if bytes.len() > LONGEST {
            return Err(Failure::TooLarge);
        }
        let mut frames = Vec::new();
        for (index, part) in bytes.chunks(SLICE).enumerate() {
            frames.extend_from_slice(&(part.len() as u32).to_le_bytes());
            frames.push(if index * SLICE + part.len() == bytes.len() { FRAME } else { PART });
            frames.extend_from_slice(part);
        }
        Ok(frames)
    }
}

pub(super) fn supported(version: u16) -> bool {
    matches!(version, VERSION | PREVIOUS_ENVIRONMENT_VERSION)
}

pub(super) fn environment_seed(entry: &Entry) -> bool {
    entry.seed_version == PREVIOUS_ENVIRONMENT_VERSION || entry.seed_version == VERSION && core_can(entry, ENVIRONMENT_CORE)
}

pub(super) fn takes_waiting_texts(entry: &Entry) -> bool {
    core_can(entry, WAITING_TEXTS_CORE)
}

pub(super) fn takes_hooks(entry: &Entry) -> bool {
    core_can(entry, HOOKS_CORE)
}

fn core_can(entry: &Entry, capability: &str) -> bool {
    entry.extra.get(capability).and_then(serde_json::Value::as_str) == Some(entry.core_hash.as_str())
}

/// What the core of this build can take, for the entry it is installed in.
pub(super) fn capabilities(core_hash: &str) -> Extra {
    // Older hosts preserve extra registry fields. Tying the capability to
    // the executable prevents an older host's Refresh from carrying it to
    // a core that only accepts the original v4 envelope.
    let mut kept: Extra = CAPABILITIES.map(|capability| (capability.to_owned(), core_hash.into())).into();
    kept.insert(BUILD.into(), build_mark(core_hash).into());
    kept
}

/// This build's core as an entry names it, with the hash for the reason above.
fn build_mark(core_hash: &str) -> String {
    format!("{core_hash} {} {}", env!("CARGO_PKG_VERSION"), env!("LUNA_CORE_FP"))
}

/// Whether the core in it is this build's, as far as the entry tells: a
/// stopped environment has no core to ask. One that says nothing was put in
/// by a Luna from before the mark, so by another build.
pub(super) fn has_this_builds_core(entry: &Entry) -> bool {
    entry.extra.get(BUILD).and_then(serde_json::Value::as_str) == Some(build_mark(&entry.core_hash).as_str())
}

/// Of a core another build may have installed: the seed alone.
pub(super) fn record_environment_seed(entry: &mut Entry) {
    entry.seed_version = VERSION;
    entry.extra.insert(ENVIRONMENT_CORE.into(), entry.core_hash.as_str().into());
}

#[cfg(any(test, target_os = "linux"))]
#[derive(Default)]
struct Applied {
    connection: u64,
    coordinator: String,
    revision: Option<Revision>,
}

#[cfg(any(test, target_os = "linux"))]
impl Applied {
    fn apply(
        &mut self,
        snapshot: &Snapshot,
        connection: u64,
        save: impl FnOnce(Shared) -> Result<(), Failure>,
    ) -> Result<Revision, Failure> {
        let revision = snapshot.revision();
        if connection < self.connection
            || (self.coordinator == snapshot.coordinator
                && self
                    .revision
                    .as_ref()
                    .is_some_and(|r| r.sequence > revision.sequence || r.sequence == revision.sequence && r != revision))
        {
            return Err(Failure::Stale);
        }
        let shared = snapshot.validate()?;
        self.connection = connection;
        self.coordinator.clone_from(&snapshot.coordinator);
        // Even a busy writer supersedes older revisions on this stream.
        self.revision = Some(revision.clone());
        save(shared)?;
        Ok(revision.clone())
    }
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct Guest {
    applied: Applied,
}

#[cfg(target_os = "linux")]
static GUEST: std::sync::LazyLock<Mutex<Guest>> = std::sync::LazyLock::new(Default::default);

#[cfg(target_os = "linux")]
impl Guest {
    fn install(&mut self, snapshot: &Snapshot, connection: u64, dir: &std::path::Path) -> Result<Revision, Failure> {
        self.applied
            .apply(snapshot, connection, |shared| write_delivery(snapshot, shared, dir, |line| crate::log::warn("environment", line)))
    }
}

#[cfg(target_os = "linux")]
fn apply(snapshot: &Snapshot, connection: u64) -> Result<Revision, Failure> {
    let _admission = super::update::guest_command().map_err(|_| Failure::Busy)?;
    crate::core_volume::root().ok_or(Failure::Invalid)?;
    GUEST.try_lock().map_err(|_| Failure::Busy)?.install(snapshot, connection, &crate::paths::data_dir())
}

#[cfg(target_os = "linux")]
pub(super) fn live(bytes: &[u8], coordinator: &str, connection: u64) -> Result<Revision, Failure> {
    let snapshot: Snapshot = serde_json::from_slice(bytes).map_err(|_| Failure::Invalid)?;
    if snapshot.coordinator != coordinator {
        return Err(Failure::Invalid);
    }
    apply(&snapshot, connection)
}

#[cfg(any(test, target_os = "linux"))]
impl Envelope {
    fn check(&self, id: &str, environment: &str) -> Result<(), Failure> {
        if self.snapshot.desired.library != self.library.as_ref().map(exchange::Manifest::revision) {
            return Err(Failure::Library);
        }
        if !super::hex(id, 32)
            || self.start_id != id
            || self.environment != environment
            || self.facts.as_ref().is_some_and(|facts| !facts.valid(environment))
        {
            return Err(Failure::Invalid);
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod launch {
    use super::*;
    use std::{
        io,
        os::{
            fd::{AsFd, OwnedFd},
            unix::net::UnixStream,
        },
        process::{Command, Stdio},
        time::Duration,
    };

    const ACK: u8 = 10;
    const WAIT: Duration = Duration::from_secs(16);
    /// Within that, from the seed's last byte: past it the hooks wait for
    /// nothing any more, and what is left of them comes with a later message.
    const HOOKS: Duration = Duration::from_secs(10);
    const _: () = assert!(HOOKS.as_secs() + 5 <= WAIT.as_secs());
    const COMMIT: u8 = 11;

    // The relay must actually have received and validated the receipt.
    // A buffered write alone could let a timed-out launch run helpers.
    fn committed(pipe: &mut UnixStream) -> io::Result<()> {
        use io::Read;
        let mut byte = [0];
        pipe.read_exact(&mut byte)?;
        if byte != [COMMIT] {
            return Err(failure(Failure::Invalid));
        }
        Ok(())
    }

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Receipt {
        start: String,
        result: Result<Started, Failure>,
    }

    #[derive(Serialize, Deserialize)]
    enum Started {
        Applied(Revision),
        Contended,
    }

    fn failure(why: Failure) -> io::Error {
        io::Error::other(why.message())
    }

    fn read(input: &mut impl io::Read) -> Result<Envelope, Failure> {
        let mut body = Vec::new();
        loop {
            let (kind, part) = ipc::read_frame_within(input, SLICE).map_err(|_| Failure::Invalid)?;
            if body.len() + part.len() > LONGEST {
                return Err(Failure::TooLarge);
            }
            body.extend_from_slice(&part);
            if kind == FRAME {
                break;
            }
            if kind != PART || part.len() != SLICE {
                return Err(Failure::Refresh);
            }
        }
        serde_json::from_slice(&body).map_err(|_| Failure::Refresh)
    }

    pub(crate) fn incoming() -> io::Result<Envelope> {
        let start = std::env::args_os().nth(2).and_then(|v| v.into_string().ok()).ok_or_else(|| failure(Failure::Invalid))?;
        let guest = std::env::var(crate::environments::GUEST_ENV).map_err(|_| failure(Failure::Invalid))?;
        if std::env::var_os(crate::environments::GUEST_VOLUME).is_none() {
            return Err(failure(Failure::Invalid));
        }
        // Never buffer past the envelope: the relay pump owns the next frame.
        let mut input = std::fs::File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let seed = read(&mut input).map_err(failure)?;
        seed.check(&start, &guest).map_err(failure)?;
        Ok(seed)
    }

    pub(crate) fn spawn(cmd: &mut Command, seed: Envelope) -> io::Result<std::process::Child> {
        let (mut parent, child) = UnixStream::pair()?;
        parent.set_write_timeout(Some(WAIT))?;
        parent.set_read_timeout(Some(WAIT))?;
        let process = cmd.arg("--guest-start").arg(&seed.start_id).stdin(Stdio::from(OwnedFd::from(child))).spawn()?;
        // Close the relay's duplicate too, so early child exit gives EOF.
        cmd.stdin(Stdio::null());
        io::Write::write_all(&mut parent, &seed.encode().map_err(failure)?)?;
        let unconfirmed = || io::Error::other("Guest start outcome could not be confirmed.");
        let (kind, bytes) = ipc::read_frame_within(&mut parent, 1024).map_err(|_| unconfirmed())?;
        let receipt: Receipt = serde_json::from_slice(&bytes).map_err(|_| unconfirmed())?;
        if kind != ACK || receipt.start != seed.start_id {
            return Err(unconfirmed());
        }
        match receipt.result.map_err(failure)? {
            Started::Applied(revision) if &revision != seed.snapshot.revision() => return Err(unconfirmed()),
            Started::Applied(_) => {
                use io::Write;
                parent.write_all(&[COMMIT])?;
            }
            Started::Contended => {}
        }
        Ok(process)
    }

    /// The singleton winner must finish this exchange before automatic
    /// services run. Neither a stale disk file nor discovery can supply it.
    pub(crate) fn before_restore(winner: bool, retired: &mut Option<crate::background::Retired>) -> io::Result<()> {
        let id = std::env::args().skip_while(|a| a != "--guest-start").nth(1).ok_or_else(|| failure(Failure::Refresh))?;
        let guest = ipc::GuestIdentity::of_this_process().ok_or_else(|| failure(Failure::Invalid))?;
        let mut pipe = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
        pipe.set_read_timeout(Some(WAIT))?;
        pipe.set_write_timeout(Some(WAIT))?;
        let result = read(&mut pipe).and_then(|seed| {
            let hooks_until = std::time::Instant::now() + HOOKS;
            seed.check(&id, &guest.environment_id)?;
            if winner {
                seed.snapshot.validate()?;
                *retired = Some(crate::background::retire_guest());
                exchange::seed(seed.library, seed.facts.is_some()).map_err(|why| {
                    crate::log::warn("library", &why.to_string());
                    Failure::Library
                })?;
                let revision = apply(&seed.snapshot, 0)?;
                if let Some(facts) = seed.facts {
                    // A cache write failure does not hold up the verified launch.
                    super::super::facts::receive(facts, &guest.environment_id, 0, &ipc::core_dir());
                }
                if let Some(hooks) = seed.hooks {
                    crate::library::hooks_seeded(hooks, hooks_until);
                }
                if seed.snapshot.drain_epoch.is_some() {
                    crate::power::seed_drain();
                }
                Ok(Started::Applied(revision))
            } else {
                Ok(Started::Contended)
            }
        });
        let receipt = Receipt { start: id, result };
        ipc::send(&mut pipe, ACK, &receipt)?;
        match receipt.result.map_err(failure)? {
            Started::Applied(_) => {
                committed(&mut pipe)?;
                // A failed or timed-out start must not erase a previous Quit.
                match std::fs::remove_file(ipc::core_dir().join("quit")) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                    Err(e) => {
                        crate::log::warn("environment", &failed_line("clearing the previous Quit", &e));
                        Err(failure(Failure::Apply))
                    }
                }
            }
            Started::Contended => Ok(()),
        }
    }

    #[test]
    fn late_ack_cannot_authorize_restore_after_relay_timeout() {
        use io::Write;
        for byte in [None, Some(0), Some(COMMIT)] {
            let (mut relay, mut guest) = UnixStream::pair().unwrap();
            ipc::send(&mut guest, ACK, &"complete").unwrap();
            if let Some(b) = byte {
                relay.write_all(&[b]).unwrap();
            }
            drop(relay);
            assert_eq!(committed(&mut guest).is_ok(), byte == Some(COMMIT));
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) use launch::{before_restore, incoming, spawn};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::{open_private, read_private, write_private_synced};

    fn saved_at(path: &std::path::Path) -> Result<Settings, String> {
        let raw = read_private(path, 2 << 20).map_err(|e| e.to_string())?.ok_or("no file")?;
        serde_json::from_slice(&raw).map_err(|e| e.to_string())
    }

    #[test]
    fn a_rolled_back_host_can_start_with_v4_and_cannot_transfer_seed_capability_to_another_core() {
        #[derive(Serialize, Deserialize)]
        struct LegacyReceipt {
            seed_version: u16,
            core_hash: String,
            #[serde(flatten)]
            extra: Extra,
        }

        let mut entry = super::super::driver::test_creation_entry("work");
        assert!(!environment_seed(&entry));
        record_environment_seed(&mut entry);
        assert!(environment_seed(&entry));
        let mut legacy: LegacyReceipt = serde_json::from_value(serde_json::to_value(&entry).unwrap()).unwrap();
        assert_eq!(legacy.seed_version, 4, "the older driver accepts only v4");
        let read = |legacy: &LegacyReceipt| serde_json::from_value::<Entry>(serde_json::to_value(legacy).unwrap()).unwrap();
        assert!(environment_seed(&read(&legacy)), "the older host preserves the capability");
        legacy.core_hash = "a".repeat(64);
        assert!(!environment_seed(&read(&legacy)), "a rollback Refresh installs a different core");

        entry.extra.remove(ENVIRONMENT_CORE);
        entry.seed_version = PREVIOUS_ENVIRONMENT_VERSION;
        assert!(supported(entry.seed_version) && environment_seed(&entry));
        record_environment_seed(&mut entry);
        assert_eq!(entry.seed_version, 4);
    }

    #[test]
    fn only_a_complete_matching_envelope_can_be_applied() {
        let (snapshot, _) = Snapshot::from_settings(Settings::default(), &mut None).unwrap();
        let id = "b".repeat(32);
        let mut envelope = Envelope {
            environment: "a".repeat(32),
            start_id: id.clone(),
            snapshot,
            library: Some(exchange::Manifest::empty()),
            facts: None,
            hooks: None,
        };
        let older = serde_json::to_value(&envelope).unwrap();
        assert!(older.get("hooks").is_none(), "an older core refuses an envelope with a member it does not know");
        let newer = Envelope { hooks: Some(Default::default()), ..serde_json::from_value(older).unwrap() };
        assert!(serde_json::to_value(&newer).unwrap().get("hooks").is_some_and(|hooks| *hooks == serde_json::json!([])));
        assert_eq!(envelope.check(&id, &envelope.environment), Err(Failure::Library));
        envelope.snapshot.desired.library = envelope.library.as_ref().map(exchange::Manifest::revision);
        assert_eq!(envelope.check(&id, &envelope.environment), Ok(()));
        assert_eq!(envelope.check(&id, &id), Err(Failure::Invalid));
        assert_eq!(envelope.check("other", &envelope.environment), Err(Failure::Invalid));
        let frame = ipc::encode(FRAME, &envelope).unwrap();
        assert!(ipc::read_frame_within(&mut &frame[..frame.len() - 1], MAX).is_err());
        let mut state = Applied::default();
        envelope.library = None;
        assert_eq!(envelope.check(&id, &envelope.environment), Err(Failure::Library));
        envelope.snapshot.desired.library = None;
        assert!(envelope.check(&id, &envelope.environment).is_ok());
        envelope.snapshot.version += 1;
        assert_eq!(state.apply(&envelope.snapshot, 0, |_| panic!()), Err(Failure::Refresh));
        envelope.snapshot.version = VERSION;
        envelope.snapshot.drain_epoch = Some(1);
        assert!(matches!(envelope.snapshot.validate(), Err(Failure::Refresh)));
        envelope.snapshot.drain_epoch = Some(2);
        assert!(matches!(envelope.snapshot.validate(), Err(Failure::Refresh)));
        envelope.snapshot.drain_epoch = Some(3);
        assert!(envelope.snapshot.validate().is_ok());
        envelope.snapshot.drain_epoch = None;
        envelope.snapshot.payload.push('x');
        assert_eq!(state.apply(&envelope.snapshot, 0, |_| panic!()), Err(Failure::Invalid));
    }

    #[test]
    fn parent_settings_do_not_change_the_delivered_revision() {
        let mut settings = Settings::default();
        let mut current = None;
        let (before, _) = Snapshot::from_settings(settings.clone(), &mut current).unwrap();
        settings.settings_parents.claude = Some("native-parent".into());
        settings.settings_sync_on_start = true;
        let (after, _) = Snapshot::from_settings(settings, &mut current).unwrap();
        assert_eq!(before.revision(), after.revision());
        let mut guest = Settings::default();
        guest.settings_parents.codex = Some("guest-parent".into());
        guest.settings_sync_on_start = true;
        after.validate().unwrap().merge(&mut guest);
        assert!(guest.settings_sync_on_start);
        assert_eq!(guest.settings_parents.codex.as_deref(), Some("guest-parent"));
        assert!(guest.settings_parents.claude.is_none());
    }

    /// An environment is told where every entry runs, for its own folder
    /// rules, and given no reach of one that runs only on This PC: a core
    /// that does not know `runsOn` has nothing to lay out.
    #[test]
    fn an_environment_gets_the_places_and_no_reach_of_what_runs_only_on_this_pc() {
        use crate::settings::{LibraryFolder, RunPlace, RunPlaces, RunsOn};
        let all = || vec!["all".to_owned()];
        let mut host = Settings::default();
        host.library.instructions = [("pc".to_owned(), all()), ("bench".to_owned(), all())].into();
        host.library.skills = [("deploy".to_owned(), all()), ("notes".to_owned(), all())].into();
        host.library.runs_on = RunPlaces {
            instructions: [("pc".to_owned(), RunsOn::ThisPc), ("bench".to_owned(), RunsOn::Environments)].into(),
            skills: [("deploy".to_owned(), RunsOn::ThisPc)].into(),
        };
        let places = host.library.runs_on.clone();
        let mut seq = None;
        let (doc, _) = Snapshot::from_settings(host.clone(), &mut seq).unwrap();
        let old: serde_json::Value = serde_json::from_str(&doc.payload).unwrap();
        assert_eq!(old["library"]["instructions"], serde_json::json!({"bench":["all"]}));
        assert_eq!(old["library"]["skills"], serde_json::json!({"notes":["all"]}));
        let mut guest = Settings::default();
        let skills = [("deploy".to_owned(), all())].into();
        guest.library.folders = vec![LibraryFolder { path: "/home/agent/projects/a".into(), skills, ..Default::default() }];
        doc.validate().unwrap().merge(&mut guest);
        assert_eq!(guest.library.runs_on, places);
        assert!(guest.library.folders[0].skills.contains_key("deploy"), "its own rule is kept");
        assert!(guest.library.at(RunPlace::Environments).folders[0].skills.is_empty(), "and does nothing while the skill runs elsewhere");
        // Nor of what one for environments only takes from one for both: such
        // a core would pick between the two by name.
        host.library.instructions.insert("a-shared".to_owned(), vec!["all".to_owned(), "codex".to_owned()]);
        let (split, _) = Snapshot::from_settings(host.clone(), &mut seq).unwrap();
        let old: serde_json::Value = serde_json::from_str(&split.payload).unwrap();
        assert_eq!(old["library"]["instructions"], serde_json::json!({"a-shared":["codex"],"bench":["all"]}));
        host.library.runs_on = RunPlaces::default();
        let (both, _) = Snapshot::from_settings(host, &mut seq).unwrap();
        assert_ne!(both.revision(), doc.revision());
        both.validate().unwrap().merge(&mut guest);
        assert!(guest.library.runs_on.is_empty() && guest.library.skills.contains_key("deploy"));
    }

    #[test]
    fn verified_settings_preserve_local_paths_and_skip_host_power_and_trust() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let mut host = Settings {
            accounts_root: Some("C:/private".into()),
            max_helpers: 7,
            keep_awake: true,
            codex_trusted_roots: vec!["C:/private/project".into()],
            ..Settings::default()
        };
        host.library.source = Some("C:/private/library".into());
        let (doc, skipped) = Snapshot::from_settings(host, &mut None).unwrap();
        assert!(skipped.library_source && skipped.accounts_root && skipped.trusted_roots == 1);
        assert!(!doc.payload.contains("private"));
        let local = Settings {
            accounts_root: Some("/guest/accounts".into()),
            codex_trusted_roots: vec!["/guest/project".into()],
            ..Settings::default()
        };
        write_private_synced(&path, &serde_json::to_vec(&local).unwrap()).unwrap();
        settings::apply_guest_snapshot(&path, |s| doc.validate().unwrap().merge(s), write_private_synced).unwrap();
        let saved = saved_at(&path).unwrap();
        assert_eq!(saved.accounts_root, local.accounts_root);
        assert_eq!(saved.codex_trusted_roots, local.codex_trusted_roots);
        assert_eq!(saved.max_helpers, 7);
        assert!(!saved.keep_awake && !saved.settings_sync_on_start);
    }

    #[test]
    fn new_guest_trusts_projects_and_an_explicit_empty_list_survives_refresh() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let host = Settings { codex_trusted_roots: vec!["/host/repo".into()], ..Settings::default() };
        let (doc, _) = Snapshot::from_settings(host, &mut None).unwrap();
        let apply = || settings::apply_guest_snapshot(&path, |s| doc.validate().unwrap().merge(s), write_private_synced).unwrap();
        apply();
        let mut local = saved_at(&path).unwrap();
        assert_eq!(local.codex_trusted_roots, [crate::environments::PROJECTS]);
        assert!(Settings::default().codex_trusted_roots.is_empty());
        local.codex_trusted_roots.clear();
        write_private_synced(&path, &serde_json::to_vec(&local).unwrap()).unwrap();
        apply();
        assert!(saved_at(&path).unwrap().codex_trusted_roots.is_empty());
    }

    #[test]
    fn a_delivery_names_what_it_replaces_of_the_environments_own_and_no_value() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let path = dir.join("settings.json");
        let reach = |r: &str| vec![r.to_owned()];
        let mut seq = None;
        let mut deliver = |host: &Settings| {
            let (doc, _) = Snapshot::from_settings(host.clone(), &mut seq).unwrap();
            let mut lines = Vec::new();
            write_delivery(&doc, doc.validate().unwrap(), dir, |line| lines.push(line.to_owned())).unwrap();
            lines
        };
        let edit = |change: &dyn Fn(&mut Settings)| {
            let mut local = saved_at(&path).unwrap();
            change(&mut local);
            write_private_synced(&path, &serde_json::to_vec(&local).unwrap()).unwrap();
        };
        let mut host = Settings::default();
        host.library.skills = [("deploy".to_owned(), reach("all")), ("notes".to_owned(), reach("claude"))].into();
        host.agent_blocked_accounts = vec!["codex/spare".into()];
        assert!(deliver(&host).is_empty(), "a new environment held nothing of its own");

        // Changed, dropped and added on This PC.
        host.library.skills.insert("deploy".into(), reach("codex"));
        host.library.skills.remove("notes");
        host.agent_blocked_accounts.clear();
        host.max_helpers = 5;
        assert!(deliver(&host).is_empty());

        edit(&|local| {
            local.library.skills.insert("deploy".into(), reach("claude/private"));
            local.library.skills.insert("local-only".into(), reach("all"));
            local.max_helpers = 9;
        });
        let lines = deliver(&host);
        assert_eq!(
            lines,
            [replaced_line(&["library.skills \"deploy\"".into(), "library.skills \"local-only\"".into(), "maxHelpers".into()])]
        );
        assert!(!lines[0].contains("private"), "no value is named");
        assert!(deliver(&host).is_empty(), "said once");

        // What was written here to match what This PC now sends is kept.
        host.library.skills.insert("review".into(), reach("all"));
        edit(&|local| _ = local.library.skills.insert("review".into(), reach("all")));
        assert!(deliver(&host).is_empty());
    }

    /// `Shared` as v0.31.0 has it: over a member it does not know it refuses the
    /// whole document, and with it a start.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    #[allow(dead_code)]
    struct SharedBefore {
        agent_blocked_accounts: Vec<String>,
        max_helpers: u32,
        delegate_auto_compact_tokens: u32,
        copy_on_select: CopyOnSelect,
        library: LibrarySettings,
    }

    #[test]
    fn the_waiting_texts_go_only_to_a_core_that_takes_them() {
        let mut host = Settings { max_helpers: 7, ..Settings::default() };
        host.waiting_texts = WaitingTexts { on: false, texts: vec!["NEEDS INPUT".into()] };
        let payload = |takes: bool| Snapshot::for_core(host.clone(), takes, &mut None).unwrap().0.payload;
        let before: SharedBefore = serde_json::from_str(&payload(false)).expect("an older core takes the rest");
        assert_eq!(before.max_helpers, 7);
        assert!(serde_json::from_str::<SharedBefore>(&payload(true)).is_err(), "why it is not sent the texts");

        let mut local = Settings::default();
        serde_json::from_str::<Shared>(&payload(true)).unwrap().merge(&mut local);
        assert_eq!(local.waiting_texts, host.waiting_texts);
        serde_json::from_str::<Shared>(&payload(false)).unwrap().merge(&mut local);
        assert_eq!(local.waiting_texts, WaitingTexts::default(), "from a Luna rolled back");

        // Known by what installed the core, and of no other core.
        let mut entry = super::super::driver::test_creation_entry("work");
        entry.extra.clear();
        record_environment_seed(&mut entry);
        assert!(!takes_waiting_texts(&entry) && !takes_hooks(&entry), "installed before the texts were");
        assert!(!has_this_builds_core(&entry), "an earlier Luna put it in");
        entry.extra.extend(capabilities(&entry.core_hash));
        assert!(environment_seed(&entry) && takes_waiting_texts(&entry) && takes_hooks(&entry));
        assert!(has_this_builds_core(&entry));
        let ours = entry.extra.insert(BUILD.into(), format!("{} 0.1.0 0123456789abcdef", entry.core_hash).into()).unwrap();
        assert!(!has_this_builds_core(&entry), "another build that keeps the mark put it in");
        entry.extra.insert(BUILD.into(), ours);
        entry.core_hash = "a".repeat(64);
        assert!(!takes_waiting_texts(&entry) && !takes_hooks(&entry), "an older host put another core in");
        assert!(!has_this_builds_core(&entry), "an older host keeps the mark and changes the core");
    }

    #[test]
    fn the_line_for_much_replaced_stays_short() {
        let names: Vec<String> = (0..23).map(|n| format!("library.skills \"{n}\"")).collect();
        let line = replaced_line(&names);
        assert!(line.contains("\"19\" and 3 more.") && !line.contains("\"20\""));
    }

    #[test]
    fn a_failed_delivery_says_its_step_and_kind_and_no_path() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let (doc, _) = Snapshot::from_settings(Settings::default(), &mut None).unwrap();
        let deliver = || {
            let mut lines = Vec::new();
            let result = write_delivery(&doc, doc.validate().unwrap(), dir, |line| lines.push(line.to_owned()));
            (result, lines)
        };

        write_private_synced(&dir.join("settings.json"), b"{").unwrap();
        let (result, lines) = deliver();
        assert!(matches!(result, Err(Failure::Apply)));
        assert_eq!(lines, ["Settings from This PC could not be applied: parsing the settings failed (InvalidData)"]);

        // Being busy is a retry, not a failure to explain.
        std::fs::remove_file(dir.join("settings.json")).unwrap();
        let lock = open_private(&dir.join("settings.json.lock")).unwrap();
        lock.lock().unwrap();
        let (result, lines) = deliver();
        assert!(matches!(result, Err(Failure::Busy)) && lines.is_empty(), "{lines:?}");
        drop(lock);

        // The settings are written, and their copy cannot be.
        std::fs::create_dir(dir.join("guest-settings.json")).unwrap();
        let (result, lines) = deliver();
        assert!(matches!(result, Err(Failure::Apply)));
        let [line] = &lines[..] else { panic!("{lines:?}") };
        assert!(line.contains("writing the copy of the delivery failed ("), "{line}");
        assert!(!line.contains("guest-settings") && !line.contains(&*dir.to_string_lossy()), "{line}");
    }

    #[test]
    fn a_failed_step_keeps_the_errors_kind_and_code_and_drops_its_text() {
        let full = settings::apply_guest_snapshot(
            &tempfile::tempdir().unwrap().path().join("settings.json"),
            |_| {},
            |_, _| Err(std::io::ErrorKind::StorageFull.into()),
        )
        .unwrap_err();
        assert_eq!(
            failed_line(full.step, &full.error),
            "Settings from This PC could not be applied: writing the settings failed (StorageFull)"
        );
        assert!(failed_line("writing", &std::io::Error::from_raw_os_error(5)).ends_with(", OS error 5)"));
        assert!(!failed_line("writing", &std::io::Error::other("/home/someone/file")).contains("someone"));
    }

    #[test]
    fn busy_partial_or_failed_writes_never_verify() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let lock = open_private(&path.with_extension("json.lock")).unwrap();
        lock.lock().unwrap();
        assert_eq!(
            settings::apply_guest_snapshot(&path, |_| panic!(), write_private_synced).unwrap_err().error.kind(),
            std::io::ErrorKind::WouldBlock
        );
        drop(lock);
        assert!(settings::apply_guest_snapshot(&path, |_| {}, |_, _| Err(std::io::Error::other("full"))).is_err());
        assert!(settings::apply_guest_snapshot(&path, |_| {}, |p, bytes| write_private_synced(p, &bytes[..bytes.len() / 2])).is_err());
        assert!(saved_at(&path).is_err());
        assert!(settings::apply_guest_snapshot(&path, |_| panic!(), write_private_synced).is_err());
    }

    #[test]
    fn superseded_and_reconnected_writers_cannot_undo_a_later_revision() {
        let mut state = Applied::default();
        let mut seq = None;
        let (old, _) = Snapshot::from_settings(Settings::default(), &mut seq).unwrap();
        let (new, _) = Snapshot::from_settings(Settings { max_helpers: 987, ..Settings::default() }, &mut seq).unwrap();
        assert!(state.apply(&old, 0, |_| Ok(())).is_ok());
        assert_eq!(state.apply(&new, 1, |_| Err(Failure::Busy)), Err(Failure::Busy));
        assert_eq!(state.apply(&old, 1, |_| panic!()), Err(Failure::Stale));
        assert_eq!(state.apply(&new, 1, |_| Ok(())), Ok(new.revision().clone()));
        let mut next = old.clone();
        next.coordinator = "e".repeat(32);
        assert!(state.apply(&next, 2, |_| Ok(())).is_ok());
        assert_eq!(state.apply(&new, 1, |_| panic!()), Err(Failure::Stale));
    }
}
