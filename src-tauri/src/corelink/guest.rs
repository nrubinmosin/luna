//! A guest attachment never consults native core discovery. The owned
//! container is chosen on the host. Its report is a consistency check,
//! not evidence of ownership or permission to operate on the desktop.

use super::transport::{AttachError, Relay, RelayStop};
use super::{answer_to, passes, submit, Conn, LinkState, ATTACHING, LINK_WAIT};
use crate::corecmd::Lane;
use crate::environments::{driver::Driver, EnvironmentId};
use crate::ipc::{self, Event, GuestIdentity, Req};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::io::Read;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const HELLO_WAIT: Duration = Duration::from_secs(22);
const MAX_EVENT: usize = 512 * 1024;
const MAX_OUTPUT: usize = 64 * 1024;

struct Slot {
    active: bool,
    state: LinkState,
    conn: Option<Arc<Conn>>,
    relay: Option<RelayStop>,
}

type Deliver = dyn Fn(u64, &str, Value, usize) -> bool + Send + Sync;

pub(crate) struct GuestLink {
    id: EnvironmentId,
    slot: Mutex<Slot>,
    changed: Condvar,
}

impl GuestLink {
    pub(crate) fn new(id: EnvironmentId) -> Arc<Self> {
        Arc::new(Self {
            id,
            slot: Mutex::new(Slot { active: true, state: LinkState { state: "starting", ..Default::default() }, conn: None, relay: None }),
            changed: Condvar::new(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn state(&self) -> LinkState {
        self.lock().state.clone()
    }

    pub(crate) fn is_current(&self, revision: u64) -> bool {
        let slot = self.lock();
        slot.active && slot.state.revision == revision
    }

    pub(crate) fn close(&self) {
        let (conn, relay) = {
            let mut slot = self.lock();
            slot.active = false;
            let ends = (slot.conn.take(), slot.relay.take());
            self.changed.notify_all();
            ends
        };
        if let Some(conn) = conn {
            conn.close();
        }
        if let Some(relay) = relay {
            relay.close();
        }
    }

    pub(crate) fn start(self: Arc<Self>, deliver: Arc<Deliver>) {
        std::thread::spawn(move || {
            // Retry a lost connection once. If it cannot be made again,
            // Settings offers Attach. A failed hello is never retried here.
            for attempt in 0..2 {
                if attempt > 0 && !self.publish(LinkState { state: "starting", ..Default::default() }, None, &*deliver) {
                    return;
                }
                let attaching = ATTACHING.lock().unwrap_or_else(|e| e.into_inner());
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
                let conn = Conn::over(writer, None);
                let stop = relay.stop();
                *conn.close.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(move || stop.close()));
                if !self.publish(LinkState { state: "up", core: Some(welcome), ..Default::default() }, Some(&conn), &*deliver) {
                    return;
                }
                drop(attaching);
                let revision = self.state().revision;
                read(&mut reader, &conn, &self.id, revision, &*deliver);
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

    fn attach(&self) -> Result<(Relay, std::process::ChildStdout, std::process::ChildStdin, ipc::Welcome), AttachError> {
        #[cfg(all(luna_test, windows))]
        let fault = test_fault();
        #[cfg(all(luna_test, windows))]
        if fault == "absent" {
            return Err(AttachError::Unavailable("Docker Desktop is unavailable (test fixture)".into()));
        }
        let driver = Driver::new().map_err(AttachError::Unavailable)?;
        driver.ensure_running(&self.id).map_err(AttachError::Unavailable)?;
        #[cfg(all(luna_test, windows))]
        let (child, wait) = match fault.as_str() {
            "slow" | "eof" => (driver.fixture_relay(&self.id, fault == "slow"), Duration::from_secs(2)),
            _ => (driver.relay_command(&self.id).spawn(), HELLO_WAIT),
        };
        #[cfg(not(all(luna_test, windows)))]
        let (child, wait) = (driver.relay_command(&self.id).spawn(), HELLO_WAIT);
        let child = child.map_err(AttachError::Unavailable)?;
        let (mut owner, reader, writer) = Relay::open(child).map_err(|e| AttachError::Unavailable(e.to_string()))?;
        {
            let mut slot = self.lock();
            if !slot.active {
                return Err(AttachError::Unavailable("the environment was detached".into()));
            }
            slot.relay = Some(owner.stop());
        }
        let (reader, writer, welcome) = owner.hello(reader, writer, GuestIdentity::expected(self.id.clone().into()), wait)?;
        Ok((owner, reader, writer, welcome))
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
            self.changed.notify_all();
        }
        let revision = state.revision;
        deliver(revision, luna_window::event::CORE_STATE, serde_json::to_value(state).unwrap_or_default(), 4096)
    }

    pub(crate) fn request(&self, cmd: String, mut args: Value, within: Option<Duration>) -> Result<Value, String> {
        passes(&cmd, Lane::Call)?;
        let within = within.unwrap_or(LINK_WAIT);
        let started = Instant::now();
        let (conn, requested) = {
            let slot = self.lock();
            let slot = if cmd == "docker_guard_answer" {
                let expected = args.as_object_mut().and_then(|obj| obj.remove("expectedRelayRevision"));
                if expected.and_then(|v| v.as_u64()) != Some(slot.state.revision) || args["environment"].as_str() != Some(self.id.as_str())
                {
                    return Err("The Docker approval belongs to a different core attachment.".into());
                }
                slot
            } else {
                self.changed
                    .wait_timeout_while(slot, within, |s| s.active && s.state.state == "starting")
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            };
            let conn = slot.conn.clone().ok_or("the environment core is not connected")?;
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

    pub(crate) fn send(&self, cmd: String, args: Value) -> Result<(), String> {
        passes(&cmd, Lane::Send)?;
        let slot = self.lock();
        let conn = slot.conn.as_ref().filter(|conn| !conn.ended()).ok_or("the environment core is not connected")?;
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
                let Some(tx) = pending.remove(&res.id) else { continue };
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
    fn queued_request_cannot_cross_switch() {
        let old = link();
        let queued = old.clone();
        let requester = std::thread::spawn(move || {
            queued.request("session_modes".into(), serde_json::json!({"id":"same"}), Some(Duration::from_secs(2)))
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
    fn stale_output_cannot_reach_same_id_on_new_target() {
        let old = link();
        let next = link();
        let event = ipc::encode(
            ipc::EVENT,
            &Event {
                event: luna_window::event::PTY_OUTPUT.into(),
                payload: serde_json::json!({"id":"same","offset":0,"data":"old bytes"}),
            },
        )
        .unwrap();
        assert!(old.is_current(0) && next.is_current(0));
        old.close();
        let conn = Conn::over(std::io::sink(), None);
        let environment = old.id.clone();
        read(&mut event.as_slice(), &conn, &environment, 0, &move |revision, _, _, _| {
            assert!(!old.is_current(revision));
            assert!(next.is_current(revision), "a revision alone cannot select an output sink");
            false
        });
    }

    #[test]
    fn reconnect_invalidates_events_that_were_already_queued() {
        let link = link();
        let deliver = |_, _: &str, _, _| true;
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, None, &deliver));
        let old = link.state().revision;
        let (mailbox, inbox) = luna_window::mailbox();
        let for_event = link.clone();
        assert!(mailbox.scoped_event(luna_window::event::PTY_EXIT, Value::Null, 40, move || for_event.is_current(old)));
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, None, &deliver));
        assert!(!link.is_current(old));
        // The unconsumed event and its guard share the queue's budget.
        // Dropping the receiver must be safe too.
        drop(inbox);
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
        let old = link.state().revision;
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, Some(&next), &deliver));
        let answer = serde_json::json!({"environment":link.id.as_str(),"expectedRelayRevision":old});
        assert!(link
            .request("docker_guard_answer".into(), answer, Some(Duration::ZERO))
            .unwrap_err()
            .contains("different core attachment"));
        assert!(next.pending.lock().unwrap().as_ref().unwrap().is_empty());
        link.close();
    }
}
