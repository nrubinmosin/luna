//! One held exchange. Listing claims it for that control connection.
//! Disconnecting the connection before answering cancels the exchange.
use super::{Error, Result, deny, strict};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::{
    Mutex,
    mpsc::{self, SyncSender},
};
use std::time::{Duration, Instant};

const REQUEST_LIMIT: u64 = 1024;
const REPLY_LIMIT: usize = 16384;
const DEADLINE: Duration = Duration::from_secs(55);
const INTERVAL: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    List {},
    Notices {},
    Drain {},
    Approve { id: String },
    Deny { id: String },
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
}

#[derive(Serialize)]
struct Question {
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
struct Hold {
    client: UnixStream,
    uid: u32,
    question: Question,
    deadline: Instant,
    answer: SyncSender<bool>,
    link: Option<u128>,
}
#[derive(Default)]
struct State {
    draining: bool,
    held: Option<Hold>,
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

fn peer_uid(stream: &UnixStream) -> Result<u32> {
    let mut cred = libc::ucred { uid: 0, gid: 0, pid: 0 };
    let mut len = std::mem::size_of_val(&cred) as libc::socklen_t;
    // SAFETY: both output buffers have their stated size and remain
    // live, and the stream owns its file descriptor throughout.
    let rc = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) };
    if rc != 0 || len as usize != std::mem::size_of_val(&cred) {
        return deny("invalid control peer");
    }

    Ok(cred.uid)
}

impl State {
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
        self.denied.insert(uid, (Instant::now(), delay));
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

impl Control {
    pub fn draining(&self) -> bool {
        self.0.lock().unwrap().draining
    }

    pub fn hold(&self, client: &super::wire::Reader, environment: &str, fields: Vec<String>, details: Details) -> Result<()> {
        if fields.is_empty() {
            return Ok(());
        }
        if !client.buffer().is_empty() {
            return deny("unexpected data while waiting");
        }
        self.wait(client.get_ref(), environment, fields, details, DEADLINE)
    }

    fn wait(&self, client: &UnixStream, environment: &str, fields: Vec<String>, details: Details, timeout: Duration) -> Result<()> {
        let uid = peer_uid(client)?;
        let (answer, rx) = mpsc::sync_channel(1);
        let id = format!("{:032x}", random()?);
        let deadline = Instant::now() + timeout;
        let question = Question { id: id.clone(), environment: environment.into(), fields, details };
        encode(&Answer { version: 1, held: Some(&question), accepted: true })?;
        {
            let mut state = self.0.lock().unwrap();
            if state.draining
                || state.denied.get(&uid).is_some_and(|(at, delay)| at.elapsed() < *delay)
                || state.held.is_some()
                || state.last.is_some_and(|t| t.elapsed() < INTERVAL)
            {
                return deny("approval busy or rate limited");
            }
            state.last = Some(Instant::now());
            state.held = Some(Hold { client: client.try_clone()?, uid, question, answer, deadline, link: None });
        }
        let result = loop {
            if !connected(client) {
                break deny("client disconnected");
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else { break deny("approval expired") };
            match rx.recv_timeout(left.min(Duration::from_millis(100))) {
                Ok(true) if Instant::now() < deadline && connected(client) => break Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                _ => break deny("approval denied or canceled"),
            }
        };
        let mut state = self.0.lock().unwrap();
        if state.held.as_ref().is_some_and(|h| h.question.id == id) {
            state.held = None
        }
        result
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
        let mut answer = Answer { version: 1, held: None, accepted: false };
        match command {
            Command::Drain {} => {
                // A different control connection may own the question. Only
                // shutdown can revoke that claim, and it can only deny.
                state.draining = true;
                if let Some(mut hold) = state.held.take() {
                    hold.client.set_write_timeout(Some(Duration::from_secs(1)))?;
                    let _ = super::wire::message(&mut hold.client, 403, "Docker proxy is stopping");
                    let _ = hold.client.shutdown(std::net::Shutdown::Write);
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
                if let Some(h) = state.held.as_mut().filter(|h| Instant::now() < h.deadline && h.link.is_none_or(|owner| owner == link)) {
                    h.link = Some(link);
                    answer.held = Some(&h.question);
                }
            }
            Command::Approve { ref id } | Command::Deny { ref id } => {
                if state.held.as_ref().is_some_and(|h| h.link == Some(link) && h.question.id == *id && Instant::now() < h.deadline) {
                    let hold = state.held.take().unwrap();
                    let approved = matches!(command, Command::Approve { .. });
                    answer.accepted = hold.answer.try_send(approved).is_ok();
                    if answer.accepted {
                        state.answered(hold.uid, approved)
                    }
                }
            }
        }
        encode(&answer)
    }

    pub fn serve(&self, stream: UnixStream, uid: u32) -> Result<()> {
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
            reader.get_mut().write_all(&self.handle(link, frame.command)?)?;
        })();
        let mut state = self.0.lock().unwrap();
        if state.held.as_ref().is_some_and(|h| h.link == Some(link)) {
            state.held = None
        }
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

    fn pending(c: &Arc<Control>) -> (UnixStream, thread::JoinHandle<Result<()>>, String) {
        let (client, proxy) = UnixStream::pair().unwrap();
        let other = c.clone();
        let handle =
            thread::spawn(move || other.wait(&proxy, "guest", vec!["Privileged".into()], Details::default(), Duration::from_secs(3)));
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
        assert!(c.wait(&client, "guest", vec![], Details::default(), DEADLINE).is_err());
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
            c.wait(&client, "guest", vec![], Details::default(), DEADLINE),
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
        assert!(matches!(handle.join().unwrap(), Err(Error::Denied("client disconnected"))));
        let (client, _peer) = UnixStream::pair().unwrap();
        assert!(matches!(
            Control::default().wait(&client, "guest", vec![], Details::default(), Duration::from_millis(10)),
            Err(Error::Denied("approval expired"))
        ));
    }

    #[test]
    fn limits_include_escaping_and_line_ending() {
        let mut question =
            Question { id: String::new(), environment: String::new(), fields: vec!["\n".repeat(2000)], details: Details::default() };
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
            assert_eq!(Control::default().serve(server, peer_uid(&client).unwrap()).is_ok(), len == REQUEST_LIMIT);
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
