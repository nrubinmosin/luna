//! The wire between the window and the core (coreproc.rs, corelink.rs).
//!
//! The core's own endpoint (endpoint/): a named pipe on Windows, a Unix socket
//! elsewhere, that only this user's unconfined processes are let into
//! (peer.rs). There is no token: what the OS says of the process that
//! connected is the key, and nothing on disk is.
//!
//! A frame is `u32 length (LE) | u8 kind | payload`, the payload JSON. The
//! first request on every connection is `hello`; its answer says which build
//! the core is, and a window never works with a core of another build.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::path::PathBuf;

/// Bumped when a frame, the hello or the discovery file changes shape. The
/// rest of the protocol may change freely: a window only talks on with a core
/// of its own build. 2: the endpoint by OS identity, no token anywhere; 1 was
/// loopback TCP and a token in `core.json` (corelink/v1.rs).
pub const PROTO: u32 = 2;
/// Room for a session's whole scrollback in one frame, and no more.
pub(crate) const MAX_FRAME: usize = 8 << 20;

/// Window → core, answered by a RES with the same id.
pub const REQ: u8 = 1;
pub const RES: u8 = 2;
/// Core → window: what the core's `emit::to_ui` sends, passed on to the page.
pub const EVENT: u8 = 3;
/// Window → core, never answered: keystrokes, resizes and the window's
/// light or dark, which must come in the order they were made and are worth
/// nothing late.
pub const SEND: u8 = 5;
/// Acknowledgment only on the dedicated tray Quit connection, after
/// the native core has frozen new work. Never an ordinary request.
pub(crate) const QUIT_FLUSHED: u8 = 11;
pub(crate) const QUIT_ROLE: &str = "ui-quit";
pub(crate) const LOCAL_QUIT_ONLY: &str = "Only local shutdown is available on this connection.";

#[derive(Serialize, Deserialize)]
pub struct Req {
    pub id: u64,
    pub cmd: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
pub struct Res {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Event {
    pub event: String,
    pub payload: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub proto: u32,
    /// `ui` for the window that stays connected, `ctl` for a one-off command.
    pub role: String,
    /// The window's build, as the core it would start says its own
    /// (`Welcome::fingerprint`): a window of the core's own build coming while
    /// an update's stop stands says no install came (agents `window_came`).
    /// None from a window older than the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// The window's version (`CARGO_PKG_VERSION`): with another build's
    /// fingerprint and a newer version, it is let stop a core held for an
    /// update, as the window that update installs (agents `newer_build`).
    /// None from a window older than the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest: Option<GuestIdentity>,
}

/// Separate negotiation for an inspected Docker target. Native v2 and legacy
/// windows do not send or require this extension.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GuestIdentity {
    pub revision: u32,
    pub environment_id: String,
    pub flavor: String,
    pub platform: String,
}

impl GuestIdentity {
    pub fn expected(environment_id: String) -> Self {
        Self { revision: 1, environment_id, flavor: crate::environments::FLAVOR.into(), platform: crate::environments::PLATFORM.into() }
    }

    pub(crate) fn of_this_process() -> Option<Self> {
        crate::core_volume::root()?;
        let id = crate::environments::EnvironmentId::try_from(std::env::var(crate::environments::GUEST_ENV).ok()?).ok()?;
        Some(Self::expected(id.into()))
    }

    pub fn accepts(&self, welcome: &Welcome) -> bool {
        welcome.guest.as_ref() == Some(self) && welcome.version == env!("CARGO_PKG_VERSION") && welcome.fingerprint == env!("LUNA_CORE_FP")
    }
}

/// Who the core is: the answer to `hello` and to `info`.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Welcome {
    #[serde(default)]
    pub incarnation: Option<String>,
    pub pid: u32,
    pub version: String,
    pub build: String,
    pub fingerprint: String,
    /// Epoch ms.
    pub started: u64,
    /// Sessions running in it, background helpers in a turn among them: a
    /// core of another build with none is replaced without a word, one with
    /// some only when the user says so. Absent from a core older than
    /// sessions in the core, which has none.
    #[serde(default)]
    pub sessions: usize,
    /// Of `sessions`, the helpers between turns counted only for what their
    /// turns left running (`background::running_counts`): no pane and no turn
    /// in them, so a window of another build replaces the core all the same
    /// (corelink.rs `verdict`), its going ending those jobs. Absent from a core
    /// older than the count, which reads as none of them so.
    #[serde(default)]
    pub left_only: usize,
    /// Its sessions were stopped for an update that has been neither called
    /// off nor lapsed (agents/persist.rs `Stop::Update`): what lets a window of
    /// a newer version take itself for that update and replace a core with
    /// `left_only` sessions (corelink.rs `verdict`). Absent from a core older
    /// than the word, which reads as not so.
    #[serde(default)]
    pub stopped_for_update: bool,
    /// Why this core starts no session or helper: it runs as administrator
    /// (elevation.rs). Absent from a core that does, and from one older than
    /// the check, whose elevation the window reads from its token instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest: Option<GuestIdentity>,
    /// The guest's namespace probe, when it returned a definite result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_sandbox_available: Option<bool>,
    #[serde(default)]
    pub maintenance: u32,
    #[serde(default)]
    pub environment_work: bool,
}

/// One random value for discovery and every hello and info response.
/// The kernel boot ID can be common to many guest processes.
pub(crate) fn incarnation() -> String {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| crate::secret::random_hex(16)).clone()
}

impl Welcome {
    pub fn has_incarnation(&self) -> bool {
        self.incarnation.as_ref().is_some_and(|s| s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    }

    pub fn of_this_process(started: u64) -> Welcome {
        let (helpers, left_only) = crate::background::running_counts();
        Welcome {
            incarnation: Some(incarnation()),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").into(),
            build: env!("LUNA_BUILD").into(),
            fingerprint: env!("LUNA_CORE_FP").into(),
            started,
            sessions: crate::pty::manager().live_count() + helpers,
            left_only,
            stopped_for_update: crate::agents::stopped_for_update(),
            refused: crate::elevation::refusal().map(String::from),
            guest: GuestIdentity::of_this_process(),
            codex_sandbox_available: crate::codex::environment::availability(),
            environment_work: crate::environments::coordinator::busy(),
            maintenance: crate::core_volume::root().map_or(0, |_| crate::environments::update::MAINTENANCE_VERSION),
        }
    }
}

/// Where to find the running core, written by it once it listens: which
/// process it is and the name of its endpoint. Nothing in it lets anyone in;
/// a window checks that the endpoint's server is this pid before it speaks.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    #[serde(default)]
    pub incarnation: Option<String>,
    pub pid: u32,
    /// The core process's creation time, epoch ms: after a reboot the pid is
    /// often some other program's, and only this tells the two apart without
    /// a connect that has to time out.
    pub created_ms: u64,
    /// The relay requires a boot-scoped Linux process start count for a live
    /// endpoint. Older discovery is still readable by the native window.
    #[cfg(target_os = "linux")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ticks: Option<u64>,
    #[cfg(target_os = "linux")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_id: Option<String>,
    pub proto: u32,
    /// The endpoint's name (endpoint.rs `fresh_name`).
    pub endpoint: String,
}

/// What a core of protocol 1 (Luna 0.11 and before) wrote: a loopback port
/// and the token every command needed. Read, never written: a window uses it
/// only to ask that core how many sessions it runs and to stop it
/// (corelink/v1.rs).
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LegacyDiscovery {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    #[serde(default)]
    pub created_ms: u64,
}

/// The core a `core.json` names, by the protocol it speaks.
#[derive(Clone)]
pub enum Found {
    Current(Discovery),
    V1(LegacyDiscovery),
}

impl Found {
    /// A discovery file's contents: one with a token is a protocol-1 core's.
    pub fn parse(bytes: &[u8]) -> Option<Found> {
        let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        if value.get("token").is_some() {
            return serde_json::from_value(value).ok().map(Found::V1);
        }
        serde_json::from_value(value).ok().map(Found::Current)
    }

    pub fn pid(&self) -> u32 {
        match self {
            Found::Current(d) => d.pid,
            Found::V1(d) => d.pid,
        }
    }

    fn created_ms(&self) -> u64 {
        match self {
            Found::Current(d) => d.created_ms,
            Found::V1(d) => d.created_ms,
        }
    }

    /// Whether the core this names is still the process running under its pid.
    pub fn running(&self) -> bool {
        let (pid, created) = (self.pid(), self.created_ms());
        crate::procs::alive(pid) && (created == 0 || crate::procs::created_ms(pid).is_none_or(|c| c == created))
    }
}

/// `<data>/core/`: the discovery file, the lock that keeps the core single,
/// and on Windows the copies of the exe the core runs from.
pub fn core_dir() -> PathBuf {
    crate::paths::data_dir().join("core")
}

/// Keep the 16-hex directory shape recognized by the old-copy sweep.
/// A window-only update can keep a running native core, but the next
/// launch must run the version that provisions this window's Linux exe.
pub(crate) fn copy_key() -> String {
    copy_key_for(env!("CARGO_PKG_VERSION"), crate::environments::image::environments_enabled())
}

fn copy_key_for(version: &str, docker: bool) -> String {
    use sha2::{Digest, Sha256};
    let fingerprint = env!("LUNA_CORE_FP");
    if docker {
        format!("{:x}", Sha256::digest(format!("{fingerprint}:{version}")))[..16].to_owned()
    } else {
        fingerprint.to_owned()
    }
}

#[test]
fn docker_core_copy_tracks_the_release_even_with_the_same_fingerprint() {
    assert_ne!(copy_key_for("1.0.0", true), copy_key_for("1.0.1", true));
    assert_eq!(copy_key_for("1.0.1", true).len(), 16);
    assert_eq!(copy_key_for("1.0.0", false), env!("LUNA_CORE_FP"));
}

pub(crate) fn prepare_core_dir() -> io::Result<PathBuf> {
    static CORE_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
    made_once(&CORE_DIR, make_core_dir)
}

/// `prepare_core_dir`, made private once more where it was already.
pub(crate) fn make_core_dir() -> io::Result<PathBuf> {
    let dir = core_dir();
    crate::secret::private_dir(&dir).map(|()| dir)
}

/// What `make` made, once it has. A failure may pass, and is tried again.
fn made_once(made: &std::sync::Mutex<Option<PathBuf>>, make: impl FnOnce() -> io::Result<PathBuf>) -> io::Result<PathBuf> {
    let mut made = made.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = &*made {
        return Ok(dir.clone());
    }
    Ok(made.insert(make()?).clone())
}

#[test]
fn a_core_folder_that_failed_once_is_tried_again() {
    let made = std::sync::Mutex::new(None);
    assert!(made_once(&made, || Err(io::ErrorKind::PermissionDenied.into())).is_err());
    assert_eq!(made_once(&made, || Ok("core".into())).unwrap(), PathBuf::from("core"));
    assert_eq!(made_once(&made, || panic!("made already")).unwrap(), PathBuf::from("core"));
}

pub fn discovery_file() -> PathBuf {
    core_dir().join("core.json")
}

pub fn read_frame(r: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    read_frame_within(r, MAX_FRAME)
}

/// A frame of at most `max` bytes, refused before its payload is read.
pub fn read_frame_within(r: &mut impl Read, max: usize) -> io::Result<(u8, Vec<u8>)> {
    read_next_frame_within(r, max)?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}

/// A stream can end between frames. A partial header or body is a fault.
pub(crate) fn read_next_frame(r: &mut impl Read) -> io::Result<Option<(u8, Vec<u8>)>> {
    read_next_frame_within(r, MAX_FRAME)
}

pub(crate) fn read_next_frame_within(r: &mut impl Read, max: usize) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0u8; 5];
    loop {
        match r.read(&mut head) {
            Ok(0) => return Ok(None),
            Ok(n) => {
                r.read_exact(&mut head[n..])?;
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if len > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    Ok(Some((head[4], payload)))
}

#[test]
fn between_frames_is_orderly_but_partial_frames_are_errors() {
    let frame = encode(REQ, &"test").unwrap();
    assert!(read_next_frame(&mut &[][..]).unwrap().is_none());
    for n in 1..frame.len() {
        assert_eq!(read_next_frame(&mut &frame[..n]).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }
    let mut stream = frame.as_slice();
    assert_eq!(read_next_frame(&mut stream).unwrap().unwrap().0, REQ);
    assert!(read_next_frame(&mut stream).unwrap().is_none());
}

pub fn send<T: Serialize>(w: &mut impl Write, kind: u8, msg: &T) -> io::Result<()> {
    w.write_all(&encode(kind, msg)?)?;
    w.flush()
}

/// A whole frame as bytes, for a writer that queues frames rather than
/// writing them where they are made.
pub fn encode<T: Serialize>(kind: u8, msg: &T) -> io::Result<Vec<u8>> {
    let payload = serde_json::to_vec(msg).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    if payload.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame too large"));
    }
    let mut buf = Vec::with_capacity(5 + payload.len());
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.push(kind);
    buf.extend_from_slice(&payload);
    Ok(buf)
}

pub fn recv<T: DeserializeOwned>(r: &mut impl Read, want: u8) -> io::Result<T> {
    let (kind, payload) = read_frame(r)?;
    if kind != want {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("frame of kind {kind}, wanted {want}")));
    }
    serde_json::from_slice(&payload).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_refuse_the_oversized() {
        let mut buf = Vec::new();
        send(&mut buf, REQ, &Req { id: 7, cmd: "info".into(), args: serde_json::json!({ "a": 1 }) }).unwrap();
        send(&mut buf, RES, &serde_json::json!({})).unwrap();
        let mut r = io::Cursor::new(buf);
        let req: Req = recv(&mut r, REQ).unwrap();
        assert_eq!((req.id, req.cmd.as_str(), req.args["a"].as_i64()), (7, "info", Some(1)));
        assert!(recv::<Req>(&mut r, REQ).is_err(), "a response is not a request");

        let mut big = io::Cursor::new([((MAX_FRAME + 1) as u32).to_le_bytes().to_vec(), vec![REQ]].concat());
        assert!(read_frame(&mut big).is_err());
    }

    /// What a core writes for anyone of this user's to read holds nothing
    /// that lets them in: no token, no port, nothing but which process it is
    /// and where it listens. A field added here is a decision, not a detail.
    #[test]
    fn discovery_carries_no_credential() {
        let d = Discovery {
            incarnation: Some(incarnation()),
            pid: 42,
            created_ms: 7,
            #[cfg(target_os = "linux")]
            start_ticks: None,
            #[cfg(target_os = "linux")]
            boot_id: None,
            proto: PROTO,
            endpoint: crate::endpoint::fresh_name(),
        };
        let written: serde_json::Value = serde_json::to_value(&d).unwrap();
        let keys: Vec<&str> = written.as_object().unwrap().keys().map(String::as_str).collect();
        let welcome = Welcome::of_this_process(1);
        assert!(welcome.has_incarnation());
        assert_eq!(welcome.incarnation, d.incarnation);
        assert_eq!(keys, ["incarnation", "pid", "createdMs", "proto", "endpoint"]);
        let text = serde_json::to_string(&d).unwrap();
        assert!(!text.contains("token") && !text.contains("port"), "{text}");
        // And it reads back as what it is.
        assert!(matches!(Found::parse(text.as_bytes()), Some(Found::Current(back)) if back == d));
    }

    /// A protocol-1 core's file, as Luna 0.11.0 wrote it, reads as one; a
    /// file of neither shape reads as nothing.
    #[test]
    fn a_protocol_1_core_is_told_apart_by_its_token() {
        let v1 = br#"{"pid":19344,"port":49846,"token":"00ff","createdMs":1794198535413}"#;
        match Found::parse(v1) {
            Some(Found::V1(d)) => assert_eq!((d.pid, d.port, d.token.as_str(), d.created_ms), (19344, 49846, "00ff", 1794198535413)),
            _ => panic!("not read as a protocol-1 core"),
        }
        assert!(Found::parse(br#"{"pid":1}"#).is_none());
        assert!(Found::parse(br#"{"pid":1,"port":2,"createdMs":3}"#).is_none());
        assert!(Found::parse(b"not json").is_none());
    }
}
