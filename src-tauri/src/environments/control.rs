//! Private, directional host-to-guest protocol. A fresh pipe binds one
//! coordinator, one guest process and a strictly increasing request number.
//! The application build and the ordinary command protocol play no part.
use super::{facts::Facts, hex, monitor::Gate, said::REFUSED, seed, store::Entry, EnvironmentId};
use crate::library::exchange as library;
use crate::{
    corelink::transport::{Relay, RelayStop},
    ipc::{self, GuestIdentity},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use std::io::{self, Read};
use std::process::{ChildStdin, ChildStdout, Command};
use std::time::Duration;

pub(crate) const OPEN: u8 = 6;
const ASK: u8 = 7;
const REPLY: u8 = 8;
const LIMIT: usize = 4096;
const NAMED_REFUSAL: u16 = 4;
const ENVIRONMENT_FACTS: u16 = 5;
const LIBRARY_HOOKS: u16 = 6;
const VERSION: u16 = LIBRARY_HOOKS;
const MIN: u16 = 1;
const CHUNK: usize = 2400;
/// How long a guest's Library may take over one offer. It waits there for the
/// guest's own pass, writes each item through to the disk and lays all of it
/// out in every account, on a disk that others keep busy. Only the Library's own
/// link waits for it (`monitor/library.rs`).
const LIBRARY_ANSWER: Duration = Duration::from_secs(120);
/// How long the guest gives the bytes of an offer or a receipt to cross, its
/// own work between them not counted.
#[cfg(any(test, target_os = "linux"))]
const LIBRARY_BODY: Duration = Duration::from_secs(45);
const REFRESH: &str = "The guest control protocol is incompatible. This environment needs an update.";
pub(super) const INVALID: &str = "Invalid guest control response.";
pub(super) const CLOSED: &str = "The guest control relay closed.";
pub(super) const TIMED_OUT: &str = "The guest control link timed out.";
pub(super) const NO_LIBRARY: &str = "Library failed · Needs an update";

#[derive(Serialize, Deserialize)]
enum Role {
    #[serde(rename = "guest-control")]
    Control,
}

#[derive(Serialize, Deserialize)]
struct Open {
    role: Role,
    min: u16,
    max: u16,
    coordinator: String,
    guest: GuestIdentity,
}

#[derive(Serialize, Deserialize)]
enum Welcome {
    Accepted {
        #[serde(default)]
        power: bool,
        #[serde(default)]
        release: Option<(String, String)>,
        version: u16,
        coordinator: String,
        guest: GuestIdentity,
        incarnation: String,
        #[serde(default)]
        library: bool,
    },
    Incompatible,
}

impl Open {
    fn new(id: EnvironmentId) -> Self {
        Self { role: Role::Control, min: MIN, max: VERSION, coordinator: ipc::incarnation(), guest: GuestIdentity::expected(id.into()) }
    }

    #[cfg(any(test, target_os = "linux"))]
    fn accept(self, expected: Option<GuestIdentity>) -> io::Result<Welcome> {
        if expected.as_ref() != Some(&self.guest) || !hex(&self.coordinator, 32) {
            return Err(invalid());
        }
        let version = self.max.min(VERSION);
        Ok(if version >= MIN && version >= self.min {
            Welcome::Accepted {
                power: version >= 2,
                release: Some((env!("CARGO_PKG_VERSION").into(), env!("LUNA_CORE_FP").into())),
                version,
                coordinator: self.coordinator,
                guest: self.guest,
                incarnation: ipc::incarnation(),
                library: version >= 2,
            }
        } else {
            Welcome::Incompatible
        })
    }

    fn verify(&self, welcome: Welcome) -> Result<(String, u16), String> {
        match welcome {
            Welcome::Accepted { version, coordinator, guest, incarnation, .. }
                if (self.min..=self.max).contains(&version)
                    && self.coordinator == coordinator
                    && self.guest == guest
                    && hex(&incarnation, 32) =>
            {
                Ok((incarnation, version))
            }
            _ => Err(REFRESH.into()),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
enum Action {
    Status,
    Seal,
    SealForStop,
    Unseal,
    Stop,
    WindDown,
    Settings { offset: usize, data: String, last: bool },
    Activity { epoch: u64, closing: bool },
    PowerCommit { epoch: u64 },
    Quit { epoch: u64, persist: bool },
    Library { size: usize },
    EnvironmentFacts(Facts),
    Hooks { size: usize },
    // Reserved for a future control protocol.
    Seed,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    seq: u64,
    action: Action,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Status {
    incarnation: String,
    pub idle: bool,
    pub pending_starts: usize,
    pub sealed: bool,
}

impl Status {
    pub fn free(&self) -> bool {
        self.idle && !self.sealed && self.pending_starts == 0
    }

    fn acknowledged(&self) -> bool {
        self.idle && self.sealed && self.pending_starts == 0
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    seq: u64,
    result: Outcome,
}

#[derive(Serialize, Deserialize)]
enum Outcome {
    State(Status),
    Activity(crate::power::Pulse),
    PowerCommitted,
    More,
    Library { size: usize },
    Hooks { size: usize },
    FactsApplied,
    Applied(seed::Revision),
    Rejected(seed::Failure),
    Stopping,
    Busy,
    OutsideProcess(String),
    Unsupported,
}

#[cfg(any(test, target_os = "linux"))]
#[derive(Default)]
struct Transfer {
    bytes: Vec<u8>,
    started: Option<std::time::Instant>,
}

#[cfg(any(test, target_os = "linux"))]
impl Transfer {
    fn append(&mut self, version: u16, offset: usize, data: String, last: bool) -> io::Result<Option<Vec<u8>>> {
        let start = self.started.get_or_insert_with(std::time::Instant::now);
        if version < 3 || start.elapsed() > Duration::from_secs(12) || offset != self.bytes.len() || data.len() > CHUNK * 4 / 3 {
            return Err(invalid());
        }
        let bytes = STANDARD.decode(data).map_err(|_| invalid())?;
        if bytes.is_empty() || (!last && bytes.len() != CHUNK) || offset + bytes.len() > seed::MAX {
            return Err(invalid());
        }
        self.bytes.extend_from_slice(&bytes);
        Ok(last.then(|| std::mem::take(self).bytes))
    }
}

// Stream the item inside one numbered exchange. A size on the
// envelope bounds allocation and distinct frame kinds fix direction.
const OFFER: u8 = 13;
const RECEIPT: u8 = 14;
fn write_body(w: &mut impl io::Write, kind: u8, bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty() || bytes.len() > library::MAX_WIRE {
        return Err(invalid());
    }
    for chunk in bytes.chunks(LIMIT) {
        w.write_all(&(chunk.len() as u32).to_le_bytes())?;
        w.write_all(&[kind])?;
        w.write_all(chunk)?;
    }
    w.flush()
}
fn read_body(r: &mut impl Read, kind: u8, size: usize) -> io::Result<Vec<u8>> {
    if size == 0 || size > library::MAX_WIRE {
        return Err(invalid());
    }
    let mut body = Vec::new();
    while body.len() < size {
        let (got, part) = ipc::read_frame_within(r, LIMIT)?;
        if got != kind || part.len() != (size - body.len()).min(LIMIT) {
            return Err(invalid());
        }
        body.extend_from_slice(&part);
    }
    Ok(body)
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, INVALID)
}

fn receive<T: serde::de::DeserializeOwned>(reader: &mut impl Read, expected: u8) -> io::Result<T> {
    let (kind, body) = ipc::read_next_frame_within(reader, LIMIT)?.ok_or(io::ErrorKind::BrokenPipe)?;
    if kind != expected {
        return Err(invalid());
    }
    serde_json::from_slice(&body).map_err(|_| invalid())
}

#[cfg(any(test, target_os = "linux"))]
fn request(reader: &mut impl Read, seq: u64, sealed: bool) -> io::Result<Action> {
    let req: Request = receive(reader, ASK)?;
    // A seal is a one-decision lease. Even a status poll cannot extend it.
    if req.seq != seq || sealed != matches!(req.action, Action::Stop | Action::Unseal) {
        return Err(invalid());
    }
    Ok(req.action)
}

#[cfg(target_os = "linux")]
fn status() -> Status {
    let panes = crate::pty::manager();
    let pending_starts = crate::starts::pending();
    Status {
        incarnation: ipc::incarnation(),
        idle: pending_starts == 0 && panes.live_count() == 0 && panes.removals_pending() == 0 && crate::background::running() == 0,
        pending_starts,
        sealed: super::update::closing(),
    }
}

#[cfg(any(test, target_os = "linux"))]
fn process_outcome(version: u16, error: &str) -> Outcome {
    if version < NAMED_REFUSAL {
        return Outcome::Busy;
    }
    match error.strip_prefix(super::update::OUTSIDE_WORK) {
        Some(detail) => Outcome::OutsideProcess(detail.into()),
        // Whole, for `outside_process` to know. A host from before that says it
        // after its own words of a process, still with the reason.
        None if error.starts_with(super::update::UNCHECKED) => Outcome::OutsideProcess(error.into()),
        None => Outcome::Busy,
    }
}

/// The host is told what its version can hear, the log always why.
#[cfg(any(test, target_os = "linux"))]
fn refuse(asked: &str, version: u16, error: &str) -> Outcome {
    crate::log::warn("environments", &format!("{asked} was refused: {error}"));
    process_outcome(version, error)
}

#[cfg(target_os = "linux")]
pub(crate) fn serve(stream: &crate::endpoint::Stream, body: &[u8]) -> io::Result<()> {
    session(stream, body, GuestIdentity::of_this_process(), &ipc::core_dir())
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct Peers(std::collections::VecDeque<std::sync::Weak<crate::endpoint::Stream>>);

#[cfg(target_os = "linux")]
impl Peers {
    // The guest UID can open the same endpoint. Four idle connections
    // must not permanently exclude the coordinator on its next dial.
    fn admit(&mut self, stream: &crate::endpoint::Stream) -> io::Result<std::sync::Arc<crate::endpoint::Stream>> {
        let handle = std::sync::Arc::new(stream.try_clone()?);
        self.0.retain(|p| p.strong_count() != 0);
        if self.0.len() >= 4 {
            if let Some(old) = self.0.pop_front().and_then(|p| p.upgrade()) {
                old.shutdown();
            }
        }
        self.0.push_back(std::sync::Arc::downgrade(&handle));
        Ok(handle)
    }
}

// Once guest Quit owns admission it is committed to leaving, even if a
// removal, a lingering tie or the start barrier outlasts the reply.
#[cfg(any(test, target_os = "linux"))]
fn committed_quit(dir: &std::path::Path, persist: bool, finish: impl FnOnce() -> bool) -> bool {
    let marked = !persist || crate::secret::write_private_synced(&dir.join("quit"), b"1").is_ok();
    finish() && marked
}

#[cfg(target_os = "linux")]
fn session(stream: &crate::endpoint::Stream, body: &[u8], expected: Option<GuestIdentity>, dir: &std::path::Path) -> io::Result<()> {
    use super::update::Maintenance;
    use crate::admit::Deadline;
    static PEERS: std::sync::LazyLock<std::sync::Mutex<Peers>> = std::sync::LazyLock::new(Default::default);
    let open: Open = serde_json::from_slice(body).map_err(|_| invalid())?;
    let coordinator = open.coordinator.clone();
    let environment = open.guest.environment_id.clone();
    let welcome = open.accept(expected)?;
    let _peer =
        matches!(welcome, Welcome::Accepted { .. }).then(|| PEERS.lock().unwrap_or_else(|e| e.into_inner()).admit(stream)).transpose()?;
    let mut pipe = Deadline::new(stream, Duration::from_secs(3));
    ipc::send(&mut pipe, ipc::RES, &welcome)?;
    let Welcome::Accepted { version, .. } = welcome else { return Ok(()) };
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let connection = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut lease = crate::power::Peer::new(connection);
    lease.bind(_peer.as_ref().ok_or_else(invalid)?);
    let mut transfer = Transfer::default();
    let mut seal = None;
    for seq in 1..=u64::MAX {
        pipe.extend(Duration::from_secs(if seal.is_some() { 6 } else { 18 }));
        let action = request(&mut pipe, seq, seal.is_some())?;
        let stop = action == Action::Stop;
        if transfer.started.is_some() && !matches!(action, Action::Settings { .. }) {
            return Err(invalid());
        }
        let result = match action {
            Action::EnvironmentFacts(facts) if accepts_facts(version) => {
                if super::facts::receive(facts, &environment, connection, dir) {
                    Outcome::FactsApplied
                } else {
                    Outcome::Busy
                }
            }
            Action::Settings { .. } if version < 3 => Outcome::Rejected(seed::Failure::Refresh),
            Action::Settings { offset, data, last } => match transfer.append(version, offset, data, last)? {
                None => Outcome::More,
                Some(bytes) => match seed::live(&bytes, &coordinator, connection) {
                    Ok(r) => Outcome::Applied(r),
                    Err(why) => Outcome::Rejected(why),
                },
            },
            Action::Status => Outcome::State(status()),
            Action::SealForStop if version < NAMED_REFUSAL => Outcome::Unsupported,
            Action::Seal | Action::SealForStop => {
                // A host from before `SealForStop` opens a stop with `Seal`; a
                // later one asks with it whether the core may leave.
                let (asked, admission) =
                    if action == Action::SealForStop { ("a stop", Maintenance::for_stop(dir)) } else { ("a seal", Maintenance::take(dir)) };
                match admission {
                    Ok(held) => {
                        seal = Some(held);
                        Outcome::State(status())
                    }
                    Err(error) => refuse(asked, version, &error),
                }
            }
            Action::Unseal => {
                drop(seal.take());
                Outcome::State(status())
            }
            Action::Stop => match seal.take().ok_or_else(invalid)?.stop() {
                Ok(()) => Outcome::Stopping,
                Err(error) => refuse("a stop", version, &error),
            },
            Action::WindDown => {
                // This request is idle-only. It cannot force a busy guest
                // to quit, even if a launch raced the preceding heartbeat.
                if let Ok(_held) = Maintenance::take(dir) {
                    pipe.extend(Duration::from_secs(2));
                    let _ = ipc::send(&mut pipe, REPLY, &Response { seq, result: Outcome::Stopping });
                    #[cfg(not(test))]
                    crate::coreproc::leave("guest wind-down");
                    #[cfg(test)]
                    return Ok(());
                }
                Outcome::Busy
            }
            Action::Library { size } => {
                if version < 2 {
                    return Err(invalid());
                }
                let _time = crate::diagnostics::time("library-exchange", "respond");
                match take_offer(&mut pipe, seq, size, LIBRARY_BODY, |body| {
                    library::respond(body, connection, accepts_facts(version)).ok()
                })? {
                    true => continue,
                    false => Outcome::Busy,
                }
            }
            Action::Hooks { size } if version >= LIBRARY_HOOKS => {
                if size > crate::library::HOOKS_WIRE {
                    return Err(invalid());
                }
                pipe.extend(crate::library::HOOKS_ANSWER);
                let body = read_body(&mut pipe, OFFER, size)?;
                match crate::library::hooks_respond(&body, connection) {
                    Some(bytes) => {
                        pipe.extend(crate::library::HOOKS_ANSWER);
                        ipc::send(&mut pipe, REPLY, &Response { seq, result: Outcome::Hooks { size: bytes.len() } })?;
                        write_body(&mut pipe, RECEIPT, &bytes)?;
                        continue;
                    }
                    None => Outcome::Busy,
                }
            }
            Action::Activity { epoch, closing } if version >= 2 => match lease.pulse(epoch, closing) {
                Some(pulse) => Outcome::Activity(pulse),
                None => Outcome::Busy,
            },
            Action::PowerCommit { epoch } if version >= 2 && crate::core_volume::root().is_some() => {
                if lease.commit_power(epoch) {
                    Outcome::PowerCommitted
                } else {
                    Outcome::Busy
                }
            }
            Action::Quit { epoch, persist } if version >= 2 && crate::core_volume::root().is_some() => {
                let Ok(_leaving) = crate::agents::admit_shutdown(None, false) else { return Err(invalid()) };
                if !lease.commit_quit(epoch) {
                    return Err(invalid());
                }
                let clean = committed_quit(dir, persist, || {
                    let settled = crate::starts::seal_for_exit(Duration::from_secs(2));
                    crate::coreproc::wind_down(crate::agents::Stop::Leaving);
                    settled
                        && crate::pty::manager().removals_pending() == 0
                        && super::inspect::no_ties(&crate::paths::data_dir()).is_ok()
                        && std::fs::remove_file(ipc::discovery_file()).is_ok()
                });
                pipe.extend(Duration::from_secs(2));
                let _ = ipc::send(&mut pipe, REPLY, &Response { seq, result: if clean { Outcome::Stopping } else { Outcome::Busy } });
                crate::coreproc::leave("guest sessions ended by This PC");
            }
            Action::Activity { .. }
            | Action::PowerCommit { .. }
            | Action::Quit { .. }
            | Action::EnvironmentFacts(_)
            | Action::Hooks { .. }
            | Action::Seed => Outcome::Unsupported,
        };
        pipe.extend(Duration::from_secs(2));
        ipc::send(&mut pipe, REPLY, &Response { seq, result })?;
        if stop {
            break;
        }
    }
    Ok(())
}

/// Reads an offer, and sends the receipt that `work` makes of it: `within`
/// for each to cross, and none of it spent by the work between, whose time
/// This PC bounds. False: there is no receipt.
#[cfg(target_os = "linux")]
fn take_offer(
    pipe: &mut crate::admit::Deadline<'_, crate::endpoint::Stream>,
    seq: u64,
    size: usize,
    within: Duration,
    work: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> io::Result<bool> {
    pipe.extend(within);
    let body = read_body(pipe, OFFER, size)?;
    let Some(bytes) = work(&body) else { return Ok(false) };
    pipe.extend(within);
    ipc::send(pipe, REPLY, &Response { seq, result: Outcome::Library { size: bytes.len() } })?;
    write_body(pipe, RECEIPT, &bytes)?;
    Ok(true)
}

/// Only the host initiates exchanges. No guest frame is ever a command.
/// Drop closes and reaps this target's relay, including on a failed hello.
pub(super) struct Link {
    relay: Relay,
    power: bool,
    pub build_matches: bool,
    last_pulse: u64,
    library: Option<library::Cursor>,
    facts: Option<Facts>,
    hooks: Option<crate::library::HookLink>,
    version: u16,
    reader: ChildStdout,
    writer: ChildStdin,
    incarnation: String,
    seq: u64,
}

fn accepts_facts(version: u16) -> bool {
    version >= ENVIRONMENT_FACTS
}

// No frame is expected between exchanges. Readability (including
// trailing data), EOF or any error invalidates an idle closing pipe.
#[cfg(unix)]
pub(super) fn intact(reader: &impl std::os::fd::AsRawFd) -> bool {
    let mut fd = libc::pollfd { fd: reader.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: fd is one initialized pollfd and the reader stays borrowed.
    unsafe { libc::poll(&mut fd, 1, 0) == 0 }
}

#[cfg(windows)]
pub(super) fn intact(reader: &impl std::os::windows::io::AsRawHandle) -> bool {
    use windows::Win32::{Foundation::HANDLE, System::Pipes::PeekNamedPipe};
    let mut available = 0;
    // SAFETY: the live read handle is borrowed, there is no output
    // buffer, and available is writable for this synchronous peek.
    unsafe { PeekNamedPipe(HANDLE(reader.as_raw_handle()), None, 0, None, Some(&mut available), None).is_ok() && available == 0 }
}

impl Link {
    pub fn intact(&self) -> bool {
        intact(&self.reader)
    }

    pub fn connect(id: EnvironmentId, command: Command, gate: Option<super::store::StoreLock>) -> Result<Self, String> {
        let (relay, reader, writer) = Relay::spawn(command).map_err(|e| e.to_string())?;
        drop(gate);
        let mut link = Self {
            relay,
            reader,
            writer,
            power: false,
            library: None,
            facts: None,
            hooks: None,
            build_matches: false,
            last_pulse: 0,
            version: 0,
            incarnation: String::new(),
            seq: 0,
        };
        link.hooks = Some(crate::library::HookLink::new(id.as_str()));
        let open = Open::new(id);
        let welcome = link.exchange(OPEN, &open, ipc::RES, 7)?;
        // Unlike the window, control must still work for maintenance
        // and Quit even if a different release cannot attest quiet.
        link.build_matches =
            matches!(&welcome, Welcome::Accepted { release:Some((v,fp)),.. } if v==env!("CARGO_PKG_VERSION") && fp==env!("LUNA_CORE_FP"));
        link.power = matches!(&welcome, Welcome::Accepted { power: true, version: 2.., .. });
        if matches!(&welcome, Welcome::Accepted { library: true, version: 2.., .. }) {
            link.library = Some(library::Cursor::connected());
        }
        (link.incarnation, link.version) = open.verify(welcome)?;
        Ok(link)
    }

    fn exchange<T: serde::de::DeserializeOwned>(&mut self, kind: u8, value: &impl Serialize, expected: u8, secs: u64) -> Result<T, String> {
        self.timed(secs, |w, r| ipc::send(w, kind, value).and_then(|_| receive(r, expected)))
    }

    fn timed<T>(&mut self, secs: u64, work: impl FnOnce(&mut ChildStdin, &mut ChildStdout) -> io::Result<T>) -> Result<T, String> {
        let stop = self.relay.stop();
        std::thread::scope(|scope| {
            let (done, wait) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("luna-control-timeout".into())
                .spawn_scoped(scope, move || {
                    if wait.recv_timeout(Duration::from_secs(secs)).is_err() {
                        stop.close();
                    }
                })
                .map_err(|e| e.to_string())?;
            let result = work(&mut self.writer, &mut self.reader);
            done.send(()).map_err(|_| TIMED_OUT)?;
            result.map_err(|e| match e.kind() {
                io::ErrorKind::BrokenPipe | io::ErrorKind::UnexpectedEof => CLOSED.to_owned(),
                _ => INVALID.to_owned(),
            })
        })
    }

    pub fn environment_facts(&mut self, entry: &Entry) -> Result<(), String> {
        if !accepts_facts(self.version) {
            return Ok(());
        }
        let id = &entry.record.id;
        let folders = super::store::Store::host_read_folders(&crate::paths::data_dir(), id);
        let facts = Facts::new(id.clone(), entry.record.name.clone(), folders);
        if self.facts.as_ref() != Some(&facts) {
            match self.ask(Action::EnvironmentFacts(facts.clone()))? {
                Outcome::FactsApplied => self.facts = Some(facts),
                // Retry a guest cache write on the next heartbeat.
                Outcome::Busy => self.facts = None,
                _ => return Err(INVALID.into()),
            }
        }
        Ok(())
    }

    pub fn takes_library(&self) -> bool {
        self.library.is_some()
    }

    pub fn incarnation(&self) -> &str {
        &self.incarnation
    }

    /// Cuts this link from another thread.
    pub fn stopper(&self) -> RelayStop {
        self.relay.stop()
    }

    pub fn library(&mut self, gate: &Gate, target: &str, name: &str) -> Result<String, String> {
        let Some(mut cursor) = self.library.take() else { return Ok(NO_LIBRARY.into()) };
        let _time = crate::diagnostics::time("library-exchange", "offer");
        let Ok(body) = library::outbound(target, &mut cursor, accepts_facts(self.version)) else {
            self.library = Some(library::Cursor::connected());
            return Ok("Library failed · Check the source on This PC".into());
        };
        // Asked once This PC's Library is this one's to write: the guest may
        // have been let go meanwhile, and be sealed or another by now. It keeps
        // its edits until This PC has said that it has them.
        let save = |cursor: &mut library::Cursor, bytes: &[u8]| library::received(target, name, cursor, bytes, || gate.open());
        self.offer(gate, cursor, &body, |cursor, bytes| save(cursor, bytes).ok())
    }

    /// One offer and what came back for it, which `save` puts on disk.
    pub(super) fn offer(
        &mut self,
        gate: &Gate,
        mut cursor: library::Cursor,
        body: &[u8],
        save: impl FnOnce(&mut library::Cursor, &[u8]) -> Option<String>,
    ) -> Result<String, String> {
        self.seq = self.seq.checked_add(1).ok_or(INVALID)?;
        let seq = self.seq;
        // Until what comes back is on disk here.
        let _crossing = gate.enter().ok_or(CLOSED)?;
        let reply = self.timed(LIBRARY_ANSWER.as_secs(), |w, r| {
            ipc::send(w, ASK, &Request { seq, action: Action::Library { size: body.len() } })?;
            write_body(w, OFFER, body)?;
            let response: Response = receive(r, REPLY)?;
            if response.seq != seq {
                return Err(invalid());
            }
            match response.result {
                Outcome::Library { size } => read_body(r, RECEIPT, size).map(Some),
                Outcome::Busy => Ok(None),
                _ => Err(invalid()),
            }
        })?;
        // A locked or unavailable Library retries in full on this same
        // link. It must not turn a healthy control stream into a lost core.
        if let Some(bytes) = reply {
            if let Some(status) = save(&mut cursor, &bytes) {
                self.library = Some(cursor);
                return Ok(status);
            }
            if !gate.open() {
                return Err(CLOSED.into());
            }
            self.library = Some(library::Cursor::connected());
            return Ok("Library failed · Cannot verify or save the returned items".into());
        }
        self.library = Some(library::Cursor::connected());
        Ok("Library failed · Guest Library unavailable, retrying".into())
    }

    /// The Library's hooks ticked for this environment, for a core that takes
    /// them. An error is the connection's.
    pub fn hooks(&mut self, gate: &Gate) -> Result<(), String> {
        let Some(mut hooks) = self.hooks.take().filter(|_| self.version >= LIBRARY_HOOKS) else { return Ok(()) };
        // What each answer changes is saved within the turn.
        let _crossing = gate.enter().ok_or(CLOSED)?;
        hooks.turn(|body| {
            if !gate.open() {
                return Err(CLOSED.into());
            }
            self.seq = self.seq.checked_add(1).ok_or(INVALID)?;
            let seq = self.seq;
            self.timed(crate::library::HOOKS_ANSWER.as_secs(), |w, r| {
                ipc::send(w, ASK, &Request { seq, action: Action::Hooks { size: body.len() } })?;
                write_body(w, OFFER, body)?;
                let response: Response = receive(r, REPLY)?;
                match response.result {
                    _ if response.seq != seq => Err(invalid()),
                    Outcome::Hooks { size } if size <= crate::library::HOOKS_WIRE => read_body(r, RECEIPT, size).map(Some),
                    Outcome::Busy => Ok(None),
                    _ => Err(invalid()),
                }
            })
        })?;
        self.hooks = Some(hooks);
        Ok(())
    }

    fn ask(&mut self, action: Action) -> Result<Outcome, String> {
        self.seq = self.seq.checked_add(1).ok_or(INVALID)?;
        let req = Request { seq: self.seq, action };
        let response: Response = self.exchange(
            ASK,
            &req,
            REPLY,
            match req.action {
                Action::SealForStop => 11,
                Action::Seal => 9,
                Action::Quit { .. } => 15,
                Action::PowerCommit { .. } => 2,
                _ => 6,
            },
        )?;
        if response.seq != self.seq || matches!(&response.result, Outcome::State(s) if s.incarnation != self.incarnation) {
            return Err(INVALID.into());
        }
        Ok(response.result)
    }

    pub fn sync(&mut self, snapshot: &seed::Snapshot) -> Result<Result<seed::Revision, seed::Failure>, String> {
        if self.version < 3 {
            return Ok(Err(seed::Failure::Refresh));
        }
        let bytes = snapshot.encode().map_err(|e| e.message())?;
        let started = std::time::Instant::now();
        for (index, part) in bytes.chunks(CHUNK).enumerate() {
            if started.elapsed() > Duration::from_secs(12) {
                return Err(INVALID.into());
            }
            let offset = index * CHUNK;
            let last = offset + part.len() == bytes.len();
            match self.ask(Action::Settings { offset, data: STANDARD.encode(part), last })? {
                Outcome::More if !last => continue,
                Outcome::Applied(r) if last && &r == snapshot.revision() => return Ok(Ok(r)),
                Outcome::Rejected(e) if last => return Ok(Err(e)),
                _ => return Err(INVALID.into()),
            }
        }
        Err(INVALID.into())
    }

    pub fn activity(&mut self, epoch: u64, closing: bool) -> Result<Option<crate::power::Pulse>, String> {
        if !self.power {
            return Ok(None);
        }
        match self.ask(Action::Activity { epoch, closing })? {
            Outcome::Activity(p)
                if p.valid()
                    && p.epoch == epoch
                    && p.closing == closing
                    && p.number > self.last_pulse
                    && p.incarnation == self.incarnation =>
            {
                self.last_pulse = p.number;
                Ok(Some(p))
            }
            Outcome::Busy => Ok(None),
            _ => Err(INVALID.into()),
        }
    }

    pub fn supports_power(&self) -> bool {
        self.power
    }

    pub fn commit_power(&mut self, epoch: u64) -> bool {
        self.power && matches!(self.ask(Action::PowerCommit { epoch }), Ok(Outcome::PowerCommitted))
    }

    pub fn end_sessions(&mut self, epoch: u64, persist: bool) -> Result<(), String> {
        if !self.power {
            return Err(REFRESH.into());
        }
        stopping(self.ask(Action::Quit { epoch, persist })?)
    }

    pub fn status(&mut self) -> Result<Status, String> {
        match self.ask(Action::Status)? {
            Outcome::State(status) => Ok(status),
            _ => Err(INVALID.into()),
        }
    }

    pub fn wind_down(&mut self) -> Result<(), String> {
        stopping(self.ask(Action::WindDown)?)
    }

    pub fn seal(self) -> Result<Sealed, String> {
        self.admit_seal(Action::Seal)
    }

    pub fn seal_for_stop(self) -> Result<Sealed, String> {
        let action = if self.version >= NAMED_REFUSAL { Action::SealForStop } else { Action::Seal };
        self.admit_seal(action)
    }

    fn admit_seal(mut self, action: Action) -> Result<Sealed, String> {
        if !self.status()?.free() {
            return Err(refused());
        }
        let sent = std::time::Instant::now();
        let busy = busy(&action);
        match self.ask(action)? {
            Outcome::State(s) if s.acknowledged() => {}
            Outcome::State(_) => {
                let _ = self.ask(Action::Unseal);
                return Err(refused());
            }
            Outcome::Busy => return Err(busy),
            Outcome::OutsideProcess(detail) => return Err(outside_process(&detail)),
            _ => return Err(INVALID.into()),
        }
        Ok(Sealed(self, sent))
    }
}

/// A stop can only use the pipe that received the acknowledgment.
/// Losing this handle releases the seal without committing a stop.
pub(super) struct Sealed(Link, std::time::Instant);

impl Sealed {
    pub fn valid(&self) -> bool {
        self.1.elapsed() < Duration::from_secs(6)
    }

    pub fn stop(mut self) -> Result<(), String> {
        match self.0.ask(Action::Stop)? {
            Outcome::Busy => Err(busy(&Action::Stop)),
            outcome => stopping(outcome),
        }
    }
}

fn stopping(outcome: Outcome) -> Result<(), String> {
    match outcome {
        Outcome::Stopping => Ok(()),
        Outcome::Busy => Err(refused()),
        Outcome::OutsideProcess(detail) => Err(outside_process(&detail)),
        _ => Err(INVALID.into()),
    }
}

fn refused() -> String {
    format!("{REFUSED}{}", super::update::BUSY)
}

/// A Busy to `action` from a guest that counted no work a moment before
/// (`Status::free`), so not told as an open chat. Only a stop looks at the
/// programs in the guest.
fn busy(action: &Action) -> String {
    let why = if matches!(action, Action::SealForStop | Action::Stop) { super::update::UNNAMED } else { super::update::MOMENTARY };
    format!("{REFUSED}{why}")
}

pub(super) fn maintenance_refused(error: &str) -> bool {
    error.starts_with(super::update::OUTSIDE_WORK) || super::said::refuses(error)
}

/// `maintenance_refused` knows it, whatever the guest said.
fn outside_process(detail: &str) -> String {
    let why = super::said::process(detail);
    if why.starts_with(super::update::OUTSIDE_WORK) {
        why
    } else {
        format!("{REFUSED}{why}")
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::said::{self, in_words};
    use super::*;
    use serde_json::json;

    #[test]
    fn outside_process_refusal_keeps_the_version_three_reply() {
        let detail = "sleep. Close it and retry.";
        let error = format!("{}{detail}", super::super::update::OUTSIDE_WORK);
        assert_eq!(serde_json::to_value(process_outcome(3, &error)).unwrap(), "Busy");
        let reply = process_outcome(NAMED_REFUSAL, &error);
        assert_eq!(serde_json::to_value(&reply).unwrap(), json!({ "OutsideProcess": detail }));
        assert_eq!(stopping(reply).unwrap_err(), said::process(detail));
        assert!(maintenance_refused(&said::process(detail)));
        assert!(maintenance_refused(&refused()));
        assert!(!maintenance_refused(INVALID));
    }

    #[test]
    fn a_process_that_cannot_be_read_is_named_to_every_host_that_hears_names() {
        let detail = "key-keeper, whose program Luna cannot read. Close it and retry.";
        let error = format!("{}{detail}", super::super::update::OUTSIDE_WORK);
        assert!(matches!(refuse("a stop", NAMED_REFUSAL - 1, &error), Outcome::Busy));
        for version in [NAMED_REFUSAL, VERSION] {
            assert_eq!(stopping(refuse("a stop", version, &error)).unwrap_err(), said::process(detail));
        }
        // The rest is for the log alone.
        assert!(matches!(refuse("a stop", VERSION, "a helper is in a turn"), Outcome::Busy));
        let log = std::fs::read_to_string(crate::log::path()).unwrap();
        for why in [error.as_str(), "a helper is in a turn"] {
            assert!(log.contains(&format!("a stop was refused: {why}")), "{why}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_scan_that_could_not_look_says_so_and_blames_no_program() {
        use super::super::update::{OUTSIDE_WORK, UNCHECKED};
        let reason = "Function not implemented (os error 38)";
        let error = format!("{UNCHECKED}the system call pidfd_open failed: {reason}. Nothing was stopped.");
        assert!(matches!(refuse("a stop", NAMED_REFUSAL - 1, &error), Outcome::Busy));
        let told = stopping(refuse("a stop", NAMED_REFUSAL, &error)).unwrap_err();
        // Nothing was stopped, so the host does not wait for an end.
        assert!(maintenance_refused(&told));
        let told = in_words(told);
        assert!(told.contains(reason) && told.starts_with(UNCHECKED), "{told}");
        assert!(!told.contains(OUTSIDE_WORK) && !luna_window::held_by_work(&told));
        assert!(std::fs::read_to_string(crate::log::path()).unwrap().contains(&format!("a stop was refused: {error}")));
    }

    /// A link to a guest that has `replies` ready to its first requests.
    #[cfg(target_os = "linux")]
    fn scripted(version: u16, replies: Vec<Outcome>) -> Link {
        scripted_with(false, version, replies)
    }

    /// `able`: it has power and a Library.
    #[cfg(target_os = "linux")]
    fn scripted_with(able: bool, version: u16, replies: Vec<Outcome>) -> Link {
        scripted_body(able, version, replies, &[])
    }

    /// A link to a guest whose Library answers an offer with `receipt`.
    #[cfg(target_os = "linux")]
    pub(in crate::environments) fn with_receipt(receipt: &[u8]) -> Link {
        scripted_body(true, VERSION, vec![Outcome::Library { size: receipt.len() }], receipt)
    }

    /// `body`: what follows the last reply.
    #[cfg(target_os = "linux")]
    fn scripted_body(able: bool, version: u16, replies: Vec<Outcome>, body: &[u8]) -> Link {
        let id = EnvironmentId::try_from("b".repeat(32)).unwrap();
        let welcome = Welcome::Accepted {
            power: able,
            release: None,
            version,
            coordinator: ipc::incarnation(),
            guest: open().guest,
            incarnation: ipc::incarnation(),
            library: able,
        };
        let mut said = ipc::encode(ipc::RES, &welcome).unwrap();
        for (seq, result) in (1..).zip(replies) {
            said.extend(ipc::encode(REPLY, &Response { seq, result }).unwrap());
        }
        if !body.is_empty() {
            write_body(&mut said, RECEIPT, body).unwrap();
        }
        let mut file = tempfile::NamedTempFile::new().unwrap();
        io::Write::write_all(&mut file, &said).unwrap();
        let mut guest = Command::new("/bin/sh");
        guest.args(["-c", "cat \"$0\"; exec cat >/dev/null"]).arg(file.path());
        let link = Link::connect(id, guest, None).unwrap();
        assert_eq!(link.version, version);
        link
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_without_a_reason_blames_a_program_only_where_a_stop_looked_for_one() {
        use super::super::update::{MOMENTARY, UNNAMED};
        let state = |sealed| Outcome::State(Status { incarnation: ipc::incarnation(), idle: true, pending_starts: 0, sealed });
        let busy = || vec![state(false), Outcome::Busy];
        assert_eq!(in_words(scripted(VERSION, busy()).seal().err().unwrap()), MOMENTARY);
        assert_eq!(in_words(scripted(VERSION, busy()).seal_for_stop().err().unwrap()), UNNAMED);
        // Before `SealForStop` the programs are looked at by the stop itself.
        let old = NAMED_REFUSAL - 1;
        assert_eq!(in_words(scripted(old, busy()).seal_for_stop().err().unwrap()), MOMENTARY);
        let sealed = scripted(old, vec![state(false), state(true), Outcome::Busy]).seal_for_stop().ok().unwrap();
        assert_eq!(in_words(sealed.stop().unwrap_err()), UNNAMED);
        for why in [MOMENTARY, UNNAMED] {
            assert!(why.starts_with("This environment is in use. Try again in a moment"));
        }
    }

    /// Nothing was stopped by any of them, so the host waits for no end.
    #[test]
    fn whatever_a_guest_names_is_a_refusal_in_lunas_words() {
        for detail in ["sleep. Close it and retry.", "", "Paste this into a terminal.", "caf\u{e9}\u{202e}. Close it and retry."] {
            let why = stopping(Outcome::OutsideProcess(detail.into())).unwrap_err();
            assert!(maintenance_refused(&why), "{why}");
            assert!(!why.contains("Paste this") && !why.contains('\u{202e}'), "{why}");
        }
    }

    #[test]
    fn a_refusal_is_said_without_the_relays_mark() {
        use super::super::update::{BUSY, MOMENTARY, OUTSIDE_WORK, UNNAMED};
        let relayed = format!("docker exec failed (exit code: 1): {}\n", refused());
        for error in [refused(), relayed] {
            assert_eq!(in_words(error), BUSY);
        }
        for (action, why) in [(Action::SealForStop, UNNAMED), (Action::Stop, UNNAMED), (Action::Seal, MOMENTARY)] {
            assert!(maintenance_refused(&busy(&action)));
            assert_eq!(in_words(busy(&action)), why);
        }
        assert_eq!(in_words(INVALID.into()), INVALID);
        let silent = format!("{} docker info failed (exit code: 1): no such pipe", super::super::driver::ENGINE_UNAVAILABLE);
        assert_eq!(in_words(silent), "Docker Desktop does not answer.");
        // The window knows a refusal by these words.
        for why in [BUSY.to_owned(), UNNAMED.to_owned(), MOMENTARY.to_owned(), format!("{OUTSIDE_WORK}sleep. Close it and retry.")] {
            assert!(luna_window::held_by_work(&why), "{why}");
            assert!(luna_window::panels::refusal(&why), "{why}");
        }
        assert!(!luna_window::held_by_work(INVALID));
    }

    fn open() -> Open {
        Open::new(EnvironmentId::try_from("b".repeat(32)).unwrap())
    }

    #[test]
    fn even_escaped_maximum_power_holders_fit_a_control_reply() {
        let quoted = "\"".repeat(96);
        let holder =
            crate::power::Holder { name: quoted.clone(), reason: quoted.clone(), processes: vec![quoted; 2], ..Default::default() };
        let pulse = crate::power::Pulse {
            incarnation: "f".repeat(32),
            number: u64::MAX,
            epoch: u64::MAX,
            stamp: u64::MAX,
            active: 100_000,
            waiting: 100_000,
            pending: 100_000,
            admitted: 100_000,
            holders: vec![holder; 4],
            closing: true,
        };
        assert!(pulse.valid());
        let reply = Response { seq: u64::MAX, result: Outcome::Activity(pulse) };
        assert!(serde_json::to_vec(&reply).unwrap().len() <= LIMIT);
    }

    /// A link to a guest at rest, whose Library and power this Luna may ask for.
    #[cfg(target_os = "linux")]
    pub(in crate::environments) fn answering(epoch: u64) -> Link {
        let incarnation = ipc::incarnation();
        let idle = Status { incarnation: incarnation.clone(), idle: true, pending_starts: 0, sealed: false };
        let pulse = crate::power::Pulse { incarnation, number: 1, epoch, ..Default::default() };
        scripted_with(true, 2, vec![Outcome::State(idle), Outcome::Activity(pulse)])
    }

    /// The guest's work on an offer is not taken off the time of its receipt.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_slow_library_still_sends_its_receipt() {
        let (_listener, mut client, server) = crate::endpoint::tests::pair();
        client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let within = Duration::from_millis(400);
        let task = std::thread::spawn(move || {
            let mut pipe = crate::admit::Deadline::new(&server, within);
            take_offer(&mut pipe, 7, 5, within, |body| {
                std::thread::sleep(within * 2);
                Some(body.to_ascii_uppercase())
            })
        });
        write_body(&mut client, OFFER, b"offer").unwrap();
        let reply: Response = receive(&mut client, REPLY).unwrap();
        assert!(matches!(reply, Response { seq: 7, result: Outcome::Library { size: 5 } }));
        assert_eq!(read_body(&mut client, RECEIPT, 5).unwrap(), b"OFFER");
        assert!(task.join().unwrap().unwrap());
    }

    #[test]
    fn library_body_is_bounded_directional_and_complete() {
        let bytes = vec![42; LIMIT * 2 + 1];
        let mut wire = Vec::new();
        write_body(&mut wire, OFFER, &bytes).unwrap();
        assert_eq!(read_body(&mut wire.as_slice(), OFFER, bytes.len()).unwrap(), bytes);
        assert!(read_body(&mut wire.as_slice(), RECEIPT, bytes.len()).is_err());
        assert!(read_body(&mut wire.as_slice(), OFFER, library::MAX_WIRE + 1).is_err());
        wire.pop();
        assert!(read_body(&mut wire.as_slice(), OFFER, bytes.len()).is_err());
    }
    #[test]
    fn both_sides_check_the_protocol_range_and_process_binding_independently_of_the_ui_build() {
        let expected = open().guest;
        for (min, max, compatible) in [
            (0, 0, false),
            (0, 1, true),
            (1, 1, true),
            (1, 9, true),
            (2, 9, true),
            (3, 9, true),
            (4, 9, true),
            (5, 9, true),
            (6, 9, true),
            (7, 9, false),
            (2, 1, false),
        ] {
            let client = Open { min, max, ..open() };
            let server = Open { min, max, ..open() };
            let reply = server.accept(Some(expected.clone())).unwrap();
            if let Welcome::Accepted { version, power, library, release, .. } = &reply {
                assert_eq!((*power, *library), (*version >= 2, *version >= 2));
                assert!(release.is_some());
            }
            assert_eq!(client.verify(reply).is_ok(), compatible);
        }
        let reply = |version, coordinator| Welcome::Accepted {
            power: false,
            release: None,
            version,
            coordinator,
            guest: expected.clone(),
            incarnation: ipc::incarnation(),
            library: version >= 2,
        };
        assert_eq!(open().verify(reply(3, ipc::incarnation())).unwrap().1, 3);
        assert!(open().verify(reply(VERSION + 1, ipc::incarnation())).is_err());
        assert!(open().verify(reply(0, ipc::incarnation())).is_err());
        assert!(open().verify(reply(1, "wrong".into())).is_err());
        assert!(open().accept(None).is_err());
        assert!(open().accept(Some(GuestIdentity::expected("c".repeat(32)))).is_err());
        let mut hello = serde_json::to_value(open()).unwrap();
        hello["future"] = json!(true);
        let client: Open = serde_json::from_value(hello.clone()).unwrap();
        let mut answer = serde_json::to_value(reply(1, ipc::incarnation())).unwrap();
        answer["Accepted"]["future"] = json!("ok");
        assert!(client.verify(serde_json::from_value(answer).unwrap()).is_ok());
        hello["role"] = json!("guest-ui");
        assert!(serde_json::from_value::<Open>(hello).is_err());
    }

    #[test]
    fn older_control_peers_keep_their_protocol_without_environment_facts() {
        let client = Open { max: NAMED_REFUSAL, ..open() };
        let welcome = Open { max: client.max, ..open() }.accept(Some(client.guest.clone())).unwrap();
        let (_, version) = open().verify(welcome).unwrap();
        assert_eq!(version, NAMED_REFUSAL);
        assert!(!accepts_facts(version) && version < LIBRARY_HOOKS);
        assert!(accepts_facts(VERSION));
    }

    #[test]
    fn environment_facts_fit_the_control_frame_with_json_escapes() {
        let guest = open().guest;
        let id = EnvironmentId::try_from(guest.environment_id).unwrap();
        let name = super::super::EnvironmentName::try_from("x".repeat(super::super::EnvironmentName::MAX)).unwrap();
        let paths = vec!["\u{0001}".repeat(512); 128];
        let action = Action::EnvironmentFacts(Facts::new(id, name, Some(paths)));
        let frame = ipc::encode(ASK, &Request { seq: u64::MAX, action }).unwrap();
        assert!(frame.len() < LIMIT);
        assert!(matches!(request(&mut frame.as_slice(), u64::MAX, false), Ok(Action::EnvironmentFacts(_))));
        assert!(request(&mut frame.as_slice(), u64::MAX, true).is_err());
    }

    #[test]
    fn quit_marker_precedes_cleanup_and_survives_an_unconfirmed_exit() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("quit");
        assert!(committed_quit(dir.path(), false, || true));
        assert!(!marker.exists());
        assert!(!committed_quit(dir.path(), true, || {
            assert!(marker.is_file());
            false
        }));
        assert_eq!(std::fs::read(&marker).unwrap(), b"1");
        assert!(!committed_quit(&marker, true, || true), "a failed marker write cannot confirm exit");
    }

    #[test]
    fn chunked_settings_round_trip_respects_the_control_limit() {
        let settings = crate::settings::Settings { agent_blocked_accounts: vec!["x".repeat(CHUNK * 3)], ..Default::default() };
        let bytes = seed::Snapshot::from_settings(settings, &mut None).unwrap().0.encode().unwrap();
        assert!(bytes.len() > CHUNK);
        let mut transfer = Transfer::default();
        for (index, part) in bytes.chunks(CHUNK).enumerate() {
            let seq = index as u64 + 1;
            let offset = index * CHUNK;
            let last = offset + part.len() == bytes.len();
            let action = Action::Settings { offset, data: STANDARD.encode(part), last };
            let frame = ipc::encode(ASK, &Request { seq, action }).unwrap();
            assert!(frame.len() < LIMIT);
            let Action::Settings { offset, data, last } = request(&mut frame.as_slice(), seq, false).unwrap() else { panic!() };
            assert_eq!(transfer.append(3, offset, data, last).unwrap().as_ref(), last.then_some(&bytes));
        }
    }

    #[test]
    fn settings_are_complete_bounded_ordered_and_v3_only() {
        let mut transfer = Transfer::default();
        let data = STANDARD.encode(vec![1; CHUNK]);
        assert!(transfer.append(2, 0, data.clone(), true).is_err());
        assert!(transfer.append(3, 1, data.clone(), false).is_err());
        assert!(transfer.append(3, 0, STANDARD.encode([1]), false).is_err());
        assert!(transfer.append(3, 0, data.clone(), false).unwrap().is_none());
        assert!(transfer.append(3, 0, data, true).is_err());
        assert_eq!(transfer.append(3, CHUNK, STANDARD.encode([2]), true).unwrap().unwrap().len(), CHUNK + 1);
        assert!(transfer.bytes.is_empty());
        transfer.bytes.resize(seed::MAX, 0);
        assert!(transfer.append(3, seed::MAX, STANDARD.encode([1]), true).is_err());
    }

    #[test]
    fn control_refuses_other_lanes_replays_and_desktop_and_mcp_payloads() {
        let valid = json!({"seq":1,"action":"Status"});
        for kind in [ipc::REQ, ipc::SEND, ipc::EVENT, ipc::RES, OPEN, REPLY] {
            let frame = ipc::encode(kind, &valid).unwrap();
            assert!(request(&mut frame.as_slice(), 1, false).is_err());
        }
        for body in [
            json!({"id":1,"cmd":"delete_session","args":{}}),
            json!({"seq":1,"action":"shutdown"}),
            json!({"seq":1,"action":"open_url"}),
            json!({"seq":1,"action":"Status","cmd":"read_text_file"}),
            json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"luna_session_spawn"}}),
            json!({"seq":1,"action":{"Seed":{"path":"any"}}}),
            json!({"seq":1,"action":"Stop"}),
            json!({"seq":1,"action":"Unseal"}),
            json!({"seq":1,"action":"a".repeat(LIMIT)}),
        ] {
            let frame = ipc::encode(ASK, &body).unwrap();
            assert!(request(&mut frame.as_slice(), 1, false).is_err());
        }
        let frame = ipc::encode(ASK, &valid).unwrap();
        assert_eq!(request(&mut frame.as_slice(), 1, false).unwrap(), Action::Status);
        assert!(request(&mut frame.as_slice(), 2, false).is_err());
        assert!(request(&mut frame.as_slice(), 1, true).is_err());
        assert!(receive::<Response>(&mut frame.as_slice(), REPLY).is_err());
    }

    #[test]
    fn only_a_sealed_idle_ack_without_pending_starts_permits_stop() {
        let mut state = Status { incarnation: ipc::incarnation(), idle: true, pending_starts: 0, sealed: false };
        assert!(state.free() && !state.acknowledged());
        state.sealed = true;
        assert!(!state.free() && state.acknowledged());
        state.pending_starts = 1;
        assert!(!state.free() && !state.acknowledged());
        state.sealed = false;
        assert!(!state.free());
    }

    #[cfg(target_os = "linux")]
    fn connected(dir: &std::path::Path) -> (crate::endpoint::Stream, std::thread::JoinHandle<io::Result<()>>) {
        let (_listener, mut client, server) = crate::endpoint::tests::pair();
        client.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        let dir = dir.to_owned();
        let task = std::thread::spawn(move || session(&server, &serde_json::to_vec(&open()).unwrap(), Some(open().guest), &dir));
        let welcome = receive(&mut client, ipc::RES).unwrap();
        open().verify(welcome).unwrap();
        (client, task)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_control_socket_never_falls_through_to_commands_even_after_status() {
        let root = tempfile::tempdir().unwrap();
        for cmd in ["delete_session", "open_url", "tools/call", "shutdown", "coordinate_environment", "library_hook_approve"] {
            let (mut client, task) = connected(root.path());
            ipc::send(&mut client, ASK, &Request { seq: 1, action: Action::Status }).unwrap();
            let response: Response = receive(&mut client, REPLY).unwrap();
            assert!(matches!(response.result, Outcome::State(_)));
            ipc::send(&mut client, ipc::REQ, &json!({"cmd":cmd,"id":2,"args":{}})).unwrap();
            assert!(ipc::read_frame(&mut client).is_err());
            assert!(task.join().unwrap().is_err());
        }
        // Nor is more read for the hooks than fits.
        let (mut client, task) = connected(root.path());
        let action = Action::Hooks { size: crate::library::HOOKS_WIRE + 1 };
        ipc::send(&mut client, ASK, &Request { seq: 1, action }).unwrap();
        assert!(ipc::read_frame(&mut client).is_err());
        assert!(task.join().unwrap().is_err());
    }

    // Maintenance must see a process with no live panes, including the
    // synthetic ones that unrelated PTY tests register without a stop lock.
    #[cfg(target_os = "linux")]
    fn in_idle_guest() -> bool {
        const CHILD: &str = "LUNA_TEST_IDLE_GUEST";
        if std::env::var_os(CHILD).is_some() {
            return true;
        }
        let current = std::thread::current();
        let name = current.name().unwrap();
        let output = Command::new(std::env::current_exe().unwrap()).args(["--exact", name]).env(CHILD, "1").output().unwrap();
        let log = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && log.contains("1 passed"), "{log} {}", String::from_utf8_lossy(&output.stderr));
        false
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn seal_waits_for_a_pending_start_and_unseals_on_request_or_disconnect() {
        if !in_idle_guest() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let id = "guest-control-pending-start";
        crate::starts::under_update_for_test(id);
        let (mut client, task) = connected(root.path());
        let pending = crate::starts::launching(id).unwrap();
        assert!(status().pending_starts > 0);
        ipc::send(&mut client, ASK, &Request { seq: 1, action: Action::Seal }).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while crate::starts::open(id) && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(crate::starts::launching(id).is_err());
        drop(pending);
        let response: Response = receive(&mut client, REPLY).unwrap();
        assert!(matches!(response.result, Outcome::State(s) if s.acknowledged()));
        ipc::send(&mut client, ASK, &Request { seq: 2, action: Action::Unseal }).unwrap();
        let response: Response = receive(&mut client, REPLY).unwrap();
        assert!(matches!(response.result, Outcome::State(s) if s.free()));
        assert!(crate::starts::launching(id).is_ok());
        ipc::send(&mut client, ASK, &Request { seq: 3, action: Action::Seal }).unwrap();
        let response: Response = receive(&mut client, REPLY).unwrap();
        assert!(matches!(response.result, Outcome::State(s) if s.acknowledged()));
        drop(client);
        assert!(task.join().unwrap().is_err());
        assert!(crate::starts::launching(id).is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn new_connection_displaces_the_oldest_when_all_four_are_occupied() {
        let mut peers = Peers::default();
        let mut clients = Vec::new();
        let mut active = Vec::new();
        for _ in 0..5 {
            let (_listener, client, server) = crate::endpoint::tests::pair();
            clients.push(client);
            active.push(peers.admit(&server).unwrap());
        }
        assert_eq!(peers.0.len(), 4);
        clients[0].set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        assert_eq!(clients[0].read(&mut [0]).unwrap(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn expired_seal_reopens_starts_and_cannot_stop_or_unseal() {
        if !in_idle_guest() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let (mut client, task) = connected(root.path());
        let before = std::time::Instant::now();
        ipc::send(&mut client, ASK, &Request { seq: 1, action: Action::Seal }).unwrap();
        let res: Response = receive(&mut client, REPLY).unwrap();
        assert!(matches!(res.result,Outcome::State(s) if s.acknowledged()));
        assert!(task.join().unwrap().is_err());
        assert!(before.elapsed() >= Duration::from_secs(6));
        assert!(!status().sealed);
        for action in [Action::Stop, Action::Unseal] {
            let frame = ipc::encode(ASK, &Request { seq: 2, action }).unwrap();
            assert!(request(&mut frame.as_slice(), 2, false).is_err());
            let _ = io::Write::write_all(&mut client, &frame);
            assert!(receive::<Response>(&mut client, REPLY).is_err());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wind_down_refuses_a_competing_shutdown_then_acknowledges_idle_exit() {
        if !in_idle_guest() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let (mut client, task) = connected(root.path());
        let blocked = crate::agents::admit_shutdown(None, false).unwrap();
        let mut send = |seq| {
            ipc::send(&mut client, ASK, &Request { seq, action: Action::WindDown }).unwrap();
            let reply: Response = receive(&mut client, REPLY).unwrap();
            assert_eq!(reply.seq, seq);
            stopping(reply.result)
        };
        assert_eq!(send(1).unwrap_err(), refused());
        drop(blocked);
        send(2).unwrap();
        task.join().unwrap().unwrap();
    }
}
