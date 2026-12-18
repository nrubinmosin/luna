//! One held exchange. Listing claims it for that control connection.
//! Disconnecting the connection before answering cancels the exchange.
use super::{Error, Result, deny, host_bind, strict};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::{
    Mutex,
    mpsc::{self, SyncSender},
};
use std::time::{Duration, Instant};

const REQUEST_LIMIT: u64 = 16384;
const REPLY_LIMIT: usize = 16384;
const DEADLINE: Duration = Duration::from_secs(600);
const SHORT_WAIT: Duration = Duration::from_secs(45);
const RETRY: &str = "waiting for operator approval in the Luna window; retry the same command after they approve";
const INTERVAL: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Hello {},
    List {},
    BindProbe {},
    BindResult {
        id: String,
        resolved: Option<Vec<host_bind::Resolved>>,
        blocked_by: Option<String>,
        networks: Option<Vec<crate::net_join::Network>>,
        network_grants: Option<Vec<String>>,
    },
    BindMissing {
        ids: Vec<String>,
    },
    Notices {},
    Drain {},
    Approve {
        id: String,
    },
    Deny {
        id: String,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    version: u32,
    command: Command,
}

#[derive(Default, Serialize)]
pub struct Details {
    pub image: String,
    pub target: String,
    pub command: Vec<String>,
    pub entrypoint: Vec<String>,
    #[serde(skip)]
    pub checked_request: Option<String>,
    pub joins_network: bool,
}

#[derive(Serialize)]
struct Question {
    age: u64,
    waiting: bool,
    id: String,
    environment: String,
    fields: Vec<String>,
    #[serde(flatten)]
    details: Details,
}
#[derive(Serialize)]
struct Answer<'a> {
    version: u32,
    held: Option<&'a Question>,
    accepted: bool,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Key {
    environment: String,
    peer: (u32, u32),
    digest: [u8; 32],
}
struct Hold {
    key: Key,
    created: Instant,
    client: Option<UnixStream>,
    uid: u32,
    question: Question,
    deadline: Instant,
    answer: SyncSender<bool>,
    link: Option<u128>,
}
struct BindProbe {
    question: host_bind::Probe,
    answers: Vec<SyncSender<Result<ProbeResult>>>,
    deadline: Instant,
    link: Option<u128>,
}

#[derive(Clone, Default)]
struct ProbeResult {
    binds: Option<Vec<host_bind::Resolved>>,
    networks: Option<Vec<crate::net_join::Network>>,
    network_grants: Option<Vec<String>>,
}

#[derive(Default)]
struct State {
    draining: bool,
    held: Option<Hold>,
    binds: std::collections::VecDeque<BindProbe>,
    retries: std::collections::BTreeMap<Key, Instant>,
    #[cfg(test)]
    offset: Duration,
    last: Option<Instant>,
    notices: std::collections::VecDeque<String>,
    denied: std::collections::BTreeMap<u32, (Instant, Duration)>,
}
#[derive(Default)]
pub struct Control(Mutex<State>);

pub fn random() -> Result<u128> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Error::Engine)?;
    Ok(u128::from_ne_bytes(bytes))
}

fn peer(stream: &UnixStream) -> Result<(u32, u32)> {
    let mut cred = libc::ucred { uid: 0, gid: 0, pid: 0 };
    let mut len = std::mem::size_of_val(&cred) as libc::socklen_t;
    // SAFETY: both output buffers have their stated size and remain
    // live, and the stream owns its file descriptor throughout.
    let rc = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) };
    if rc != 0 || len as usize != std::mem::size_of_val(&cred) {
        return deny("invalid control peer");
    }

    Ok((cred.uid, cred.gid))
}

impl State {
    fn now(&self) -> Instant {
        #[cfg(test)]
        {
            Instant::now() + self.offset
        }
        #[cfg(not(test))]
        {
            Instant::now()
        }
    }
    fn expire(&mut self, now: Instant) {
        self.retries.retain(|_, until| *until > now);
        if self.held.as_ref().is_some_and(|h| h.deadline <= now) {
            self.held = None;
        }
    }
    fn remember(&mut self, key: Key, now: Instant) {
        if self.retries.len() >= 128
            && !self.retries.contains_key(&key)
            && let Some((oldest, _)) = self.retries.iter().min_by_key(|(_, until)| *until)
        {
            self.retries.remove(&oldest.clone());
        }
        self.retries.insert(key, now + DEADLINE);
    }

    fn answered(&mut self, uid: u32, approved: bool) {
        if approved {
            self.denied.remove(&uid);
            return;
        }
        let delay = self.denied.get(&uid).map_or(INTERVAL, |(_, last)| (*last * 2).min(Duration::from_secs(300)));
        if self.denied.len() >= 256
            && !self.denied.contains_key(&uid)
            && let Some(oldest) = self.denied.iter().min_by_key(|(_, (at, _))| *at).map(|(&id, _)| id)
        {
            self.denied.remove(&oldest);
        }
        self.denied.insert(uid, (self.now(), delay));
    }
}

fn encode(answer: &Answer<'_>) -> Result<Vec<u8>> {
    let mut line = serde_json::to_vec(answer)?;
    line.push(b'\n');
    if line.len() > REPLY_LIMIT {
        return deny("approval details too large");
    }
    Ok(line)
}

fn connected(stream: &UnixStream) -> bool {
    let mut fd = libc::pollfd { fd: stream.as_raw_fd(), events: libc::POLLIN | libc::POLLRDHUP, revents: 0 };
    // A held client has already sent the whole request. Any further
    // input (including a pipelined request), EOF or error cancels it.
    // SAFETY: fd is a single live pollfd for the duration of this call.
    unsafe { libc::poll(&mut fd, 1, 0) == 0 }
}

fn visible(input: &str) -> String {
    input
        .chars()
        .take(500)
        .map(|c| if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') { ' ' } else { c })
        .collect()
}

fn guest_fields(fields: &[String]) -> String {
    let subject = fields
        .iter()
        .map(|field| if field.starts_with(host_bind::DESCRIPTION_PREFIX) { "a Windows host bind" } else { field })
        .collect::<Vec<_>>()
        .join(", ");
    visible(&subject).trim_end_matches('.').to_owned()
}

fn approval_error(fields: &[String], cause: &str) -> String {
    let detail = match cause {
        "approval expired" => "approval expired after 10 minutes",
        "approval denied" => "approval denied by the operator",
        "approval link disconnected" => "the Luna window disconnected before approval",
        "approval busy or rate limited" => "approval requests are rate limited. Wait before retrying",
        RETRY => RETRY,
        other => other,
    };
    let alternative = if fields.iter().any(|field| field.starts_with(host_bind::DESCRIPTION_PREFIX)) {
        "The folder is outside this environment's project. Put the data in the project folder or ask the operator to approve the request in Luna."
    } else {
        "Remove the option that grants extra access or ask the operator to approve the request in Luna."
    };
    format!("Luna: {detail}. Operator approval is required for {}. {alternative}", guest_fields(fields))
}

impl Control {
    pub fn resolve_binds(
        &self,
        environment: &str,
        id: &str,
        action: host_bind::Action,
        binds: Vec<host_bind::Bind>,
    ) -> Result<Vec<host_bind::Resolved>> {
        let question = host_bind::Probe { id: id.into(), environment: environment.into(), binds, network_ids: Vec::new(), action };
        let count = question.binds.len();
        self.probe(question)?
            .binds
            .filter(|resolved| resolved.len() == count)
            .ok_or(Error::Denied("Windows host bind could not be verified"))
    }

    pub fn resolve_networks(
        &self,
        environment: &str,
        id: &str,
        network_ids: Vec<String>,
        verify: bool,
    ) -> Result<Vec<crate::net_join::Network>> {
        let ids = network_ids.clone();
        let action = if verify { host_bind::Action::NetworkVerify } else { host_bind::Action::NetworkCheck };
        let question = host_bind::Probe { id: id.into(), environment: environment.into(), binds: Vec::new(), network_ids, action };
        self.probe(question)?
            .networks
            .filter(|networks| {
                networks.iter().map(|network| &network.id).eq(&ids)
                    && networks.iter().all(|network| crate::net_join::valid_name(&network.name) && (!verify || network.granted))
            })
            .ok_or(Error::Denied("This PC network join could not be verified or is no longer granted"))
    }

    pub fn network_grants(&self, environment: &str) -> Result<Vec<String>> {
        let question = host_bind::Probe {
            id: format!("{:032x}", random()?),
            environment: environment.into(),
            binds: Vec::new(),
            network_ids: Vec::new(),
            action: host_bind::Action::NetworkGrants,
        };
        self.probe(question)?
            .network_grants
            .filter(|ids| ids.len() <= crate::net_join::MAX_GRANTS && ids.iter().all(|id| crate::net_join::valid_id(id)))
            .ok_or(Error::Denied("This PC network grants could not be verified"))
    }

    fn probe(&self, question: host_bind::Probe) -> Result<ProbeResult> {
        use host_bind::Action::NetworkGrants;
        let (answer, rx) = mpsc::sync_channel(1);
        let (id, deadline) = {
            let mut state = self.0.lock().unwrap();
            if state.draining || question.binds.len() > 32 || question.network_ids.len() > crate::net_join::LIMIT {
                return deny("Windows bind or network checks are busy or too large");
            }
            let now = Instant::now();
            let lookup = question.action == NetworkGrants;
            // Share a registry read only until the host claims it, so each
            // caller waits for a lookup that began after its own request.
            let queued = state
                .binds
                .iter_mut()
                .find(|probe| lookup && probe.question.action == NetworkGrants && probe.link.is_none() && probe.deadline > now);
            if let Some(probe) = queued {
                if probe.answers.len() >= 64 {
                    return deny("too many pending network grant reads");
                }
                probe.answers.push(answer);
                (probe.question.id.clone(), probe.deadline)
            } else {
                let lookups = state.binds.iter().filter(|probe| probe.question.action == NetworkGrants).count();
                let checks = state.binds.len() - lookups;
                if (lookup && lookups >= 2) || (!lookup && checks >= 16) {
                    return deny("Windows bind or network checks are busy");
                }
                if serde_json::to_vec(&serde_json::json!({"version":1,"accepted":true,"probe":question}))?.len() >= REPLY_LIMIT {
                    return deny("host bind check is too large");
                }
                let id = question.id.clone();
                let wait = if lookup { 8 } else { 8 + checks as u64 * 7 };
                let deadline = now + Duration::from_secs(wait);
                state.binds.push_back(BindProbe { question, answers: vec![answer], deadline, link: None });
                (id, deadline)
            }
        };
        let result = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        self.0.lock().unwrap().binds.retain(|probe| probe.question.id != id);
        result.unwrap_or_else(|_| Ok(ProbeResult::default()))
    }

    #[cfg(test)]
    pub fn advance(&self, seconds: u64) {
        self.0.lock().unwrap().offset += Duration::from_secs(seconds);
    }
    pub fn draining(&self) -> bool {
        self.0.lock().unwrap().draining
    }

    pub fn hold(
        &self,
        client: &super::wire::Reader,
        environment: &str,
        fields: Vec<String>,
        details: Details,
        digest: [u8; 32],
        short: bool,
    ) -> Result<()> {
        if !client.buffer().is_empty() {
            return deny("unexpected data while waiting");
        }
        let key = Key { environment: environment.into(), peer: peer(client.get_ref())?, digest };
        let reason = fields.clone();
        self.wait(client.get_ref(), key, fields, details, short.then_some(SHORT_WAIT)).map_err(|error| match error {
            Error::Denied(cause) => Error::Refusal(approval_error(&reason, cause)),
            other => other,
        })
    }

    fn wait(&self, client: &UnixStream, key: Key, fields: Vec<String>, details: Details, short: Option<Duration>) -> Result<()> {
        let uid = key.peer.0;
        let (answer, rx) = mpsc::sync_channel(1);
        let id = match &details.checked_request {
            Some(id) => id.clone(),
            None => format!("{:032x}", random()?),
        };
        let question = Question { id: id.clone(), environment: key.environment.clone(), fields, details, age: 600, waiting: false };
        // Check the largest representation including the future age.
        encode(&Answer { version: 1, held: Some(&question), accepted: true })?;
        let (created, deadline) = {
            let mut state = self.0.lock().unwrap();
            let now = state.now();
            state.expire(now);
            if state.draining {
                return deny("Docker proxy is stopping");
            }
            if state.retries.remove(&key).is_some() {
                return Ok(());
            }
            if let Some(h) = &state.held {
                return Err(Error::Refusal(format!(
                    "Luna: Another question is open ({}) for {}. Your request needs approval for {}. Answer the open question in Luna, then retry.",
                    h.question.id,
                    guest_fields(&h.question.fields),
                    guest_fields(&question.fields)
                )));
            }
            if state.denied.get(&uid).is_some_and(|(at, delay)| now.duration_since(*at) < *delay)
                || state.last.is_some_and(|t| now.duration_since(t) < INTERVAL)
            {
                return deny("approval busy or rate limited");
            }
            state.last = Some(now);
            let deadline = now + DEADLINE;
            state.held = Some(Hold {
                client: Some(client.try_clone()?),
                key: key.clone(),
                created: now,
                uid,
                question,
                answer,
                deadline,
                link: None,
            });
            (now, deadline)
        };
        loop {
            let mut state = self.0.lock().unwrap();
            let now = state.now();
            state.expire(now);
            if now >= deadline {
                return deny("approval expired");
            }
            if let Some(h) = state.held.as_mut().filter(|h| h.question.id == id)
                && (!connected(client) || short.is_some_and(|limit| now.duration_since(created) >= limit))
            {
                // The proxy retains only the description and canonical
                // identity, never an executable upload or a dead socket.
                h.client = None;
                return deny(RETRY);
            }
            drop(state);
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(true) if connected(client) => return Ok(()),
                Ok(true) => {
                    let mut state = self.0.lock().unwrap();
                    let now = state.now();
                    if !state.draining {
                        state.remember(key, now)
                    }
                    return deny(RETRY);
                }
                Ok(false) => return deny("approval denied"),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if self.0.lock().unwrap().now() >= deadline {
                        return deny("approval expired");
                    }
                    return deny("approval link disconnected");
                }
            }
        }
    }

    pub fn notice(&self, text: String) {
        let mut state = self.0.lock().unwrap();
        if state.notices.len() >= 16 {
            state.notices.pop_front();
        }
        state.notices.push_back(text);
    }
    fn handle(&self, link: u128, command: Command) -> Result<Vec<u8>> {
        let mut state = self.0.lock().unwrap();
        let now = state.now();
        state.expire(now);
        let mut answer = Answer { version: 1, held: None, accepted: false };
        match command {
            Command::Hello {} => {
                return Ok(format!("{{\"version\":1,\"accepted\":true,\"protocol\":{}}}\n", host_bind::CONTROL_REVISION).into_bytes());
            }
            Command::Drain {} => {
                // A different control connection may own the question. Only
                // shutdown can revoke that claim, and it can only deny.
                state.draining = true;
                state.retries.clear();
                state.binds.clear();
                if let Some(hold) = state.held.take()
                    && let Some(mut client) = hold.client
                {
                    client.set_write_timeout(Some(Duration::from_secs(1)))?;
                    let msg = approval_error(&hold.question.fields, "Docker proxy is stopping");
                    let _ = super::wire::message(&mut client, 403, &msg);
                    let _ = client.shutdown(std::net::Shutdown::Write);
                    let _ = hold.answer.try_send(false);
                }
                answer.accepted = true;
            }
            Command::Notices {} => {
                let mut line = serde_json::to_vec(&serde_json::json!({"version":1,"accepted":true,"notices":state.notices}))?;
                line.push(b'\n');
                if line.len() > REPLY_LIMIT {
                    return deny("too many notices");
                }
                state.notices.clear();
                return Ok(line);
            }
            Command::List {} => {
                answer.accepted = true;
                if let Some(h) = state.held.as_mut().filter(|h| now < h.deadline && h.link.is_none_or(|owner| owner == link)) {
                    h.link = Some(link);
                    h.question.age = now.duration_since(h.created).as_secs();
                    h.question.waiting = h.client.as_ref().is_some_and(connected);
                    answer.held = Some(&h.question);
                }
            }
            Command::BindProbe {} => {
                let probe = state.binds.iter_mut().find(|p| p.link.is_none_or(|owner| owner == link)).map(|probe| {
                    probe.link = Some(link);
                    &probe.question
                });
                let mut line = serde_json::to_vec(&serde_json::json!({"version":1,"accepted":true,"probe":probe}))?;
                line.push(b'\n');
                return Ok(line);
            }
            Command::BindResult { id, resolved, blocked_by, networks, network_grants } => {
                if let Some(i) = state.binds.iter().position(|p| p.link == Some(link) && p.question.id == id) {
                    let probe = state.binds.remove(i).unwrap();
                    if let Some(container) = blocked_by {
                        if probe.question.action != host_bind::Action::Reserve
                            || resolved.is_some()
                            || container.len() != 64
                            || !container.bytes().all(|c| c.is_ascii_hexdigit())
                        {
                            return deny("invalid bind refusal");
                        }
                        if let Some(answer) = probe.answers.into_iter().next() {
                            let _ = answer.try_send(Err(Error::Refusal(format!(
                                "Luna could not verify an existing host bind on container {container}. Remove or recreate that container."
                            ))));
                        }
                    } else {
                        let result = ProbeResult { binds: resolved, networks, network_grants };
                        if let Some((last, others)) = probe.answers.split_last() {
                            for answer in others {
                                let _ = answer.try_send(Ok(result.clone()));
                            }
                            let _ = last.try_send(Ok(result));
                        }
                    }
                }
                // A request can time out while the host is resolving it.
                answer.accepted = true;
            }
            Command::BindMissing { .. } => return deny("bind receipt lookup unavailable"),
            Command::Approve { ref id } | Command::Deny { ref id } => {
                if state.held.as_ref().is_some_and(|h| h.link == Some(link) && h.question.id == *id && now < h.deadline) {
                    let hold = state.held.take().unwrap();
                    let approved = matches!(command, Command::Approve { .. });
                    if hold.client.as_ref().is_some_and(connected) {
                        answer.accepted = hold.answer.try_send(approved).is_ok();
                    } else {
                        if approved {
                            state.remember(hold.key, now);
                        }
                        answer.accepted = true;
                    }
                    if answer.accepted {
                        state.answered(hold.uid, approved)
                    }
                }
            }
        }
        encode(&answer)
    }

    #[cfg(test)]
    pub fn serve(&self, stream: UnixStream, uid: u32) -> Result<()> {
        self.serve_with_receipts(stream, uid, |_| Some(Vec::new()))
    }

    pub fn serve_with_receipts(&self, stream: UnixStream, uid: u32, missing: impl Fn(Vec<String>) -> Option<Vec<String>>) -> Result<()> {
        let mut cred = libc::ucred { uid: 0, gid: 0, pid: 0 };
        let mut len = std::mem::size_of_val(&cred) as libc::socklen_t;
        // SAFETY: both output buffers have their stated size and remain
        // live, and the stream owns its file descriptor throughout.
        let rc = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) };
        if rc != 0 || len as usize != std::mem::size_of_val(&cred) || cred.uid != uid {
            return deny("invalid control peer");
        }
        let link = random()?;
        let mut reader = BufReader::new(stream);
        let result = (|| loop {
            let mut buf = Vec::new();
            if reader.by_ref().take(REQUEST_LIMIT).read_until(b'\n', &mut buf)? == 0 {
                return Ok(());
            }
            if !buf.ends_with(b"\n") {
                return deny("invalid control frame");
            }
            let frame: Frame = strict(&buf)?;
            if frame.version != 1 {
                return deny("invalid control version");
            }
            let reply = match frame.command {
                Command::BindMissing { ids } => {
                    if ids.is_empty() || ids.len() > 64 || ids.iter().any(|id| id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()))
                    {
                        return deny("invalid bind receipt lookup");
                    }
                    let mut line = serde_json::to_vec(&serde_json::json!({"version":1,"accepted":true,"missing":missing(ids)}))?;
                    line.push(b'\n');
                    line
                }
                command => self.handle(link, command)?,
            };
            reader.get_mut().write_all(&reply)?;
        })();
        let mut state = self.0.lock().unwrap();
        if state.held.as_ref().is_some_and(|h| h.link == Some(link)) {
            state.held = None
        }
        state.binds.retain(|probe| probe.link != Some(link));
        result
    }
}

/// One native exec owns one socket. A stuck or detached Docker exec
/// cannot keep a claim alive after the native heartbeat stops.
pub fn relay() -> std::io::Result<()> {
    use std::io::{self, Error};
    let mut socket = BufReader::new(UnixStream::connect("/control/control.sock")?);
    let mut input = io::stdin().lock();
    let mut line = Vec::new();
    loop {
        // SAFETY: this helper is a single-purpose process. SIGALRM's
        // default action closes both file descriptors, including on a
        // partially delivered frame or a blocked write.
        unsafe { libc::alarm(10) };
        line.clear();
        if input.by_ref().take(REQUEST_LIMIT).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if !line.ends_with(b"\n") {
            return Err(Error::other("invalid control request"));
        }
        socket.get_mut().write_all(&line)?;
        line.clear();
        socket.by_ref().take(REPLY_LIMIT as u64).read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\n") {
            return Err(Error::other("invalid control reply"));
        }
        io::stdout().write_all(&line)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn net_join_grant_reads_share_only_an_unclaimed_lookup() {
        let control = Control::default();
        thread::scope(|s| {
            let first = s.spawn(|| control.network_grants("guest"));
            let second = s.spawn(|| control.network_grants("guest"));
            let wait_for = |probe_count, callers| {
                let start = Instant::now();
                loop {
                    let state = control.0.lock().unwrap();
                    if state.binds.len() == probe_count && state.binds.back().is_some_and(|p| p.answers.len() == callers) {
                        break;
                    }
                    drop(state);
                    assert!(start.elapsed() < Duration::from_secs(2));
                    thread::sleep(Duration::from_millis(5));
                }
            };
            let claim = || {
                let reply: serde_json::Value = serde_json::from_slice(&control.handle(42, Command::BindProbe {}).unwrap()).unwrap();
                reply["probe"]["id"].as_str().unwrap().to_string()
            };
            let reply = |id, grants| {
                control
                    .handle(42, Command::BindResult { id, resolved: None, blocked_by: None, networks: None, network_grants: Some(grants) })
                    .unwrap();
            };
            wait_for(1, 2);
            let before = claim();
            let fresh = s.spawn(|| control.network_grants("guest"));
            wait_for(2, 1);
            let id = "a".repeat(64);
            reply(before, vec![id.clone()]);
            assert_eq!(first.join().unwrap().unwrap().as_slice(), std::slice::from_ref(&id));
            assert_eq!(second.join().unwrap().unwrap(), vec![id]);
            reply(claim(), Vec::new());
            assert!(fresh.join().unwrap().unwrap().is_empty());
        });
    }

    #[test]
    fn host_bind_resolved_paths_are_private_until_approval() {
        let fields =
            vec![format!("{}D:\\private mounted at /fixture (read-only)", host_bind::DESCRIPTION_PREFIX), "Host networking".into()];
        let refused = approval_error(&fields, "approval denied");
        assert!(refused.contains("a Windows host bind"));
        assert!(refused.contains("Host networking"));
        assert!(!refused.contains("private") && !refused.contains("/fixture"));
    }

    fn test_key() -> Key {
        Key { environment: "guest".into(), peer: (1000, 1000), digest: [1; 32] }
    }
    fn pending(c: &Arc<Control>) -> (UnixStream, thread::JoinHandle<Result<()>>, String) {
        let (client, proxy) = UnixStream::pair().unwrap();
        let other = c.clone();
        let handle = thread::spawn(move || other.wait(&proxy, test_key(), vec!["Privileged".into()], Details::default(), None));
        let id = loop {
            let answer: serde_json::Value = serde_json::from_slice(&c.handle(42, Command::List {}).unwrap()).unwrap();
            if let Some(id) = answer["held"]["id"].as_str() {
                break id.to_string();
            }
            assert!(!handle.is_finished());
            thread::sleep(Duration::from_millis(5));
        };
        (client, handle, id)
    }

    #[test]
    fn replacement_explicitly_denies_a_claimed_request_before_stopping() {
        let c = Arc::new(Control::default());
        let (mut client, handle, id) = pending(&c);
        c.handle(99, Command::Drain {}).unwrap();
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");
        assert!(handle.join().unwrap().is_err());
        let reply: serde_json::Value = serde_json::from_slice(&c.handle(42, Command::Approve { id }).unwrap()).unwrap();
        assert_eq!(reply["accepted"], false);
        assert!(c.0.lock().unwrap().draining);
    }

    #[test]
    fn approve_only_on_listing_link_once_then_rate_limit() {
        let c = Arc::new(Control::default());
        let (client, handle, id) = pending(&c);
        assert!(c.wait(&client, test_key(), vec![], Details::default(), None).is_err());
        let approve = |link, id| {
            let response = c.handle(link, Command::Approve { id }).unwrap();
            serde_json::from_slice::<serde_json::Value>(&response).unwrap()["accepted"] == true
        };
        assert!(!approve(42, "wrong".into()));
        assert!(!approve(41, id.clone()));
        assert!(approve(42, id.clone()));
        assert!(!approve(42, id));
        handle.join().unwrap().unwrap();
        assert!(matches!(
            c.wait(&client, test_key(), vec![], Details::default(), None),
            Err(Error::Denied("approval busy or rate limited"))
        ));
    }

    #[test]
    fn denied_expired_and_disconnected() {
        let c = Arc::new(Control::default());
        let (_client, handle, id) = pending(&c);
        c.handle(42, Command::Deny { id }).unwrap();
        assert!(handle.join().unwrap().is_err());
        let c = Arc::new(Control::default());
        let (client, handle, _) = pending(&c);
        drop(client);
        assert!(matches!(handle.join().unwrap(), Err(Error::Denied(RETRY))));
        assert!(c.0.lock().unwrap().held.is_some());
        let c = Arc::new(Control::default());
        let (_client, handle, id) = pending(&c);
        c.0.lock().unwrap().offset = DEADLINE;
        assert!(matches!(handle.join().unwrap(), Err(Error::Denied("approval expired"))));
        let reply: serde_json::Value = serde_json::from_slice(&c.handle(42, Command::Approve { id }).unwrap()).unwrap();
        assert_eq!(reply["accepted"], false);
        assert!(c.0.lock().unwrap().retries.is_empty());
    }
    #[test]
    fn new_late_approval_evicts_the_oldest_at_capacity() {
        let mut state = State::default();
        let now = Instant::now();
        let key = |n| Key { digest: [n; 32], ..test_key() };
        for n in (0..=128).rev() {
            state.remember(key(n), now + Duration::from_secs(128 - u64::from(n)));
        }
        assert_eq!(state.retries.len(), 128);
        assert!(!state.retries.contains_key(&key(128)));
        assert!(state.retries.contains_key(&key(0)));
        state.remember(key(0), now + Duration::from_secs(129));
        assert_eq!(state.retries.len(), 128);
    }

    #[test]
    fn late_approval_is_peer_scoped_single_use_and_expires() {
        for changed in 0..5 {
            let c = Arc::new(Control::default());
            let (client, handle, id) = pending(&c);
            drop(client);
            assert!(handle.join().unwrap().is_err());
            c.0.lock().unwrap().offset = Duration::from_secs(20);
            let held: serde_json::Value = serde_json::from_slice(&c.handle(42, Command::List {}).unwrap()).unwrap();
            assert_eq!(held["held"]["waiting"], false);
            assert_eq!(held["held"]["age"], 20);
            c.handle(42, Command::Approve { id }).unwrap();
            let (server, _client) = UnixStream::pair().unwrap();
            let mut key = test_key();
            match changed {
                1 => key.peer.0 += 1,
                2 => key.environment.push('x'),
                3 => key.digest[4] += 1,
                4 => c.0.lock().unwrap().offset += DEADLINE,
                _ => (),
            }
            let attempt = || c.wait(&server, key.clone(), vec!["Privileged".into()], Details::default(), Some(Duration::ZERO));
            if changed == 0 {
                attempt().unwrap();
            }
            assert!(matches!(attempt(), Err(Error::Denied(RETRY))));
            assert!(c.0.lock().unwrap().held.is_some());
        }
    }

    #[test]
    fn short_client_detaches_but_operator_can_still_answer() {
        let c = Control::default();
        let (server, _client) = UnixStream::pair().unwrap();
        let retry = c.wait(&server, test_key(), vec!["Privileged".into()], Details::default(), Some(Duration::ZERO));
        assert!(matches!(retry, Err(Error::Denied(RETRY))));
        let listed: serde_json::Value = serde_json::from_slice(&c.handle(7, Command::List {}).unwrap()).unwrap();
        let id = listed["held"]["id"].as_str().unwrap().to_string();
        let another = c.wait(&server, test_key(), vec!["host".into()], Details::default(), Some(Duration::ZERO));
        assert!(matches!(another,Err(Error::Refusal(ref detail)) if detail.contains(&id)&&detail.contains("Privileged")));
        c.handle(7, Command::Deny { id }).unwrap();
        assert!(c.0.lock().unwrap().retries.is_empty());
    }

    #[test]
    fn limits_include_escaping_and_line_ending() {
        let mut question = Question {
            age: 0,
            waiting: true,
            id: String::new(),
            environment: String::new(),
            fields: vec!["\n".repeat(2000)],
            details: Details::default(),
        };
        let size = |q: &Question| encode(&Answer { version: 1, held: Some(q), accepted: true }).map(|s| s.len());
        question.details.image = "a".repeat(REPLY_LIMIT - size(&question).unwrap());
        assert_eq!(size(&question).unwrap(), REPLY_LIMIT);
        question.details.image.push('x');
        assert!(size(&question).is_err());
        for len in [REQUEST_LIMIT, REQUEST_LIMIT + 1] {
            let (mut client, server) = UnixStream::pair().unwrap();
            let mut line = br#"{"version":1,"command":{"op":"list"}}"#.to_vec();
            line.resize(len as usize - 1, b' ');
            line.push(b'\n');
            client.write_all(&line).unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            assert_eq!(Control::default().serve(server, peer(&client).unwrap().0).is_ok(), len == REQUEST_LIMIT);
        }
    }

    #[test]
    fn notices_are_bounded_and_do_not_claim_holds() {
        let c = Arc::new(Control::default());
        let (_client, handle, id) = pending(&c);
        for i in 0..20 {
            c.notice(i.to_string())
        }
        let drain = || serde_json::from_slice::<serde_json::Value>(&c.handle(51, Command::Notices {}).unwrap()).unwrap();
        let reply = drain();
        assert_eq!(reply["notices"].as_array().unwrap().len(), 16);
        assert_eq!(reply["notices"][0], "4");
        assert_eq!(drain()["notices"], serde_json::json!([]));
        c.handle(42, Command::Approve { id }).unwrap();
        handle.join().unwrap().unwrap()
    }
    #[test]
    fn backoff_is_per_uid_and_resets() {
        let mut state = State::default();
        for seconds in [5, 10, 20, 40, 80, 160, 300, 300] {
            state.answered(1, false);
            assert_eq!(state.denied[&1].1, Duration::from_secs(seconds));
        }
        state.answered(2, false);
        state.answered(1, true);
        assert!(!state.denied.contains_key(&1));
        assert_eq!(state.denied[&2].1, INTERVAL);
    }

    #[test]
    fn peer_and_version_checked() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let c = Control::default();
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        assert!(matches!(c.serve(server.try_clone().unwrap(), !uid), Err(Error::Denied("invalid control peer"))));
        client.write_all(b"{\"version\":2,\"command\":{\"op\":\"list\"}}\n").unwrap();
        assert!(matches!(c.serve(server, uid), Err(Error::Denied("invalid control version"))));
    }
}
