//! The same allowlisted settings document travels in a launch envelope
//! and in bounded live transfers. No settings values go in argv or errors.
use super::EnvironmentId;
#[cfg(target_os = "linux")]
use crate::account_settings::templates::{
    guest::{Blocked, Writer},
    Report,
};
use crate::account_settings::templates::{Skips, Templates};
use crate::{
    ipc,
    settings::{self, CopyOnSelect, LibrarySettings, Settings},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Mutex;

pub(crate) const FRAME: u8 = 9;
pub(crate) const MAX: usize = 512 << 10;
pub(super) const VERSION: u16 = 3;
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
            Self::Refresh => "This guest needs Refresh before it can receive Luna settings.",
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
    library: LibrarySettings,
    templates: Templates,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Skipped {
    accounts_root: bool,
    trusted_roots: usize,
    library_source: bool,
    library_folders: usize,
    pub templates: Skips,
}

impl Shared {
    fn project(s: Settings) -> Result<(Self, Skipped), Failure> {
        let (templates, diagnostics) = Templates::read(&s);
        // The guest already resolves its own accounts and Library under
        // its private volume. There is no host project mount to map.
        let library = s.library;
        let skipped = Skipped {
            accounts_root: s.accounts_root.is_some(),
            trusted_roots: s.codex_trusted_roots.len(),
            library_source: library.source.is_some(),
            library_folders: library.folders.len(),
            templates: diagnostics,
        };
        Ok((
            Self {
                templates,
                agent_blocked_accounts: s.agent_blocked_accounts,
                max_helpers: s.max_helpers,
                delegate_auto_compact_tokens: s.delegate_auto_compact_tokens,
                copy_on_select: s.copy_on_select,
                library: LibrarySettings {
                    instructions: library.instructions,
                    no_instructions: library.no_instructions,
                    skills: library.skills,
                    audience: library.audience,
                    ..LibrarySettings::default()
                },
            },
            skipped,
        ))
    }

    #[cfg(any(test, target_os = "linux"))]
    fn merge(self, local: &mut Settings) {
        local.agent_blocked_accounts = self.agent_blocked_accounts;
        local.max_helpers = self.max_helpers;
        local.delegate_auto_compact_tokens = self.delegate_auto_compact_tokens;
        local.copy_on_select = self.copy_on_select;
        local.library.instructions = self.library.instructions;
        local.library.no_instructions = self.library.no_instructions;
        local.library.skills = self.library.skills;
        local.library.audience = self.library.audience;
        local.settings_parents = Default::default();
        local.settings_sync_on_start = false;
        local.keep_awake = false;
    }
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
    templates: Option<u64>,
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

    pub(super) fn from_settings(settings: Settings, current: &mut Option<Revision>) -> Result<(Self, Skipped), Failure> {
        let (shared, skipped) = Shared::project(settings)?;
        let payload = serde_json::to_string(&shared).map_err(|_| Failure::Invalid)?;
        let hash = hash(payload.as_bytes());
        let sequence = current.as_ref().map_or(1, |r| r.sequence + u64::from(hash != r.hash));
        let settings = Revision { sequence, hash };
        *current = Some(settings.clone());
        let doc = Self {
            version: VERSION,
            coordinator: ipc::incarnation(),
            desired: Desired { settings, templates: Some(sequence), library: None },
            drain_epoch: None,
            payload,
        };
        // Leave room for launch and environment IDs on the same frame.
        if doc.encode()?.len() > MAX - 512 {
            return Err(Failure::TooLarge);
        }
        Ok((doc, skipped))
    }

    pub fn current() -> Result<(Self, Skipped), Failure> {
        // Allocate revisions in read order, including edits by the
        // window or another local writer. A failed read is never a reset.
        static CURRENT: Mutex<Option<Revision>> = Mutex::new(None);
        let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        let path = crate::paths::data_dir().join("settings.json");
        let s = settings::snapshot(&path).map_err(|_| Failure::Unreadable)?;
        Self::from_settings(s, &mut current)
    }

    pub fn encode(&self) -> Result<Vec<u8>, Failure> {
        serde_json::to_vec(self).map_err(|_| Failure::Invalid)
    }

    #[cfg(any(test, target_os = "linux"))]
    fn validate(&self) -> Result<Shared, Failure> {
        if self.version != VERSION
            || self.desired.templates != Some(self.revision().sequence)
            || self.desired.library.as_deref().is_some_and(|s| !super::hex(s, 64))
            || self.drain_epoch.is_some_and(|e| e < 3 || e & 1 == 0)
        {
            return Err(Failure::Refresh);
        }
        if !super::hex(&self.coordinator, 32) || self.revision().sequence == 0 || self.revision().hash != hash(self.payload.as_bytes()) {
            return Err(Failure::Invalid);
        }
        let shared: Shared = serde_json::from_str(&self.payload).map_err(|_| Failure::Invalid)?;
        if !shared.templates.valid() || shared.library.source.is_some() || !shared.library.folders.is_empty() {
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
}

impl Envelope {
    pub(super) fn frame(id: &EnvironmentId) -> Result<(String, Vec<u8>), Failure> {
        let (mut snapshot, _) = Snapshot::current()?;
        let epoch = crate::power::epoch();
        snapshot.drain_epoch = (epoch & 1 == 1).then_some(epoch);
        // A paused inventory carries no revision. Never publish an empty
        // replacement in its place or deny unrelated sessions a start.
        let library = exchange::snapshot().inspect_err(|why| crate::log::warn("library", why)).ok();
        snapshot.desired.library = library.as_ref().map(exchange::Manifest::revision);
        let start_id = crate::secret::random_hex(16);
        let seed = Self { start_id: start_id.clone(), environment: id.as_str().into(), snapshot, library };
        Ok((start_id, seed.encode()?))
    }

    fn encode(&self) -> Result<Vec<u8>, Failure> {
        let bytes = serde_json::to_vec(self).map_err(|_| Failure::Invalid)?;
        if bytes.len() > exchange::MAX_WIRE + MAX {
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
    writer: Writer,
    launch_blocked: Blocked,
}

#[cfg(target_os = "linux")]
static GUEST: std::sync::LazyLock<Mutex<Guest>> = std::sync::LazyLock::new(Default::default);

#[cfg(target_os = "linux")]
fn private_copy(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use crate::secret::{read_private, write_private_synced};
    if read_private(path, 2 << 20)?.as_deref() != Some(bytes) {
        write_private_synced(path, bytes)?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
impl Guest {
    fn install(
        &mut self,
        snapshot: &Snapshot,
        connection: u64,
        volume: &std::path::Path,
        dir: &std::path::Path,
    ) -> Result<Revision, Failure> {
        self.applied.apply(snapshot, connection, |mut shared| {
            // A newer revision fences even pending copies of an older
            // template if writing the settings themselves fails.
            self.writer.suspend();
            let templates = std::mem::take(&mut shared.templates);
            settings::apply_guest_snapshot(&dir.join("settings.json"), |s| shared.merge(s), private_copy).map_err(|e| {
                if e.kind() == std::io::ErrorKind::WouldBlock {
                    Failure::Busy
                } else {
                    Failure::Apply
                }
            })?;
            let path = dir.join("guest-settings.json");
            let bytes = snapshot.encode()?;
            private_copy(&path, &bytes).map_err(|_| Failure::Apply)?;
            if crate::secret::read_private(&path, MAX as u64).map_err(|_| Failure::Apply)?.as_deref() != Some(&bytes) {
                return Err(Failure::Apply);
            }
            self.writer.replace(snapshot.revision().sequence, templates);
            // Connection zero is the launch transaction. A live connection
            // instead gets account progress separately without resending bytes.
            if connection == 0 {
                let report = self.writer.reconcile(volume);
                // Account failures are local. resume_stopped checks the
                // uncapped set, including names omitted from the wire.
                self.launch_blocked = self.writer.blocked.clone();
                if report.busy || report.account_busy {
                    return Err(Failure::Busy);
                }
            }
            Ok(())
        })
    }
}

#[cfg(target_os = "linux")]
fn apply(snapshot: &Snapshot, connection: u64) -> Result<Revision, Failure> {
    let _admission = super::update::guest_command().map_err(|_| Failure::Busy)?;
    let volume = crate::core_volume::root().ok_or(Failure::Invalid)?;
    GUEST.try_lock().map_err(|_| Failure::Busy)?.install(snapshot, connection, volume, &crate::paths::data_dir())
}

#[cfg(target_os = "linux")]
pub(super) fn progress(connection: u64, revision: &Revision) -> Result<Report, Failure> {
    let _admission = super::update::guest_command().map_err(|_| Failure::Busy)?;
    let mut guest = GUEST.try_lock().map_err(|_| Failure::Busy)?;
    if guest.applied.connection != connection || guest.applied.revision.as_ref() != Some(revision) {
        return Err(Failure::Stale);
    }
    Ok(guest.writer.reconcile(crate::core_volume::root().ok_or(Failure::Invalid)?))
}

#[cfg(target_os = "linux")]
pub(crate) fn blocked_resumes() -> Blocked {
    let guest = GUEST.lock().unwrap_or_else(|e| e.into_inner());
    guest.launch_blocked.clone()
}

#[cfg(target_os = "linux")]
pub(crate) fn accounts_changed() {
    if let Some(volume) = crate::core_volume::root() {
        if let Ok(_admission) = super::update::guest_command() {
            if let Ok(mut guest) = GUEST.try_lock() {
                guest.writer.reconcile(volume);
            }
        }
    }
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
        if !super::hex(id, 32) || self.start_id != id || self.environment != environment {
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

    fn read(input: &mut impl io::Read) -> io::Result<Envelope> {
        let mut body = Vec::new();
        loop {
            let (kind, part) = ipc::read_frame_within(input, SLICE).map_err(|_| failure(Failure::Invalid))?;
            if body.len() + part.len() > exchange::MAX_WIRE + MAX {
                return Err(failure(Failure::TooLarge));
            }
            body.extend_from_slice(&part);
            if kind == FRAME {
                break;
            }
            if kind != PART || part.len() != SLICE {
                return Err(failure(Failure::Refresh));
            }
        }
        serde_json::from_slice(&body).map_err(|_| failure(Failure::Refresh))
    }

    pub(crate) fn incoming() -> io::Result<Envelope> {
        let start = std::env::args_os().nth(2).and_then(|v| v.into_string().ok()).ok_or_else(|| failure(Failure::Invalid))?;
        let guest = std::env::var(crate::environments::GUEST_ENV).map_err(|_| failure(Failure::Invalid))?;
        if std::env::var_os(crate::environments::GUEST_VOLUME).is_none() {
            return Err(failure(Failure::Invalid));
        }
        // Never buffer past the envelope: the relay pump owns the next frame.
        let mut input = std::fs::File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let seed = read(&mut input)?;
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
        let result = read(&mut pipe).map_err(|_| Failure::Invalid).and_then(|seed| {
            seed.check(&id, &guest.environment_id)?;
            if winner {
                seed.snapshot.validate()?;
                let (jobs, waiting) = crate::background::retire_guest();
                *retired = Some(jobs);
                GUEST.lock().unwrap_or_else(|e| e.into_inner()).writer.recovery = waiting;
                exchange::seed(seed.library).map_err(|why| {
                    crate::log::warn("library", &why.to_string());
                    Failure::Library
                })?;
                let revision = apply(&seed.snapshot, 0)?;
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
                    Err(_) => Err(failure(Failure::Apply)),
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
    use crate::secret::{open_private, write_private_synced};

    #[test]
    fn only_a_complete_matching_envelope_can_be_applied() {
        let (snapshot, _) = Snapshot::from_settings(Settings::default(), &mut None).unwrap();
        let id = "b".repeat(32);
        let mut envelope =
            Envelope { environment: "a".repeat(32), start_id: id.clone(), snapshot, library: Some(exchange::Manifest::empty()) };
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
    fn revision_includes_only_portable_template_bytes() {
        let root = tempfile::tempdir().unwrap();
        let mut s = Settings { accounts_root: Some(root.path().to_str().unwrap().into()), ..Settings::default() };
        s.settings_parents.codex = Some("parent".into());
        let parent = root.path().join("openai/parent");
        std::fs::create_dir_all(&parent).unwrap();
        let mut seq = None;
        let mut take = |text| {
            std::fs::write(parent.join("config.toml"), text).unwrap();
            Snapshot::from_settings(s.clone(), &mut seq).unwrap().0
        };
        let first = take("model='one'");
        let same = take("model='one' # private\n[projects.private]\ntrust_level='trusted'");
        assert_eq!(first.revision(), same.revision());
        assert!(!same.payload.contains("private"));
        let mut second = take("model='two'");
        assert_eq!(second.desired.templates, Some(2));
        assert_ne!(first.revision().hash, second.revision().hash);
        second.desired.templates = None;
        assert!(matches!(second.validate(), Err(Failure::Refresh)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn seed_isolates_failed_accounts_before_restore_and_stores_a_private_snapshot() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join(".luna");
        let account = data.join("accounts/anthropic/one");
        let parent = root.path().join("anthropic/parent");
        fs::create_dir_all(&parent).unwrap();
        fs::create_dir_all(&account).unwrap();
        fs::write(parent.join("settings.json"), r#"{"model":"new","env":{"ANTHROPIC_AUTH_TOKEN":"private"}}"#).unwrap();
        let mut s = Settings { accounts_root: Some(root.path().to_str().unwrap().into()), ..Settings::default() };
        s.settings_parents.claude = Some("parent".into());
        let doc = Snapshot::from_settings(s, &mut None).unwrap().0;
        let install = || Guest::default().install(&doc, 0, root.path(), &data);
        let busy = crate::account_use::running_on(account.to_str().unwrap());
        assert_eq!(install(), Err(Failure::Busy));
        drop(busy);
        // No CLI is running now. Parallel tests can still occupy the
        // process-wide edit lock, exactly as another Luna writer can.
        let retry = || {
            let start = std::time::Instant::now();
            loop {
                match install() {
                    Err(Failure::Busy) if start.elapsed() < std::time::Duration::from_secs(30) => continue,
                    result => return result,
                }
            }
        };
        let file = account.join("settings.json");
        fs::write(&file, "{").unwrap();
        assert_eq!(retry(), Ok(doc.revision().clone()));
        assert_eq!(fs::read_to_string(&file).unwrap(), "{");
        fs::write(&file, "{}").unwrap();
        assert_eq!(retry(), Ok(doc.revision().clone()));
        assert!(fs::read_to_string(&file).unwrap().contains("new"));
        let snapshot = data.join("guest-settings.json");
        for path in [file, snapshot.clone()] {
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
        let bytes = fs::read_to_string(snapshot).unwrap();
        assert!(!bytes.contains("private"));
        assert_eq!(bytes.as_bytes(), doc.encode().unwrap());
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
        let saved = settings::snapshot(&path).unwrap();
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
        let mut local = settings::snapshot(&path).unwrap();
        assert_eq!(local.codex_trusted_roots, [crate::environments::PROJECTS]);
        assert!(Settings::default().codex_trusted_roots.is_empty());
        local.codex_trusted_roots.clear();
        write_private_synced(&path, &serde_json::to_vec(&local).unwrap()).unwrap();
        apply();
        assert!(settings::snapshot(&path).unwrap().codex_trusted_roots.is_empty());
    }

    #[test]
    fn busy_partial_or_failed_writes_never_verify() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let lock = open_private(&path.with_extension("json.lock")).unwrap();
        lock.lock().unwrap();
        assert_eq!(
            settings::apply_guest_snapshot(&path, |_| panic!(), write_private_synced).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        drop(lock);
        assert!(settings::apply_guest_snapshot(&path, |_| {}, |_, _| Err(std::io::Error::other("full"))).is_err());
        assert!(settings::apply_guest_snapshot(&path, |_| {}, |p, bytes| write_private_synced(p, &bytes[..bytes.len() / 2])).is_err());
        assert!(settings::snapshot(&path).is_err());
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
