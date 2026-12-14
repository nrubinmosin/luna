//! A guest attachment never consults native core discovery. The owned
//! container is chosen on the host. Its report is a consistency check,
//! not evidence of ownership or permission to operate on the desktop.

use super::transport::{AttachError, Relay, RelayStop};
use super::{answer_to, passes, submit, Conn, LinkState, LINK_WAIT};
use crate::corecmd::Lane;
use crate::environments::{driver::Driver, EnvironmentId};
use crate::ipc::{self, Event, GuestIdentity, Req};
use luna_window::identity::{Binding, Target};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HELLO_WAIT: Duration = Duration::from_secs(22);
const MAX_EVENT: usize = 512 * 1024;
const MAX_OUTPUT: usize = luna_window::guest_wire::PTY_PIECE_MAX;
pub(crate) static GUEST_PREPARE: Mutex<()> = Mutex::new(());

struct Slot {
    active: bool,
    state: LinkState,
    conn: Option<Arc<Conn>>,
    relay: Option<RelayStop>,
}

impl Slot {
    /// Hold the slot through enqueue. A sender cannot follow a reconnect
    /// between the host's check and handing over the frame.
    fn connection(&self, origin: &Binding) -> Result<&Arc<Conn>, String> {
        let conn = self.conn.as_ref().filter(|c| !c.ended()).ok_or("the environment core is not connected")?;
        if !self.active
            || Some(self.state.revision) != origin.revision
            || conn.target != origin.target
            || conn.incarnation.is_none()
            || conn.incarnation != origin.incarnation
        {
            return Err("the core attachment changed".into());
        }
        Ok(conn)
    }
}

type Deliver = dyn Fn(u64, &str, Value, usize) -> bool + Send + Sync;

pub(crate) struct GuestLink {
    id: EnvironmentId,
    slot: Mutex<Slot>,
}

impl GuestLink {
    pub(crate) fn new(id: EnvironmentId) -> Arc<Self> {
        Arc::new(Self {
            id,
            slot: Mutex::new(Slot { active: true, state: LinkState { state: "starting", ..Default::default() }, conn: None, relay: None }),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn state(&self) -> LinkState {
        self.lock().state.clone()
    }

    pub(crate) fn binding(&self, generation: u64) -> Binding {
        let slot = self.lock();
        let conn = slot.conn.as_ref().filter(|c| !c.ended());
        Binding {
            target: Target::Docker(self.id.clone()),
            generation,
            epoch: 0,
            revision: slot.active.then_some(slot.state.revision),
            incarnation: conn.and_then(|c| c.incarnation.clone()),
        }
    }

    pub(crate) fn is_current(&self, revision: u64) -> bool {
        let slot = self.lock();
        slot.active && slot.state.revision == revision && slot.conn.as_ref().is_none_or(|c| !c.ended())
    }

    pub(crate) fn close(&self) {
        let (conn, relay) = {
            let mut slot = self.lock();
            slot.active = false;
            (slot.conn.take(), slot.relay.take())
        };
        if let Some(conn) = conn {
            conn.close();
        }
        if let Some(relay) = relay {
            relay.close();
        }
    }

    pub(crate) fn start(self: Arc<Self>, generation: u64, inbox: luna_window::Mailbox, deliver: Arc<Deliver>) {
        std::thread::spawn(move || {
            // Retry a lost connection once. If it cannot be made again,
            // Settings offers Attach. A failed hello is never retried here.
            for attempt in 0..2 {
                if attempt > 0 && !self.publish(LinkState { state: "starting", ..Default::default() }, None, &*deliver) {
                    return;
                }
                if !self.lock().active {
                    return;
                }
                let attached = self.attach();
                let (relay, mut reader, writer, welcome) = match attached {
                    Ok(attached) => attached,
                    Err(error) => {
                        let state = match error {
                            AttachError::Mismatch(core) => LinkState {
                                state: "mismatch",
                                core: Some(*core),
                                error: Some("The environment's Luna core does not match this app. Its sessions were left running.".into()),
                                ..Default::default()
                            },
                            AttachError::Unavailable(why) => LinkState { state: "down", error: Some(why), ..Default::default() },
                        };
                        self.publish(state, None, &*deliver);
                        return;
                    }
                };
                // There is no host CoreId on a guest connection.
                let conn = Conn::on_target(writer, super::OUT_MAX, None, Target::Docker(self.id.clone()), welcome.incarnation.clone());
                let stop = relay.stop();
                *conn.close.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(move || stop.close()));
                if !self.publish(LinkState { state: "up", core: Some(welcome), ..Default::default() }, Some(&conn), &*deliver) {
                    return;
                }
                #[cfg(all(luna_test, windows))]
                if attempt == 0 && std::env::var_os("LUNA_TEST_ENVIRONMENT_FAULT").is_some() {
                    let stop = relay.stop();
                    std::thread::spawn(move || {
                        let deadline = Instant::now() + Duration::from_secs(600);
                        while Instant::now() < deadline && stop.open() {
                            if test_fault() == "drop" {
                                stop.close();
                                crate::log::info("environment-test", "closed selected relay fixture");
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    });
                }
                self.read_events(&mut reader, &conn, generation, &inbox, &*deliver);
                conn.close();
                drop(relay);
            }
            self.publish(
                LinkState {
                    state: "down",
                    error: Some("The Docker relay ended. Select Attach to reconnect.".into()),
                    ..Default::default()
                },
                None,
                &*deliver,
            );
        });
    }

    fn read_events(&self, reader: &mut impl Read, conn: &Conn, generation: u64, inbox: &luna_window::Mailbox, deliver: &Deliver) {
        // Detach and writer failure can clear the live binding before EOF.
        let origin = self.binding(generation);
        let Some(revision) = origin.revision else { return };
        read(reader, conn, &self.id, revision, deliver);
        inbox.retire(&origin);
    }

    fn attach(&self) -> Result<(Relay, std::process::ChildStdout, std::process::ChildStdin, ipc::Welcome), AttachError> {
        #[cfg(all(luna_test, windows))]
        let fault = test_fault();
        #[cfg(all(luna_test, windows))]
        if fault == "absent" {
            return Err(AttachError::Unavailable("Docker Desktop is unavailable (test fixture)".into()));
        }
        let prepare = GUEST_PREPARE.lock().unwrap_or_else(|e| e.into_inner());
        if !self.lock().active {
            return Err(AttachError::Unavailable("the environment was detached".into()));
        }
        let driver = Driver::new().map_err(AttachError::Unavailable)?;
        driver.ensure_running(&self.id, || self.admit_start()).map_err(AttachError::Unavailable)?;
        #[cfg(all(luna_test, windows))]
        let wait = if matches!(fault.as_str(), "slow" | "eof") { Duration::from_secs(2) } else { HELLO_WAIT };
        #[cfg(not(all(luna_test, windows)))]
        let wait = HELLO_WAIT;
        let launch = |command| {
            // Docker inspection is outside this lock. Selecting This PC
            // can cancel it without waiting, and no late child can start.
            let mut slot = self.lock();
            if !slot.active {
                return Err("the environment was detached".into());
            }
            let (owner, reader, writer) = Relay::spawn(command).map_err(|e| e.to_string())?;
            slot.relay = Some(owner.stop());
            Ok((owner, reader, writer))
        };
        #[cfg(all(luna_test, windows))]
        let started = match fault.as_str() {
            "slow" | "cancel" | "eof" => driver.fixture_relay(&self.id, fault != "eof").and_then(launch),
            _ => driver.relay_command(&self.id).start(launch),
        };
        #[cfg(not(all(luna_test, windows)))]
        let started = driver.relay_command(&self.id).start(launch);
        let (mut owner, reader, writer) = started.map_err(AttachError::Unavailable)?;
        drop(prepare);
        let (reader, writer, welcome) = owner.hello(reader, writer, GuestIdentity::expected(self.id.clone().into()), wait)?;
        Ok((owner, reader, writer, welcome))
    }

    pub(crate) fn admit_start(&self) -> Result<impl Sized + '_, String> {
        let slot = self.lock();
        if slot.active {
            Ok(slot)
        } else {
            Err("the environment was detached".into())
        }
    }

    fn publish(&self, mut state: LinkState, conn: Option<&Arc<Conn>>, deliver: &Deliver) -> bool {
        {
            let mut slot = self.lock();
            if !slot.active {
                return false;
            }
            state.revision = slot.state.revision + 1;
            slot.state = state.clone();
            slot.conn = conn.cloned();
        }
        let revision = state.revision;
        deliver(revision, luna_window::event::CORE_STATE, serde_json::to_value(state).unwrap_or_default(), 4096)
    }

    pub(crate) fn request(&self, origin: &Binding, cmd: String, mut args: Value, within: Option<Duration>) -> Result<Value, String> {
        passes(&cmd, Lane::Call)?;
        let within = within.unwrap_or(LINK_WAIT);
        let started = Instant::now();
        let (conn, requested) = {
            let slot = self.lock();
            if cmd == "docker_guard_answer" {
                let expected = args.as_object_mut().and_then(|obj| obj.remove("expectedRelayRevision"));
                if expected.and_then(|v| v.as_u64()) != Some(slot.state.revision) || args["environment"].as_str() != Some(self.id.as_str())
                {
                    return Err("The Docker approval belongs to a different core attachment.".into());
                }
            }
            let conn = slot.connection(origin)?.clone();
            let asked = submit(&conn, cmd.clone(), args)?;
            (conn, asked)
        };
        let value = answer_to(&conn, requested, Some(within.saturating_sub(started.elapsed())))?;
        if !self.lock().conn.as_ref().is_some_and(|active| Arc::ptr_eq(active, &conn)) || conn.ended() {
            return Err("the core attachment changed".into());
        }
        if !luna_window::guest_wire::valid_reply(&cmd, &value) {
            return Err(format!("invalid reply to {cmd} from the environment core"));
        }
        Ok(value)
    }

    pub(crate) fn send(&self, origin: &Binding, cmd: String, args: Value) -> Result<(), String> {
        passes(&cmd, Lane::Send)?;
        let slot = self.lock();
        let conn = slot.connection(origin)?;
        let frame = ipc::encode(ipc::SEND, &Req { id: 0, cmd, args }).map_err(|e| e.to_string())?;
        conn.send(frame)
    }
}

#[cfg(all(luna_test, windows))]
fn test_fault() -> String {
    let Some(file) = std::env::var_os("LUNA_TEST_ENVIRONMENT_FAULT") else { return String::new() };
    let Ok(file) = std::fs::File::open(file) else { return String::new() };
    let mut fault = String::new();
    let _ = file.take(32).read_to_string(&mut fault);
    fault.trim().to_owned()
}

fn read(reader: &mut impl Read, conn: &Conn, environment: &EnvironmentId, revision: u64, deliver: &Deliver) {
    while let Ok((kind, bytes)) = ipc::read_frame(reader) {
        match kind {
            ipc::EVENT if bytes.len() <= MAX_EVENT => {
                let Ok(mut event) = serde_json::from_slice::<Event>(&bytes) else { break };
                // Only the inspected relay can name an origin. Never pass
                // through a second routing label from the payload.
                if ["target", "targetId", "environmentId"].iter().any(|key| event.payload.get(key).is_some())
                    || event.payload.get("environment").is_some_and(|id| id.as_str() != Some(environment.as_str()))
                {
                    continue;
                }
                if !luna_window::guest_wire::valid_event(&event.event, &event.payload, MAX_OUTPUT) {
                    // Power events and a few other local events are also
                    // emitted by an ordinary guest core. Ignore them all.
                    continue;
                }
                if event.event == luna_window::event::DOCKER_GUARD_ASK {
                    if event.payload["environment"].as_str() != Some(environment.as_str()) {
                        continue;
                    }
                    event.payload["relayRevision"] = revision.into();
                }
                luna_window::status::event::stamp(&event.event, &mut event.payload, revision);
                if !deliver(revision, &event.event, event.payload, bytes.len()) {
                    break;
                }
            }
            ipc::RES => {
                let Ok(res) = serde_json::from_slice::<Response>(&bytes) else { break };
                if res.id < 10 || res.id >= super::NEXT_ID.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let result = match (res.ok, res.err) {
                    (None, Some(err)) if err.len() <= 4096 => Err(err),
                    (Some(ok), None) => Ok(ok),
                    _ => break,
                };
                let mut pending = conn.pending.lock().unwrap_or_else(|e| e.into_inner());
                let Some(pending) = pending.as_mut() else { break };
                // Expired answers have no recipient. IDs are never reused.
                let Some(tx) = pending.remove(&conn.key(res.id)) else { continue };
                let _ = tx.send(result);
            }
            _ => break,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    id: u64,
    #[serde(default, deserialize_with = "present")]
    ok: Option<Value>,
    err: Option<String>,
}

fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link() -> Arc<GuestLink> {
        GuestLink::new(EnvironmentId::try_from("0".repeat(32)).unwrap())
    }

    #[test]
    fn a_reused_revision_cannot_hide_a_different_incarnation_or_target() {
        let link = link();
        let conn = guest_connection(&link);
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, Some(&conn), &|_, _, _, _| true));
        let origin = link.binding(1);
        assert!(link.lock().connection(&origin).is_ok());
        assert!(link.lock().connection(&Binding { incarnation: Some("f".repeat(32)), ..origin.clone() }).is_err());
        assert!(link.lock().connection(&Binding { target: Target::ThisPc, ..origin }).is_err());
        link.close();
    }

    fn guest_connection(link: &GuestLink) -> Arc<Conn> {
        Conn::on_target(std::io::sink(), super::super::OUT_MAX, None, Target::Docker(link.id.clone()), Some("a".repeat(32)))
    }

    #[test]
    fn guest_eof_releases_a_full_inbox_before_retry() {
        let guest = link();
        let (mailbox, _inbox) = luna_window::mailbox();
        let frame =
            ipc::encode(ipc::EVENT, &Event { event: luna_window::event::PTY_EXIT.into(), payload: serde_json::json!({"id":"same"}) })
                .unwrap();
        for count in [256, 1] {
            let conn = guest_connection(&guest);
            assert!(guest.publish(LinkState { state: "up", ..Default::default() }, Some(&conn), &|_, _, _, _| true));
            let origin = guest.binding(1);
            let inbox = mailbox.clone();
            let frames = frame.repeat(count);
            let mut stream = frames.as_slice();
            guest.read_events(&mut stream, &conn, 1, &mailbox, &move |_, name, payload, bytes| {
                assert!(inbox.scoped_event(origin.clone(), name, payload, bytes, || true));
                true
            });
            assert!(stream.is_empty());
            conn.close();
        }
        guest.close();
    }

    #[test]
    fn a_guest_flood_ends_only_its_reader_and_cannot_relabel_an_exit() {
        let (mailbox, _inbox) = luna_window::mailbox();
        let process = |digit: char, count| {
            let guest = GuestLink::new(EnvironmentId::try_from(digit.to_string().repeat(32)).unwrap());
            let conn = guest_connection(&guest);
            let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let seen = accepted.clone();
            let origin =
                Binding { target: conn.target.clone(), incarnation: conn.incarnation.clone(), revision: Some(1), ..Default::default() };
            let inbox = mailbox.clone();
            let exit = |payload| ipc::encode(ipc::EVENT, &Event { event: luna_window::event::PTY_EXIT.into(), payload }).unwrap();
            let mut frames = exit(serde_json::json!({"id":"same","target":"ThisPc"}));
            frames.extend(exit(serde_json::json!({"id":"same"})).repeat(count));
            read(&mut frames.as_slice(), &conn, &guest.id, 1, &move |_, name, payload, bytes| {
                assert!(payload.get("target").is_none());
                let ok = inbox.scoped_event(origin.clone(), name, payload, bytes, || true);
                if ok {
                    seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                ok
            });
            conn.close();
            accepted.load(std::sync::atomic::Ordering::Relaxed)
        };
        assert_eq!(process('a', 300), 256);
        assert_eq!(process('b', 2), 2);
    }

    #[test]
    fn a_final_wide_burst_reaches_the_guest_wire_in_full() {
        let text = format!("{}\u{03bb}{}", "\0".repeat(65535), "€".repeat(30000));
        let frames = crate::pty::test_output_wire(&text, 13);
        let reconstructed = Arc::new(Mutex::new(String::new()));
        let output = reconstructed.clone();
        let conn = Conn::over(std::io::sink(), None);
        read(&mut frames.as_slice(), &conn, &link().id, 1, &move |_, name, payload, _| {
            assert_eq!(name, luna_window::event::PTY_OUTPUT);
            let mut output = output.lock().unwrap();
            assert_eq!(payload["offset"].as_u64(), Some(13 + output.len() as u64));
            output.push_str(payload["data"].as_str().unwrap());
            true
        });
        assert_eq!(*reconstructed.lock().unwrap(), text);
        conn.close();
    }

    #[test]
    fn queued_request_cannot_cross_switch() {
        let old = link();
        let queued = old.clone();
        let requester = std::thread::spawn(move || {
            queued.request(&queued.binding(1), "session_modes".into(), serde_json::json!({"id":"same"}), Some(Duration::from_secs(2)))
        });
        old.close();
        let next = link();
        let write = Conn::over(std::io::sink(), None);
        assert!(next.publish(LinkState { state: "up", ..Default::default() }, Some(&write), &|_, _, _, _| true));
        assert!(requester.join().unwrap().is_err());
        assert!(write.pending.lock().unwrap().as_ref().unwrap().is_empty());
        next.close();
    }

    #[test]
    fn a_worker_released_after_reconnect_cannot_call_or_write_the_same_chat() {
        struct Wire(std::sync::mpsc::Sender<Vec<u8>>);
        impl std::io::Write for Wire {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                self.0.send(data.to_vec()).unwrap();
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let link = link();
        let deliver = |_, _: &str, _, _| true;
        let old = guest_connection(&link);
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, Some(&old), &deliver));
        let origin = link.binding(1);
        let (release, queued) = std::sync::mpsc::channel();
        let guest = link.clone();
        let worker = std::thread::spawn(move || {
            queued.recv_timeout(Duration::from_secs(2)).unwrap();
            let call = guest.request(&origin, "session_modes".into(), serde_json::json!({"id":"same"}), Some(Duration::from_millis(100)));
            let send = guest.send(&origin, "write_session".into(), serde_json::json!({"id":"same","reply":true,"data":"old"}));
            assert!(call.is_err() && send.is_err());
        });
        old.close();
        assert!(link.publish(LinkState { state: "starting", ..Default::default() }, None, &deliver));
        let (bytes, wire) = std::sync::mpsc::channel();
        let next = Conn::on_target(Wire(bytes), super::super::OUT_MAX, None, Target::Docker(link.id.clone()), Some("a".repeat(32)));
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, Some(&next), &deliver));
        release.send(()).unwrap();
        worker.join().unwrap();
        assert!(wire.recv_timeout(Duration::from_millis(100)).is_err(), "stale work was written to the replacement relay");
        link.close();
    }

    #[test]
    fn guard_questions_are_bound_to_the_attached_environment_and_relay() {
        let link = link();
        let conn = Conn::over(std::io::sink(), None);
        let question = |environment: &str| {
            serde_json::json!({"nonce":"a".repeat(32),"environment":environment,"session":"same","launch":"b".repeat(32),
                "cwd":"/work","command":"docker version","reason":"Check the command"})
        };
        let mut stamped_by_guest = question(link.id.as_str());
        stamped_by_guest["relayRevision"] = 9.into();
        let mut frames = Vec::new();
        for payload in [question(&"f".repeat(32)), stamped_by_guest, question(link.id.as_str())] {
            frames.extend(ipc::encode(ipc::EVENT, &Event { event: luna_window::event::DOCKER_GUARD_ASK.into(), payload }).unwrap());
        }
        let received = Arc::new(Mutex::new(Vec::new()));
        let recorded = received.clone();
        let deliver = move |_, _: &str, payload, _| {
            recorded.lock().unwrap().push(payload);
            true
        };
        read(&mut frames.as_slice(), &conn, &link.id, 3, &deliver);
        let received = received.lock().unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0]["relayRevision"], 3);
    }

    #[test]
    fn a_guard_answer_cannot_wait_for_another_relay() {
        let link = link();
        let deliver = |_, _: &str, _, _| true;
        let next = Conn::over(std::io::sink(), None);
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, Some(&next), &deliver));
        let old = link.binding(1);
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, Some(&next), &deliver));
        let answer = serde_json::json!({"environment":link.id.as_str(),"expectedRelayRevision":old.revision});
        assert!(link
            .request(&old, "docker_guard_answer".into(), answer, Some(Duration::ZERO))
            .unwrap_err()
            .contains("different core attachment"));
        assert!(next.pending.lock().unwrap().as_ref().unwrap().is_empty());
        link.close();
    }
}
