//! Private, directional host-to-guest protocol. A fresh pipe binds one
//! coordinator, one guest process and a strictly increasing request number.
//! The application build and the ordinary command protocol play no part.
use super::{hex, EnvironmentId};
use crate::{
    corelink::transport::Relay,
    ipc::{self, GuestIdentity},
};
use serde::{Deserialize, Serialize};
use std::io::{self, Read};
use std::process::{ChildStdin, ChildStdout, Command};
use std::time::Duration;

pub(crate) const OPEN: u8 = 6;
const ASK: u8 = 7;
const REPLY: u8 = 8;
const LIMIT: usize = 4096;
const VERSION: u16 = 1;
const REFRESH: &str = "The guest control protocol is incompatible. This environment needs Refresh.";
const INVALID: &str = "Invalid guest control response.";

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
    Accepted { version: u16, coordinator: String, guest: GuestIdentity, incarnation: String },
    Incompatible,
}

impl Open {
    fn new(id: EnvironmentId) -> Self {
        Self { role: Role::Control, min: VERSION, max: VERSION, coordinator: ipc::incarnation(), guest: GuestIdentity::expected(id.into()) }
    }

    #[cfg(any(test, target_os = "linux"))]
    fn accept(self, expected: Option<GuestIdentity>) -> io::Result<Welcome> {
        if expected.as_ref() != Some(&self.guest) || !hex(&self.coordinator, 32) {
            return Err(invalid());
        }
        Ok(if (self.min..=self.max).contains(&VERSION) {
            Welcome::Accepted { version: VERSION, coordinator: self.coordinator, guest: self.guest, incarnation: ipc::incarnation() }
        } else {
            Welcome::Incompatible
        })
    }

    fn verify(&self, welcome: Welcome) -> Result<String, String> {
        match welcome {
            Welcome::Accepted { version, coordinator, guest, incarnation }
                if (self.min..=self.max).contains(&version)
                    && self.coordinator == coordinator
                    && self.guest == guest
                    && hex(&incarnation, 32) =>
            {
                Ok(incarnation)
            }
            _ => Err(REFRESH.into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Action {
    Status,
    Seal,
    Unseal,
    Stop,
    WindDown,
    // Reserved operations have no payload or authority in this version.
    Activity,
    Closure,
    Library,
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
    Stopping,
    Busy,
    Unsupported,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, INVALID)
}

fn receive<T: serde::de::DeserializeOwned>(reader: &mut impl Read, expected: u8) -> io::Result<T> {
    let (kind, body) = ipc::read_frame_within(reader, LIMIT)?;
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

#[cfg(target_os = "linux")]
fn session(stream: &crate::endpoint::Stream, body: &[u8], expected: Option<GuestIdentity>, dir: &std::path::Path) -> io::Result<()> {
    use super::update::Maintenance;
    use crate::admit::Deadline;
    static PEERS: std::sync::LazyLock<std::sync::Mutex<Peers>> = std::sync::LazyLock::new(Default::default);
    let open: Open = serde_json::from_slice(body).map_err(|_| invalid())?;
    let welcome = open.accept(expected)?;
    let _peer =
        matches!(welcome, Welcome::Accepted { .. }).then(|| PEERS.lock().unwrap_or_else(|e| e.into_inner()).admit(stream)).transpose()?;
    let mut pipe = Deadline::new(stream, Duration::from_secs(3));
    ipc::send(&mut pipe, ipc::RES, &welcome)?;
    if matches!(welcome, Welcome::Incompatible) {
        return Ok(());
    }
    let mut seal = None;
    for seq in 1..=u64::MAX {
        pipe.extend(Duration::from_secs(if seal.is_some() { 6 } else { 18 }));
        let action = request(&mut pipe, seq, seal.is_some())?;
        let result = match action {
            Action::Status => Outcome::State(status()),
            Action::Seal => match Maintenance::take(dir) {
                Ok(held) => {
                    seal = Some(held);
                    Outcome::State(status())
                }
                Err(_) => Outcome::Busy,
            },
            Action::Unseal => {
                drop(seal.take());
                Outcome::State(status())
            }
            Action::Stop => match seal.take().ok_or_else(invalid)?.stop() {
                Ok(()) => Outcome::Stopping,
                Err(_) => Outcome::Busy,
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
            Action::Activity | Action::Closure | Action::Library | Action::Seed => Outcome::Unsupported,
        };
        pipe.extend(Duration::from_secs(2));
        ipc::send(&mut pipe, REPLY, &Response { seq, result })?;
        if action == Action::Stop {
            break;
        }
    }
    Ok(())
}

/// Only the host initiates exchanges. No guest frame is ever a command.
/// Drop closes and reaps this target's relay, including on a failed hello.
pub(super) struct Link {
    relay: Relay,
    reader: ChildStdout,
    writer: ChildStdin,
    incarnation: String,
    seq: u64,
}

impl Link {
    pub fn connect(id: EnvironmentId, command: Command, gate: Option<super::store::StoreLock>) -> Result<Self, String> {
        let (relay, reader, writer) = Relay::spawn(command).map_err(|e| e.to_string())?;
        drop(gate);
        let mut link = Self { relay, reader, writer, incarnation: String::new(), seq: 0 };
        let open = Open::new(id);
        let welcome = link.exchange(OPEN, &open, ipc::RES, 7)?;
        link.incarnation = open.verify(welcome)?;
        Ok(link)
    }

    fn exchange<T: serde::de::DeserializeOwned>(&mut self, kind: u8, value: &impl Serialize, expected: u8, secs: u64) -> Result<T, String> {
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
            let result = ipc::send(&mut self.writer, kind, value).and_then(|_| receive(&mut self.reader, expected));
            done.send(()).map_err(|_| "The guest control link timed out.")?;
            result.map_err(|_| INVALID.to_owned())
        })
    }

    fn ask(&mut self, action: Action) -> Result<Outcome, String> {
        self.seq = self.seq.checked_add(1).ok_or(INVALID)?;
        let req = Request { seq: self.seq, action };
        let response: Response = self.exchange(ASK, &req, REPLY, if action == Action::Seal { 9 } else { 6 })?;
        if response.seq != self.seq || matches!(&response.result, Outcome::State(s) if s.incarnation != self.incarnation) {
            return Err(INVALID.into());
        }
        Ok(response.result)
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

    pub fn seal(mut self) -> Result<Sealed, String> {
        if !self.status()?.free() {
            return Err(refused());
        }
        let sent = std::time::Instant::now();
        match self.ask(Action::Seal)? {
            Outcome::State(s) if s.acknowledged() => {}
            Outcome::State(_) => {
                let _ = self.ask(Action::Unseal);
                return Err(refused());
            }
            Outcome::Busy => return Err(refused()),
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
        stopping(self.0.ask(Action::Stop)?)
    }
}

fn stopping(outcome: Outcome) -> Result<(), String> {
    match outcome {
        Outcome::Stopping => Ok(()),
        Outcome::Busy => Err(refused()),
        _ => Err(INVALID.into()),
    }
}

fn refused() -> String {
    format!("luna relay: maintenance refused: {}", super::update::BUSY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn open() -> Open {
        Open::new(EnvironmentId::try_from("b".repeat(32)).unwrap())
    }

    #[test]
    fn both_sides_check_the_protocol_range_and_process_binding_independently_of_the_ui_build() {
        let expected = open().guest;
        for (min, max, compatible) in [(0, 0, false), (0, 1, true), (1, 1, true), (1, 9, true), (2, 9, false), (2, 1, false)] {
            let client = Open { min, max, ..open() };
            let server = Open { min, max, ..open() };
            let reply = server.accept(Some(expected.clone())).unwrap();
            assert_eq!(client.verify(reply).is_ok(), compatible);
        }
        let reply =
            |version, coordinator| Welcome::Accepted { version, coordinator, guest: expected.clone(), incarnation: ipc::incarnation() };
        assert!(open().verify(reply(2, ipc::incarnation())).is_err());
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
        for cmd in ["delete_session", "open_url", "tools/call", "shutdown", "coordinate_environment"] {
            let (mut client, task) = connected(root.path());
            ipc::send(&mut client, ASK, &Request { seq: 1, action: Action::Status }).unwrap();
            let response: Response = receive(&mut client, REPLY).unwrap();
            assert!(matches!(response.result, Outcome::State(_)));
            ipc::send(&mut client, ipc::REQ, &json!({"cmd":cmd,"id":2,"args":{}})).unwrap();
            assert!(ipc::read_frame(&mut client).is_err());
            assert!(task.join().unwrap().is_err());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn seal_waits_for_a_pending_start_and_unseals_on_request_or_disconnect() {
        let _turn = crate::agents::stops_for_test();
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
        let _turn = crate::agents::stops_for_test();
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
            let _ = ipc::send(&mut client, ASK, &Request { seq: 2, action });
            assert!(receive::<Response>(&mut client, REPLY).is_err());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wind_down_refuses_a_competing_shutdown_then_acknowledges_idle_exit() {
        let _turn = crate::agents::stops_for_test();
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
