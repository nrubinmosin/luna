//! A guest attachment never consults native core discovery. The owned
//! container is chosen on the host. Its report is a consistency check,
//! not evidence of ownership or permission to operate on the desktop.

use super::transport::{AttachError, Relay, RelayStop};
use super::{answer_to, passes, same_release, submit, Conn, LinkState, LINK_WAIT};
use crate::corecmd::Lane;
use crate::environments::{
    coordinator::Operation,
    driver::{Driver, OutageRecovery, RelayError, ENGINE_UNAVAILABLE},
    EnvironmentId,
};
use crate::ipc::{self, Event, GuestIdentity, Req};
use luna_window::identity::{Binding, Target, GUEST_NOT_CONNECTED};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// What an answer of the wrong shape is refused with, before its command.
pub(crate) const INVALID_REPLY: &str = "invalid reply to";
const HELLO_WAIT: Duration = Duration::from_secs(22);
const MAX_EVENT: usize = 512 * 1024;
const MAX_OUTPUT: usize = luna_window::guest_wire::PTY_PIECE_MAX;
const RETRY_MIN: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(30);
const ATTACH_GRACE: Duration = Duration::from_secs(15);

#[derive(Default)]
struct AttachWarnings(HashMap<String, (Instant, bool)>);

// Changing the attachment ticket does not prove a guest connected.
static ATTACH_WARNINGS: LazyLock<Mutex<HashMap<EnvironmentId, AttachWarnings>>> = LazyLock::new(Default::default);

impl AttachWarnings {
    fn warn(&mut self, reason: &str, retry: bool, now: Instant) -> bool {
        let (first, warned) = self.0.entry(reason.to_owned()).or_insert((now, false));
        if *warned || (retry && now.saturating_duration_since(*first) < ATTACH_GRACE) {
            return false;
        }
        *warned = true;
        true
    }
}

#[test]
fn guest_attach_warns_once_per_reason_until_a_connection() {
    let mut warnings = AttachWarnings::default();
    let now = Instant::now();
    assert!(!warnings.warn("the relay hello timed out", true, now));
    assert!(warnings.warn("the relay hello timed out", true, now + ATTACH_GRACE));
    assert!(!warnings.warn("the relay hello timed out", true, now + ATTACH_GRACE * 2));
    assert!(warnings.warn("environment replaced", false, now));
    assert!(warnings.warn("core mismatch", false, now));
    assert!(!warnings.warn("environment replaced", false, now));
    warnings.0.clear();
    assert!(warnings.warn("environment replaced", false, now));
}

fn backoff(previous: Duration) -> Duration {
    (previous * 2).clamp(RETRY_MIN, RETRY_MAX)
}

fn outage_line(cause: &str) -> String {
    format!("guest relay ended ({cause}); Docker Desktop's Linux engine endpoint was also absent")
}

/// Whether `core` is this environment's in all but its build, which is what an
/// update of Luna leaves until the environment is updated too.
fn of_another_build_only(core: &ipc::Welcome, environment: &str) -> bool {
    !same_release(core)
        && core.refused.is_none()
        && core.has_incarnation()
        && core.guest.as_ref() == Some(&GuestIdentity::expected(environment.into()))
}

/// The link to a guest core this window may not use. `mismatch` is one of
/// another version or build alone, which an update puts right. One of this very
/// build refused the window or is not the one expected: there is no contact
/// with it, and the core said with it tells that it was met all the same.
pub(crate) fn unusable(core: ipc::Welcome) -> LinkState {
    let same = same_release(&core);
    let why = match &core.refused {
        _ if !same => "The environment's Luna core does not match this app.".into(),
        // The guest's own words: a line of them, and no more.
        Some(why) => {
            let why: String = why.chars().take(240).map(|c| if crate::power::safe(c) { c } else { ' ' }).collect();
            format!("Luna in the environment refused this window: {}.", why.trim().trim_end_matches('.'))
        }
        None => "Luna in the environment is not the one this window started or found there before.".into(),
    };
    let error = Some(format!("{why} Its sessions were left running."));
    LinkState { state: if same { "down" } else { "mismatch" }, core: Some(core), error, ..Default::default() }
}

#[test]
fn only_a_core_of_another_version_or_build_is_a_mismatch() {
    let core = |version: &str, fingerprint: &str, refused: Option<&str>| ipc::Welcome {
        version: version.into(),
        fingerprint: fingerprint.into(),
        refused: refused.map(String::from),
        ..serde_json::from_value(serde_json::json!({
            "pid": 1, "version": "", "build": "b", "fingerprint": "", "started": 0, "sessions": 1
        }))
        .unwrap()
    };
    let (version, fingerprint) = (env!("CARGO_PKG_VERSION"), env!("LUNA_CORE_FP"));
    for other in [core("0.0.0", fingerprint, None), core(version, "other", None), core(version, "other", Some("no"))] {
        let state = unusable(other);
        assert_eq!(state.state, "mismatch");
        assert!(state.error.unwrap().contains("does not match this app"));
    }
    let refused = unusable(core(version, fingerprint, Some("it runs as\nadministrator.")));
    assert_eq!((refused.state, refused.core.is_some()), ("down", true));
    let said = refused.error.unwrap();
    assert!(said.contains("refused this window: it runs as administrator. Its sessions"), "{said}");
    let stranger = unusable(core(version, fingerprint, None));
    assert_eq!(stranger.state, "down");
    assert!(!stranger.error.unwrap().contains("does not match"));
}

fn retried_attach_reason(error: &AttachError) -> Option<&str> {
    match error {
        AttachError::StoppedAfterOutage(fault) => fault.as_deref(),
        // The core's fleet monitor owns outage warnings for all guests.
        AttachError::Unavailable(why) if why.starts_with(ENGINE_UNAVAILABLE) => None,
        AttachError::Unavailable(why) => Some(why.split_once("): ").map_or(why.as_str(), |(summary, _)| summary)),
        AttachError::Hello { reason, .. } => Some(reason),
        _ => None,
    }
}

#[test]
fn only_another_build_is_expected_of_a_guest_core() {
    let id = "0".repeat(32);
    let core = |version: &str, refused: Option<&str>, environment: &str| -> ipc::Welcome {
        serde_json::from_value(serde_json::json!({
            "incarnation": "a".repeat(32), "pid": 1, "version": version, "build": "", "fingerprint": env!("LUNA_CORE_FP"),
            "started": 0, "refused": refused, "guest": GuestIdentity::expected(environment.into()),
        }))
        .unwrap()
    };
    assert!(of_another_build_only(&core("0.0.1", None, &id), &id));
    // The same build, or anything else wrong with it, is worth a warning.
    assert!(!of_another_build_only(&core(env!("CARGO_PKG_VERSION"), None, &id), &id));
    assert!(!of_another_build_only(&core("0.0.1", Some("it runs as administrator"), &id), &id));
    assert!(!of_another_build_only(&core("0.0.1", None, &"1".repeat(32)), &id));
}

#[test]
fn a_guest_relay_outage_keeps_the_transport_cause() {
    assert_eq!(outage_line("broken-pipe"), "guest relay ended (broken-pipe); Docker Desktop's Linux engine endpoint was also absent");
    assert_eq!(retried_attach_reason(&AttachError::Unavailable(format!("{ENGINE_UNAVAILABLE} pipe closed"))), None);
    assert_eq!(retried_attach_reason(&AttachError::StoppedAfterOutage(None)), None);
    assert_eq!(retried_attach_reason(&AttachError::StoppedAfterOutage(Some("out of memory".into()))), Some("out of memory"));
}

struct Slot {
    active: bool,
    preparing: bool,
    coordinator: (String, u64),
    state: LinkState,
    conn: Option<Arc<Conn>>,
    relay: Option<RelayStop>,
}

impl Slot {
    /// Hold the slot through enqueue. A sender cannot follow a reconnect
    /// between the host's check and handing over the frame.
    fn connection(&self, origin: &Binding) -> Result<&Arc<Conn>, String> {
        let conn = self.conn.as_ref().filter(|c| !c.ended()).ok_or(GUEST_NOT_CONNECTED)?;
        if !self.active
            || origin.coordinator.as_ref() != Some(&self.coordinator)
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

#[derive(Deserialize)]
pub(crate) struct Attachment {
    pub generation: u64,
    pub incarnation: String,
    pub container: String,
}

pub(crate) struct GuestLink {
    attachment: Attachment,
    id: EnvironmentId,
    slot: Mutex<Slot>,
    changed: Condvar,
}

impl GuestLink {
    #[cfg(test)]
    pub(crate) fn new(id: EnvironmentId) -> Arc<Self> {
        Self::for_attachment(id, Attachment { generation: 0, incarnation: ipc::incarnation(), container: String::new() }, 0, false)
    }

    pub(crate) fn for_attachment(id: EnvironmentId, attachment: Attachment, revision: u64, prepare: bool) -> Arc<Self> {
        Arc::new(Self {
            id,
            slot: Mutex::new(Slot {
                active: true,
                preparing: prepare,
                coordinator: (attachment.incarnation.clone(), attachment.generation),
                state: LinkState { state: "starting", revision, ..Default::default() },
                conn: None,
                relay: None,
            }),
            attachment,
            changed: Condvar::new(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        let _activity = luna_window::diagnostics::doing(luna_window::diagnostics::Activity::LinkLock);
        let _time = crate::diagnostics::time("lock-wait", "guest-link-slot");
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
            coordinator: Some(slot.coordinator.clone()),
            revision: slot.active.then_some(slot.state.revision),
            incarnation: conn.and_then(|c| c.incarnation.clone()),
        }
    }

    pub(crate) fn container(&self) -> &str {
        &self.attachment.container
    }

    /// Keep the reader and PTY offsets. Requests already queued carry
    /// the old stamp and cannot cross this handoff.
    pub(crate) fn reconcile(&self, coordinator: (String, u64)) {
        self.lock().coordinator = coordinator;
    }

    pub(crate) fn is_current(&self, revision: u64) -> bool {
        let slot = self.lock();
        slot.active && slot.state.revision == revision && slot.conn.as_ref().is_none_or(|c| !c.ended())
    }

    pub(crate) fn close(&self) {
        let (conn, relay, preparing) = {
            let mut slot = self.lock();
            slot.active = false;
            self.changed.notify_all();
            (slot.conn.take(), slot.relay.take(), std::mem::take(&mut slot.preparing))
        };
        if preparing {
            self.cancel();
        }
        if let Some(conn) = conn {
            conn.stopping.store(true, std::sync::atomic::Ordering::Release);
            conn.close();
        }
        if let Some(relay) = relay {
            relay.close();
        }
    }

    pub(crate) fn start(self: Arc<Self>, generation: u64, inbox: luna_window::Mailbox, deliver: Arc<Deliver>) {
        std::thread::spawn(move || {
            let mut delay = Duration::ZERO;
            let mut previously_connected = false;
            let mut prepared = !self.lock().preparing;
            let mut check_after_outage = false;
            loop {
                if !delay.is_zero() {
                    let (slot, _) = self.changed.wait_timeout_while(self.lock(), delay, |s| s.active).unwrap_or_else(|e| e.into_inner());
                    if !slot.active {
                        return;
                    }
                    drop(slot);
                    if !self.publish(LinkState { state: "starting", ..Default::default() }, None, &*deliver) {
                        return;
                    }
                }
                let attached = if prepared {
                    self.attach(&mut check_after_outage)
                } else {
                    self.prepare().and_then(|()| {
                        prepared = true;
                        self.attach(&mut check_after_outage)
                    })
                };
                let (relay, mut reader, writer, welcome) = match attached {
                    Ok(attached) => attached,
                    Err(error) => {
                        let retry = prepared
                            && matches!(
                                error,
                                AttachError::Unavailable(_) | AttachError::Hello { .. } | AttachError::StoppedAfterOutage(_)
                            );
                        let grace = retry && !matches!(error, AttachError::StoppedAfterOutage(_));
                        let reason = match &error {
                            AttachError::Changed => Some("the registered environment or container was replaced or removed"),
                            AttachError::Mismatch(core) if !same_release(core) => Some("the guest core is on a different build"),
                            AttachError::Mismatch(core) if core.refused.is_some() => Some("the guest core refused the attachment"),
                            AttachError::Mismatch(_) => Some("the guest core's identity does not match the recorded environment"),
                            _ => retried_attach_reason(&error),
                        };
                        let reason =
                            reason.map(|why| why.chars().take(240).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>());
                        let expected = matches!(&error, AttachError::Mismatch(core) if of_another_build_only(core, self.id.as_str()));
                        let state = match error {
                            AttachError::Changed => LinkState {
                                state: "down",
                                error: Some("The environment was replaced. Choose Connect again in Environments.".into()),
                                ..Default::default()
                            },
                            AttachError::Mismatch(core) => unusable(*core),
                            AttachError::Unavailable(why) => LinkState { state: "down", error: Some(why), ..Default::default() },
                            AttachError::Hello { message, .. } => LinkState { state: "down", error: Some(message), ..Default::default() },
                            AttachError::StoppedAfterOutage(_) => {
                                LinkState { state: "down", error: Some("the Docker environment is stopped".into()), ..Default::default() }
                            }
                        };
                        if !self.publish(state, None, &*deliver) {
                            return;
                        }
                        if let Some(reason) = reason.filter(|why| {
                            let mut warnings = ATTACH_WARNINGS.lock().unwrap_or_else(|e| e.into_inner());
                            warnings.entry(self.id.clone()).or_default().warn(why, grace, Instant::now())
                        }) {
                            let line = format!("guest attachment for {}: {reason}", self.id.as_str());
                            match expected {
                                true => crate::log::info("core", &line),
                                false => crate::log::warn("core", &line),
                            }
                        }
                        if !retry {
                            return;
                        }
                        delay = backoff(delay);
                        continue;
                    }
                };
                // There is no host CoreId on a guest connection.
                let conn =
                    Conn::on_target(writer, super::OUT_MAX, None, Target::Docker(self.id.clone()), welcome.incarnation.clone(), false);
                let stop = relay.stop();
                *conn.close.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(move || stop.close()));
                if !self.publish(LinkState { state: "up", core: Some(welcome), ..Default::default() }, Some(&conn), &*deliver) {
                    return;
                }
                ATTACH_WARNINGS.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.id);
                check_after_outage = false;
                if std::mem::replace(&mut previously_connected, true) {
                    crate::diagnostics::record("link-reattached", "environment", conn.serial);
                }
                #[cfg(all(luna_test, windows))]
                if std::env::var_os("LUNA_TEST_ENVIRONMENT_FAULT").is_some() {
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
                let connected = Instant::now();
                let cause = self.read_events(&mut reader, &conn, generation, &inbox, &*deliver);
                conn.close();
                drop(relay);
                let retry = self.publish(
                    LinkState { state: "down", error: Some("The Docker relay ended. Reconnecting…".into()), ..Default::default() },
                    None,
                    &*deliver,
                );
                if let Some(cause) = cause {
                    if super::expected_link_end(cause, conn.stopping.load(std::sync::atomic::Ordering::Acquire), super::window_ending()) {
                        return;
                    }
                    if super::transport_closed(cause) {
                        check_after_outage = crate::environments::wait_for_desktop_engine_stop();
                        if check_after_outage {
                            crate::log::info("core", &outage_line(cause));
                        } else {
                            conn.log_end(cause);
                        }
                    } else {
                        conn.log_end(cause);
                    }
                }
                if !retry {
                    return;
                }
                delay = if connected.elapsed() >= RETRY_MAX { RETRY_MIN } else { backoff(delay) };
            }
        });
    }

    fn read_events(
        &self,
        reader: &mut impl Read,
        conn: &Conn,
        generation: u64,
        inbox: &luna_window::Mailbox,
        deliver: &Deliver,
    ) -> Option<&'static str> {
        // Detach and writer failure can clear the live binding before EOF.
        let origin = self.binding(generation);
        let revision = origin.revision?;
        let cause = read(reader, conn, &self.id, revision, deliver);
        inbox.retire(&origin);
        Some(cause)
    }

    fn cancel(&self) {
        let _ = super::coordinate(Operation::Cancel {
            id: self.id.clone(),
            generation: self.attachment.generation,
            incarnation: self.attachment.incarnation.clone(),
        });
    }

    fn prepare(&self) -> Result<(), AttachError> {
        if !self.lock().active {
            return Err(AttachError::Unavailable("the environment was detached".into()));
        }
        let answer = super::coordinate(Operation::Prepare {
            id: self.id.clone(),
            generation: self.attachment.generation,
            incarnation: self.attachment.incarnation.clone(),
        });
        let preparing = std::mem::take(&mut self.lock().preparing);
        if preparing && answer.is_err() {
            // Includes transport failure before Prepare reached the core.
            self.cancel();
        }
        let answer = answer.map_err(AttachError::Unavailable)?;
        let welcome: ipc::Welcome =
            serde_json::from_value(answer).map_err(|_| AttachError::Unavailable("Invalid guest identity".into()))?;
        if !welcome.has_incarnation() || !GuestIdentity::expected(self.id.clone().into()).accepts(&welcome) {
            return Err(AttachError::Mismatch(Box::new(welcome)));
        }
        Ok(())
    }

    fn attach(
        &self,
        check_after_outage: &mut bool,
    ) -> Result<(Relay, std::process::ChildStdout, std::process::ChildStdin, ipc::Welcome), AttachError> {
        #[cfg(all(luna_test, windows))]
        let fault = test_fault();
        #[cfg(all(luna_test, windows))]
        if matches!(fault.as_str(), "absent" | "drop") {
            crate::log::info("environment-test", "refused selected relay fixture");
            return Err(AttachError::Unavailable("Docker Desktop is unavailable (test fixture)".into()));
        }
        if !self.lock().active {
            return Err(AttachError::Unavailable("the environment was detached".into()));
        }
        let driver = Driver::new().map_err(AttachError::Unavailable)?;
        if *check_after_outage {
            let relay = driver.relay_command(&self.id, &self.attachment.container);
            match relay.inspect_after_outage() {
                Ok(OutageRecovery::Running(fault)) => {
                    *check_after_outage = false;
                    if let Some(fault) = fault {
                        crate::log::warn(
                            "core",
                            &format!("guest attachment for {} after Docker Desktop became available: {fault}", self.id.as_str()),
                        );
                    }
                }
                Ok(OutageRecovery::Stopped(fault)) => return Err(AttachError::StoppedAfterOutage(fault)),
                Err(RelayError::Changed) => return Err(AttachError::Changed),
                Err(error) if matches!(&error, RelayError::Unavailable(why) if why.starts_with(ENGINE_UNAVAILABLE)) => {
                    return Err(error.into())
                }
                Err(_) => {}
            }
        }
        #[cfg(all(luna_test, windows))]
        let wait = if matches!(fault.as_str(), "slow" | "eof") { Duration::from_secs(2) } else { HELLO_WAIT };
        #[cfg(not(all(luna_test, windows)))]
        let wait = HELLO_WAIT;
        let launch = |command| {
            // Docker inspection is outside this lock. Maintenance
            // can cancel it without waiting, and no late child can start.
            let mut slot = self.lock();
            if !slot.active {
                return Err("the environment was detached".into());
            }
            let _time = crate::diagnostics::time("docker-lock-held", "spawn-relay-with-link-slot");
            let (owner, reader, writer) = Relay::spawn(command).map_err(|e| e.to_string())?;
            slot.relay = Some(owner.stop());
            Ok((owner, reader, writer))
        };
        #[cfg(all(luna_test, windows))]
        let started = match fault.as_str() {
            "slow" | "cancel" | "eof" => driver.fixture_relay(&self.id, fault != "eof").and_then(launch).map_err(RelayError::from),
            _ => driver.relay_command(&self.id, &self.attachment.container).start(launch),
        };
        #[cfg(not(all(luna_test, windows)))]
        let started = driver.relay_command(&self.id, &self.attachment.container).start(launch);
        let (mut owner, reader, writer) = started?;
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
        }
        let revision = state.revision;
        deliver(revision, luna_window::event::CORE_STATE, serde_json::to_value(state).unwrap_or_default(), 4096)
    }

    pub(crate) fn request(&self, origin: &Binding, cmd: String, args: Value, within: Option<Duration>) -> Result<Value, String> {
        passes(&cmd, Lane::Call)?;
        let within = within.unwrap_or(LINK_WAIT);
        let started = Instant::now();
        let paste_action = (cmd == "account_settings_paste").then(|| args["action"].as_str().unwrap_or("").to_owned());
        let (conn, requested) = {
            let slot = self.lock();
            let conn = slot.connection(origin)?.clone();
            let asked = submit(&conn, cmd.clone(), args)?;
            (conn, asked)
        };
        let value = answer_to(&conn, requested, Some(within.saturating_sub(started.elapsed())))?;
        if !self.lock().conn.as_ref().is_some_and(|active| Arc::ptr_eq(active, &conn)) || conn.ended() {
            return Err("the core attachment changed".into());
        }
        let valid = match paste_action {
            Some(action) => luna_window::guest_wire::valid_paste_reply(&action, &value),
            None => luna_window::guest_wire::valid_reply(&cmd, &value),
        };
        if !valid {
            return Err(format!("{INVALID_REPLY} {cmd} from the environment core"));
        }
        Ok(value)
    }

    pub(crate) fn send(&self, origin: &Binding, cmd: String, args: Value) -> Result<(), String> {
        passes(&cmd, Lane::Send)?;
        let slot = self.lock();
        let conn = slot.connection(origin)?;
        let id = luna_window::diagnostics::keys::wire_id(&cmd);
        let frame = ipc::encode(ipc::SEND, &Req { id, cmd, args }).map_err(|e| e.to_string())?;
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

fn read(reader: &mut impl Read, conn: &Conn, environment: &EnvironmentId, revision: u64, deliver: &Deliver) -> &'static str {
    loop {
        let (kind, bytes) = match ipc::read_next_frame(reader) {
            Ok(Some(frame)) => frame,
            Ok(None) => return conn.diagnostic_end.get().copied().unwrap_or("eof"),
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return "truncated-frame",
            Err(error) => return crate::diagnostics::io_kind(error.kind()),
        };
        match kind {
            ipc::EVENT if bytes.len() <= MAX_EVENT => {
                let Ok(mut event) = serde_json::from_slice::<Event>(&bytes) else { return "invalid-event" };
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
                luna_window::status::event::stamp(&event.event, &mut event.payload, revision);
                if !deliver(revision, &event.event, event.payload, bytes.len()) {
                    return "window-inbox-ended";
                }
            }
            ipc::RES => {
                let Ok(res) = serde_json::from_slice::<Response>(&bytes) else { return "invalid-response" };
                if res.id < 10 || res.id >= super::NEXT_ID.load(std::sync::atomic::Ordering::Relaxed) {
                    return "invalid-response-id";
                }
                let result = match (res.ok, res.err) {
                    (None, Some(err)) if err.len() <= 4096 => Err(err),
                    (Some(ok), None) => Ok(ok),
                    _ => return "invalid-response",
                };
                let mut pending = conn.pending.lock().unwrap_or_else(|e| e.into_inner());
                let Some(pending) = pending.as_mut() else { return "attachment-ended" };
                // Expired answers have no recipient. IDs are never reused.
                let Some(tx) = pending.remove(&conn.key(res.id)) else { continue };
                let _ = tx.send(result);
            }
            _ => return "invalid-frame",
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

    #[test]
    fn repeated_relay_failures_back_off_to_a_bounded_delay() {
        let mut delay = Duration::ZERO;
        for seconds in [2, 4, 8, 16, 30, 30] {
            delay = backoff(delay);
            assert_eq!(delay, Duration::from_secs(seconds));
        }
    }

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

    #[test]
    fn new_coordinator_keeps_the_reader_but_rejects_old_work() {
        let link = link();
        let conn = guest_connection(&link);
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, Some(&conn), &|_, _, _, _| true));
        let old = link.binding(1);
        link.reconcile(("b".repeat(32), 0));
        let now = link.binding(1);
        assert_eq!(old.revision, now.revision);
        assert_eq!(old.incarnation, now.incarnation);
        assert_ne!(old.coordinator, now.coordinator);
        assert!(link.lock().connection(&old).is_err());
        assert!(Arc::ptr_eq(link.lock().connection(&now).unwrap(), &conn));
        link.close();
    }

    fn guest_connection(link: &GuestLink) -> Arc<Conn> {
        Conn::on_target(std::io::sink(), super::super::OUT_MAX, None, Target::Docker(link.id.clone()), Some("a".repeat(32)), false)
    }

    #[test]
    fn paste_crosses_the_real_guest_request_and_reply_validator_in_both_directions() {
        use serde_json::json;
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
        let (bytes, wire) = std::sync::mpsc::channel();
        let conn = Conn::on_target(Wire(bytes), super::super::OUT_MAX, None, Target::Docker(link.id.clone()), Some("a".repeat(32)), false);
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, Some(&conn), &deliver));
        let ask = |cmd: &str, args: Value, respond: &dyn Fn(Value) -> Value| {
            std::thread::scope(|scope| {
                let request = scope.spawn(|| link.request(&link.binding(1), cmd.into(), args, Some(Duration::from_secs(3))));
                let frame = wire.recv_timeout(Duration::from_secs(3)).unwrap();
                let (kind, req) = ipc::read_frame(&mut frame.as_slice()).unwrap();
                assert_eq!(kind, ipc::REQ);
                let req: Req = serde_json::from_slice(&req).unwrap();
                assert_eq!(req.cmd, cmd);
                let response = ipc::encode(ipc::RES, &ipc::Res { id: req.id, ok: Some(respond(req.args)), err: None }).unwrap();
                read(&mut response.as_slice(), &conn, &link.id, 1, &deliver);
                request.join().unwrap()
            })
        };
        for source_guest in [false, true] {
            crate::account_settings::paste::transfer_between_accounts(source_guest, |args, respond| {
                ask("account_settings_paste", args, respond).unwrap()
            });
        }
        let ask = |cmd, args, reply: Value| ask(cmd, args, &|_| reply.clone());
        assert!(ask("account_settings_paste", json!({"action":"select"}), json!(true)).is_err());
        assert!(ask(
            "account_settings_paste",
            json!({"action":"preview"}),
            json!({"revision":"a".repeat(64),"rows":[
                {"key":["hooks"],"value":null,"empty_table":false,"hidden":false,"review":false,"reason":null}
            ]})
        )
        .is_err());
        for cmd in ["set_settings_parent", "set_settings_sync_on_start"] {
            assert!(ask(cmd, json!({}), json!({"claude":null,"codex":"main","onStart":true})).is_ok());
            assert!(ask(cmd, json!({}), json!({"claude":null,"codex":"main","onStart":"yes"})).is_err());
        }
        assert!(ask("sync_settings_now", json!({}), json!({"synced":["main"],"failed":[]})).is_ok());
        assert!(ask("sync_settings_now", json!({}), json!({"synced":["main"],"failed":null})).is_err());
        link.close();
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
            // Naming an environment is allowed, but only its own.
            frames.extend(exit(serde_json::json!({"id":"same","environment":"f".repeat(32)})));
            frames.extend(exit(serde_json::json!({"id":"same","environment":guest.id.as_str()})).repeat(count));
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
        let next = Conn::on_target(Wire(bytes), super::super::OUT_MAX, None, Target::Docker(link.id.clone()), Some("a".repeat(32)), false);
        assert!(link.publish(LinkState { state: "up", ..Default::default() }, Some(&next), &deliver));
        release.send(()).unwrap();
        worker.join().unwrap();
        assert!(wire.recv_timeout(Duration::from_millis(100)).is_err(), "stale work was written to the replacement relay");
        link.close();
    }
}
