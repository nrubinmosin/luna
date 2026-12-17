//! An independent native-to-sidecar pipe per current receipt. No guest
//! messages, workspace routing or retry grants participate in approval.
use super::{
    driver::sidecar,
    store::{Entry, Store},
    EnvironmentId,
};
use crate::{corelink::transport::Relay, coreproc};
use luna_window::dialogs::held::Question;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, LazyLock, Mutex,
};
use std::time::{Duration, Instant};

const INVALID: &str = "The held Docker request is no longer available.";
const LIMIT: usize = 16;
const DEADLINE: Duration = Duration::from_secs(600);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Answer {
    environment: EnvironmentId,
    id: String,
    allow: bool,
}

struct Pending {
    owner: u64,
    id: String,
    at: Instant,
    response: Option<bool>,
}
type PendingMap = HashMap<EnvironmentId, Pending>;
static PENDING: LazyLock<Mutex<PendingMap>> = LazyLock::new(Default::default);

fn register(map: &mut PendingMap, env: EnvironmentId, owner: u64, id: String) -> Result<(), String> {
    if map.len() >= LIMIT || map.contains_key(&env) {
        return Err(INVALID.into());
    }
    map.insert(env, Pending { owner, id, at: Instant::now(), response: None });
    Ok(())
}

fn decide(map: &mut PendingMap, owner: u64, a: Answer) -> Result<(), String> {
    let p = map
        .get_mut(&a.environment)
        .filter(|p| owner != 0 && p.owner == owner && p.id == a.id && p.at.elapsed() < DEADLINE && p.response.is_none())
        .ok_or(INVALID)?;
    p.response = Some(a.allow);
    Ok(())
}

pub(super) fn answer(owner: u64, a: Answer) -> Result<(), String> {
    decide(&mut PENDING.lock().unwrap(), owner, a)
}

struct Claim {
    env: EnvironmentId,
    id: String,
    window: u64,
}

impl Claim {
    fn take(entry: &Entry, q: &Question) -> Result<Self, String> {
        let env = entry.record.id.clone();
        let window = coreproc::approval_window().ok_or(INVALID)?;
        register(&mut PENDING.lock().unwrap(), env.clone(), window, q.id.clone())?;
        let claim = Self { env, id: q.id.clone(), window };
        if !coreproc::held_request(window, json!({"name":entry.record.name,"id":q.id,"question":q})) {
            return Err(INVALID.into());
        }
        Ok(claim)
    }

    fn result(&self) -> Result<Option<bool>, String> {
        if coreproc::approval_window() != Some(self.window) {
            return Err(INVALID.into());
        }
        let map = PENDING.lock().unwrap();
        let p = map.get(&self.env).filter(|p| p.at.elapsed() < DEADLINE && self.id == p.id).ok_or(INVALID)?;
        Ok(p.response)
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        PENDING.lock().unwrap().remove(&self.env);
        coreproc::held_request(self.window, json!({"id":self.id}));
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    version: u32,
    accepted: bool,
    held: Option<Question>,
}

fn read(reader: &mut impl BufRead, env: &EnvironmentId) -> Result<Option<Question>, String> {
    let mut line = Vec::new();
    reader.take(16384).read_until(b'\n', &mut line).map_err(|_| INVALID)?;
    if !line.ends_with(b"\n") {
        return Err(INVALID.into());
    }
    let reply: Reply = serde_json::from_slice(&line).map_err(|_| INVALID)?;
    if reply.version != 1 || !reply.accepted || reply.held.as_ref().is_some_and(|q| q.environment != *env || !q.valid()) {
        return Err(INVALID.into());
    }
    Ok(reply.held)
}

pub(super) struct Watch {
    down: Arc<AtomicBool>,
    _lifetime: mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}
impl Watch {
    pub fn offline(&self) -> bool {
        self.down.load(Ordering::Acquire)
    }
    pub fn finished(&self) -> bool {
        self.thread.is_finished()
    }
}

pub(super) fn watch(entry: &Entry) -> Option<Watch> {
    #[cfg(luna_test)]
    if std::env::var_os("LUNA_TEST_PROXY_ANSWERS").is_some() {
        return None;
    }
    if !entry.ready || entry.recovery || entry.removal.is_some() || entry.update.is_some() || entry.sidecar.is_none() {
        return None;
    }
    let entry = entry.clone();
    let down = Arc::new(AtomicBool::new(false));
    let state = down.clone();
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("luna-sidecar".into())
        .spawn(move || {
            let mut delay = 1;
            loop {
                let at = Instant::now();
                let _ = listen(&entry, &rx, &state);
                state.store(entry.sidecar.as_ref().unwrap().process.is_some(), Ordering::Release);
                if at.elapsed() > Duration::from_secs(30) {
                    delay = 1
                }
                if !matches!(rx.recv_timeout(Duration::from_secs(delay)), Err(mpsc::RecvTimeoutError::Timeout)) {
                    return;
                }
                delay = (delay * 2).min(30);
            }
        })
        .ok()?;
    Some(Watch { down, _lifetime: tx, thread })
}

fn listen(e: &Entry, rx: &mpsc::Receiver<()>, down: &AtomicBool) -> Result<(), String> {
    let (relay, out, mut input) = Relay::spawn(sidecar::control(e)?).map_err(|_| INVALID)?;
    let mut reader = BufReader::new(out);
    let stop = relay.stop();
    std::thread::scope(|scope| {
        let (beat, timer) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .spawn_scoped(scope, move || loop {
                match timer.recv_timeout(Duration::from_secs(7)) {
                    Ok(()) => (),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        stop.close();
                        return;
                    }
                    Err(_) => return,
                }
            })
            .map_err(|_| INVALID)?;
        let exchange = |command: Value| {
            writeln!(input, "{}", json!({"version":1,"command":command})).map_err(|_| INVALID)?;
            let q = read(&mut reader, &e.record.id)?;
            let _ = beat.try_send(());
            Ok::<_, String>(q)
        };
        serve(
            rx,
            down,
            exchange,
            |q| Claim::take(e, q),
            Claim::result,
            || {
                // A registry change invalidates approval even before the
                // next fleet scan has retired this worker.
                let snapshot = Store::snapshot(&crate::paths::data_dir())?;
                Ok(snapshot.iter().any(|r| {
                    r.record.id == e.record.id && super::driver::lifecycle::fingerprint(r) == super::driver::lifecycle::fingerprint(e)
                }))
            },
        )
    })
}

fn serve(
    rx: &mpsc::Receiver<()>,
    down: &AtomicBool,
    mut exchange: impl FnMut(Value) -> Result<Option<Question>, String>,
    take: impl Fn(&Question) -> Result<Claim, String>,
    result: impl Fn(&Claim) -> Result<Option<bool>, String>,
    current_receipt: impl Fn() -> Result<bool, String>,
) -> Result<(), String> {
    let mut pending: Option<Claim> = None;
    let mut waiting = false;
    loop {
        if !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            return Ok(());
        }
        let current = exchange(json!({"op":"list"}))?;
        down.store(false, Ordering::Release);
        if pending.as_ref().map(|p| &p.id) != current.as_ref().map(|q| &q.id) {
            pending = None;
            if let Some(q) = current {
                pending = Some(take(&q)?);
                waiting = q.waiting;
            }
        } else if let (Some(claim), Some(q)) = (&pending, current.as_ref().filter(|q| q.waiting != waiting)) {
            // Update only the existing dialog on the original attachment.
            if !coreproc::held_request(claim.window, json!({"id":q.id,"question":q})) {
                return Err(INVALID.into());
            }
            waiting = q.waiting;
        }
        if let Some(claim) = &pending {
            if let Some(allow) = result(claim)? {
                if !current_receipt()? || !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) || result(claim)? != Some(allow) {
                    return Err(INVALID.into());
                }
                exchange(json!({"op":if allow{"approve"}else{"deny"},"id":claim.id}))?;
                pending = None;
            }
        }
        if !matches!(rx.recv_timeout(Duration::from_millis(400)), Err(mpsc::RecvTimeoutError::Timeout)) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn listening_drops_claim_on_disconnect_replacement_and_reply() {
        for mode in ["approve", "deny", "replaced", "disconnect"] {
            let env = super::super::fresh_id();
            let id = "e".repeat(32);
            let question =
                json!({"id":id,"environment":env,"fields":["privileged"],"image":"img","command":[],"entrypoint":[],"target":"test"});
            let (tx, rx) = mpsc::channel();
            let mut sent = vec![];
            let down = AtomicBool::new(true);
            let result = serve(
                &rx,
                &down,
                |command| {
                    sent.push(command["op"].as_str().unwrap().to_string());
                    if sent.len() == 1 {
                        Ok(Some(serde_json::from_value(question.clone()).unwrap()))
                    } else {
                        assert_eq!(command["id"], id);
                        tx.send(()).unwrap();
                        Ok(None)
                    }
                },
                |q| {
                    register(&mut PENDING.lock().unwrap(), env.clone(), 42, q.id.clone())?;
                    Ok(Claim { window: 42, env: env.clone(), id: q.id.clone() })
                },
                |_| if mode == "disconnect" { Err(INVALID.into()) } else { Ok(Some(mode == "approve")) },
                || Ok(mode != "replaced"),
            );
            if matches!(mode, "approve" | "deny") {
                result.unwrap();
                assert_eq!(sent, ["list", mode]);
            } else {
                assert!(result.is_err());
                assert_eq!(sent, ["list"]);
            }
            assert!(!down.load(Ordering::Acquire));
            assert!(!PENDING.lock().unwrap().contains_key(&env));
        }
    }

    #[test]
    fn only_the_claiming_window_can_answer_once_before_expiry() {
        let mut map = PendingMap::new();
        let env = super::super::fresh_id();
        let id = "c".repeat(32);
        let a = || Answer { environment: env.clone(), id: id.clone(), allow: true };
        register(&mut map, env.clone(), 5, id.clone()).unwrap();
        assert!(register(&mut map, env.clone(), 6, "other".into()).is_err());
        for _ in 1..LIMIT {
            register(&mut map, super::super::fresh_id(), 5, id.clone()).unwrap();
        }
        assert!(register(&mut map, super::super::fresh_id(), 5, id.clone()).is_err());
        assert!(decide(&mut map, 6, a()).is_err());
        assert!(decide(&mut map, 5, Answer { id: "b".repeat(32), ..a() }).is_err());
        assert!(decide(&mut map, 5, Answer { environment: super::super::fresh_id(), ..a() }).is_err());
        decide(&mut map, 5, a()).unwrap();
        assert!(decide(&mut map, 5, a()).is_err());
        let p = map.get_mut(&env).unwrap();
        p.response = None;
        p.at -= DEADLINE;
        assert!(decide(&mut map, 5, a()).is_err());
    }

    #[test]
    fn control_refuses_wrong_environment_and_unbounded_or_unknown_frames() {
        let env = super::super::fresh_id();
        let mut q = json!({"version":1,"accepted":true,"held":{"id":"a".repeat(32),"environment":env,"fields":["privileged"],"image":"img","command":[],"entrypoint":[],"target":"test"}});
        let check = |v: &Value| read(&mut format!("{v}\n").as_bytes(), &env);
        assert!(check(&q).unwrap().is_some());
        q["held"]["environment"] = json!(super::super::fresh_id());
        assert!(check(&q).is_err());
        q["held"] = Value::Null;
        q["host"] = json!(1);
        assert!(check(&q).is_err());
        assert!(read(&mut vec![b' '; 16385].as_slice(), &env).is_err());
    }
}
