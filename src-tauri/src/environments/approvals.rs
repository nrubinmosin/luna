//! An independent native-to-sidecar pipe per current receipt. No guest
//! messages, workspace routing or retry grants participate in approval.
use super::{
    driver::{lifecycle::fingerprint, sidecar},
    store::{Entry, Store},
    EnvironmentId,
};
use crate::{corelink::transport::Relay, coreproc};
use luna_docker_proxy::host_bind::{Action, Probe, Resolved};
use luna_docker_proxy::net_join::{valid_id, Network, DNS_CONFLICT, LIMIT as NETWORK_LIMIT};
use luna_window::dialogs::held::{NetworkJoin, Question};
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
    #[serde(default)]
    remember: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Decision {
    Deny,
    Once,
    Remember { folders: bool },
}

struct Pending {
    owner: u64,
    id: String,
    at: Instant,
    response: Option<Decision>,
    dispatched: bool,
    remember_folders: Vec<String>,
    networks: Vec<NetworkJoin>,
    saved: Option<mpsc::SyncSender<Result<(), String>>>,
}
type PendingMap = HashMap<EnvironmentId, Pending>;
static PENDING: LazyLock<Mutex<PendingMap>> = LazyLock::new(Default::default);

fn register(map: &mut PendingMap, env: EnvironmentId, owner: u64, q: &Question) -> Result<(), String> {
    if map.len() >= LIMIT || map.contains_key(&env) {
        return Err(INVALID.into());
    }
    map.insert(
        env,
        Pending {
            owner,
            id: q.id.clone(),
            at: Instant::now(),
            response: None,
            dispatched: false,
            remember_folders: q.remember_folders.clone(),
            networks: q.networks.clone(),
            saved: None,
        },
    );
    Ok(())
}

fn decide(map: &mut PendingMap, owner: u64, a: Answer) -> Result<Option<mpsc::Receiver<Result<(), String>>>, String> {
    let p = map
        .get_mut(&a.environment)
        .filter(|p| owner != 0 && p.owner == owner && p.id == a.id && p.at.elapsed() < DEADLINE && p.response.is_none())
        .ok_or(INVALID)?;
    if a.remember && (!a.allow || p.remember_folders.is_empty() || !cfg!(windows)) {
        return Err("These host-read folders cannot be remembered.".into());
    }
    if a.allow && (a.remember || !p.networks.is_empty()) {
        let (saved, rx) = mpsc::sync_channel(1);
        p.saved = Some(saved);
        p.response = Some(Decision::Remember { folders: a.remember });
        Ok(Some(rx))
    } else {
        p.response = Some(if a.allow { Decision::Once } else { Decision::Deny });
        Ok(None)
    }
}

pub(super) fn answer(owner: u64, a: Answer) -> Result<(), String> {
    let (env, id) = (a.environment.clone(), a.id.clone());
    let result = decide(&mut PENDING.lock().unwrap(), owner, a)?;
    if let Some(result) = result {
        match result.recv_timeout(Duration::from_secs(8)) {
            Ok(saved) => saved,
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(INVALID.into()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let mut pending = PENDING.lock().unwrap();
                if let Ok(saved) = result.try_recv() {
                    return saved;
                }
                if let Some(p) = pending.get_mut(&env).filter(|p| p.owner == owner && p.id == id) {
                    if p.dispatched {
                        return Err("Approval delivery already began. Check in Environments whether it was saved.".into());
                    }
                    p.response = Some(Decision::Deny);
                    p.saved = None;
                }
                Err(INVALID.into())
            }
        }
    } else {
        Ok(())
    }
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
        register(&mut PENDING.lock().unwrap(), env.clone(), window, q)?;
        let claim = Self { env, id: q.id.clone(), window };
        if !coreproc::held_request(window, json!({"name":entry.record.name,"id":q.id,"question":q})) {
            return Err(INVALID.into());
        }
        Ok(claim)
    }

    fn result(&self) -> Result<Option<Decision>, String> {
        if coreproc::approval_window() != Some(self.window) {
            return Err(INVALID.into());
        }
        let map = PENDING.lock().unwrap();
        let p = map.get(&self.env).filter(|p| p.at.elapsed() < DEADLINE && self.id == p.id).ok_or(INVALID)?;
        Ok(p.response)
    }

    fn begin_remember(&self) -> bool {
        let mut map = PENDING.lock().unwrap();
        let Some(p) = map.get_mut(&self.env).filter(|p| p.id == self.id && matches!(p.response, Some(Decision::Remember { .. }))) else {
            return false;
        };
        p.dispatched = true;
        true
    }

    fn remember(&self, entry: &Entry) -> Result<(), String> {
        let (networks, _folders) = {
            let pending = PENDING.lock().unwrap();
            let p = pending.get(&self.env).filter(|p| p.id == self.id).ok_or(INVALID)?;
            let Some(Decision::Remember { folders }) = p.response else { return Err(INVALID.into()) };
            (p.networks.iter().map(|n| n.id.clone()).collect::<Vec<_>>(), folders.then(|| p.remember_folders.clone()))
        };
        let saved = (|| {
            let networks = super::net_join::verify_networks(entry, &networks)?;
            #[cfg(windows)]
            let folders = _folders.as_deref().map(super::host_read::verify_folders).transpose()?.unwrap_or_default();
            #[cfg(not(windows))]
            let folders = Vec::new();
            keep(&crate::paths::data_dir(), entry, networks, folders)
        })()
        .map_err(|why| if networks.is_empty() { format!("Docker accepted the one-time approval. {why}") } else { why });
        if let Some(reply) = PENDING.lock().unwrap().get_mut(&self.env).and_then(|p| p.saved.take()) {
            let _ = reply.try_send(saved);
        }
        Ok(())
    }
}

/// What an approval is to be remembered as, kept with the environment it was
/// asked for as it stood then, and only while that is not being removed.
pub(super) fn keep(
    root: &std::path::Path,
    entry: &Entry,
    networks: Vec<super::store::NetworkGrant>,
    folders: Vec<String>,
) -> Result<(), String> {
    let receipt = fingerprint(entry);
    Store::give_grants(
        root,
        &entry.record.id,
        |current| fingerprint(current) == receipt,
        |grants| {
            super::net_join::add_networks(grants, networks)?;
            #[cfg(windows)]
            super::host_read::add_folders(grants, folders)?;
            #[cfg(not(windows))]
            let _ = folders;
            Ok(())
        },
    )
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
    probe: Option<Probe>,
    #[cfg_attr(not(windows), allow(dead_code))]
    missing: Option<Vec<String>>,
}

fn read(reader: &mut impl BufRead, env: &EnvironmentId) -> Result<Reply, String> {
    let mut line = Vec::new();
    reader.take(16384).read_until(b'\n', &mut line).map_err(|_| INVALID)?;
    if !line.ends_with(b"\n") {
        return Err(INVALID.into());
    }
    let reply: Reply = serde_json::from_slice(&line).map_err(|_| INVALID)?;
    if reply.version != 1
        || !reply.accepted
        || reply.held.as_ref().is_some_and(|q| q.environment != *env || !q.valid())
        || reply.probe.as_ref().is_some_and(|probe| {
            probe.environment != env.as_str()
                || probe.id.len() != 32
                || !probe.id.bytes().all(|c| c.is_ascii_hexdigit())
                || match probe.action {
                    Action::NetworkCheck | Action::NetworkVerify => {
                        !probe.binds.is_empty()
                            || !(1..=NETWORK_LIMIT).contains(&probe.network_ids.len())
                            || probe.network_ids.iter().any(|id| !valid_id(id))
                            || !probe.network_join.as_ref().is_some_and(|join| join.valid(&probe.network_ids))
                    }
                    Action::Commit | Action::Release => {
                        !probe.binds.is_empty() || !probe.network_ids.is_empty() || probe.network_join.is_some()
                    }
                    _ => !(1..=32).contains(&probe.binds.len()) || !probe.network_ids.is_empty() || probe.network_join.is_some(),
                }
        })
    {
        return Err(INVALID.into());
    }
    Ok(reply)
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
        let mut exchange = |command: Value| {
            writeln!(input, "{}", json!({"version":1,"command":command})).map_err(|_| INVALID)?;
            let q = read(&mut reader, &e.record.id)?;
            let _ = beat.try_send(());
            Ok::<_, String>(q)
        };
        let current_receipt = || {
            // A registry change invalidates approval even before the
            // next fleet scan has retired this worker.
            let snapshot = Store::snapshot(&crate::paths::data_dir())?;
            Ok(snapshot.iter().any(|r| r.record.id == e.record.id && fingerprint(r) == fingerprint(e)))
        };
        let mut offers = HashMap::new();
        let mut network_offers = HashMap::new();
        let mut grant_refresh: Option<Instant> = None;
        #[cfg(windows)]
        let mut last_reconcile = Instant::now();
        serve(
            rx,
            down,
            |command| {
                if command["op"] == "list" && grant_refresh.is_none_or(|last| last.elapsed() >= Duration::from_secs(1)) {
                    let started = Instant::now();
                    let ids =
                        if current_receipt().unwrap_or(false) { super::net_join::visible_ids(e).unwrap_or_default() } else { Vec::new() };
                    // A slow registry read should not extend the life of an old snapshot.
                    let ids = if started.elapsed() < Duration::from_secs(1) { ids } else { Vec::new() };
                    exchange(json!({"op":"set_network_grants","ids":ids}))?;
                    grant_refresh = Some(Instant::now());
                }
                if command["op"] == "bind_probe" {
                    let worked = service_bind(
                        &mut exchange,
                        |probe| {
                            if !current_receipt()? {
                                return Ok(ProbeResolution::default());
                            }
                            if let Some(join) = &probe.network_join {
                                let checked = super::net_join::check(e, &probe.network_ids, join, probe.action == Action::NetworkVerify);
                                let dns_conflict = matches!(&checked, Err(why) if why == DNS_CONFLICT);
                                return Ok(ProbeResolution { networks: checked.ok(), dns_conflict, ..Default::default() });
                            }
                            #[cfg(windows)]
                            return Ok(match super::host_read::probe(e, probe) {
                                Ok(resolved) => ProbeResolution { resolved: Some(resolved), ..Default::default() },
                                Err(failure) => {
                                    ProbeResolution { blocked_by: failure.blocked_by, full: failure.full, ..Default::default() }
                                }
                            });
                            #[cfg(not(windows))]
                            Ok(ProbeResolution::default())
                        },
                        &mut offers,
                        &mut network_offers,
                    )?;
                    #[cfg(windows)]
                    if !worked && command["idle"] == true && last_reconcile.elapsed() >= Duration::from_secs(60) {
                        last_reconcile = Instant::now();
                        // Housekeeping may retry on a subsequent idle pass.
                        let _ = super::host_read::reconcile(
                            e,
                            |ids| exchange(json!({"op":"bind_missing","ids":ids}))?.missing.ok_or_else(|| INVALID.into()),
                            current_receipt,
                        );
                    }
                    return Ok((None, worked));
                }
                let mut held = exchange(command)?.held;
                if let Some(q) = &mut held {
                    // The sidecar supplies only the claim ID. Keep the
                    // native result with a claimed question even after probes
                    // have filled the unclaimed cache.
                    if let Some(p) = PENDING.lock().unwrap().get(&e.record.id).filter(|p| p.id == q.id) {
                        q.remember_folders = p.remember_folders.clone();
                        q.networks = p.networks.clone();
                    } else {
                        offer_remember(q, &offers);
                        q.networks = network_offers.get(&q.id).map(|(_, networks)| networks.clone()).unwrap_or_default();
                    }
                    fit_network_preview(q);
                    if !q.valid() {
                        q.remember_folders.clear();
                    }
                    if q.joins_network == q.networks.is_empty() || !q.valid() {
                        return Err(INVALID.into());
                    }
                }
                Ok((held, false))
            },
            |q| Claim::take(e, q),
            Claim::result,
            current_receipt,
            |claim| claim.remember(e),
        )
    })
}

type Offers<T = String> = HashMap<String, (Instant, Vec<T>)>;

#[derive(Default)]
struct ProbeResolution {
    resolved: Option<Vec<Resolved>>,
    blocked_by: Option<String>,
    networks: Option<Vec<Network>>,
    dns_conflict: bool,
    full: Option<luna_docker_proxy::host_bind::Full>,
}

fn cache_offer<T>(offers: &mut Offers<T>, id: String, values: Vec<T>) {
    if values.is_empty() {
        return;
    }
    if offers.len() >= 128 {
        if let Some(oldest) = offers.iter().min_by_key(|(_, (at, _))| *at).map(|(key, _)| key.clone()) {
            offers.remove(&oldest);
        }
    }
    offers.insert(id, (Instant::now(), values));
}

fn offer_remember(question: &mut Question, offers: &Offers) {
    question.remember_folders = offers.get(&question.id).map(|(_, folders)| folders.clone()).unwrap_or_default();
    if !question.valid() {
        question.remember_folders.clear();
    }
}

fn fit_network_preview(question: &mut Question) {
    if !question.networks.is_empty() && !question.valid() {
        // Keep the approval targets and risk details when the membership snapshot will not fit.
        for network in &mut question.networks {
            network.omitted += network.members.len();
            network.members.clear();
        }
    }
}

fn service_bind(
    exchange: &mut impl FnMut(Value) -> Result<Reply, String>,
    resolve: impl FnOnce(&Probe) -> Result<ProbeResolution, String>,
    offers: &mut Offers,
    network_offers: &mut Offers<NetworkJoin>,
) -> Result<bool, String> {
    offers.retain(|_, (at, _)| at.elapsed() < DEADLINE);
    network_offers.retain(|_, (at, _)| at.elapsed() < DEADLINE);
    let Some(probe) = exchange(json!({"op":"bind_probe"}))?.probe else { return Ok(false) };
    let ProbeResolution { resolved, blocked_by, networks, dns_conflict, full } = resolve(&probe)?;
    let mut reply = json!({"op":"bind_result","id":probe.id,"resolved":resolved,"blocked_by":blocked_by,"networks":networks,
        "dns_conflict":dns_conflict,"full":full});
    if reply.to_string().len() > 16000 {
        reply["resolved"] = Value::Null;
        reply["networks"] = Value::Null;
    } else if probe.action == Action::NetworkCheck {
        if let Some(networks) = networks {
            let joins = networks
                .into_iter()
                .filter(|network| !network.granted)
                .map(|network| NetworkJoin { id: network.id, name: network.name, members: network.members, omitted: network.omitted })
                .collect();
            cache_offer(network_offers, probe.id, joins);
        }
    } else if probe.action == Action::Check && probe.binds.iter().all(|bind| bind.read_only) {
        if let Some(result) = resolved {
            let mut folders = result.into_iter().filter_map(|bind| bind.remember_folder).collect::<Vec<_>>();
            folders.sort_unstable();
            folders.dedup();
            cache_offer(offers, probe.id, folders);
        }
    }
    exchange(reply)?;
    Ok(true)
}
fn serve(
    rx: &mpsc::Receiver<()>,
    down: &AtomicBool,
    mut exchange: impl FnMut(Value) -> Result<(Option<Question>, bool), String>,
    take: impl Fn(&Question) -> Result<Claim, String>,
    result: impl Fn(&Claim) -> Result<Option<Decision>, String>,
    current_receipt: impl Fn() -> Result<bool, String>,
    remember: impl Fn(&Claim) -> Result<(), String>,
) -> Result<(), String> {
    let mut pending: Option<Claim> = None;
    let mut waiting = false;
    loop {
        if !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            return Ok(());
        }
        let (current, _) = exchange(json!({"op":"list"}))?;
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
            if let Some(decision) = result(claim)? {
                if !current_receipt()? || !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) || result(claim)? != Some(decision) {
                    return Err(INVALID.into());
                }
                let save = matches!(decision, Decision::Remember { .. });
                if save && !claim.begin_remember() {
                    continue;
                }
                exchange(json!({"op":if decision == Decision::Deny {"deny"} else {"approve"},"id":claim.id}))?;
                if save {
                    remember(claim)?;
                }
                pending = None;
            }
        }
        if !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            return Ok(());
        }
        // Drain queued probes without idle delays, yielding to held answers between probes.
        if exchange(json!({"op":"bind_probe","idle":pending.is_none()}))?.1 {
            continue;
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
    fn host_bind_poll_drains_the_queue_and_remembers_only_host_verified_read_requests() {
        let env = super::super::fresh_id();
        let mut queued = (0..16)
            .map(|i| Probe {
                id: format!("{i:032x}"),
                environment: env.as_str().into(),
                binds: vec![luna_docker_proxy::host_bind::Bind { source: r"E:\work".into(), read_only: i != 15 }],
                action: Action::Check,
                network_ids: vec![],
                network_join: None,
            })
            .collect::<std::collections::VecDeque<_>>();
        let mut answered = Vec::new();
        let mut offers = Offers::new();
        let mut network_offers = Offers::new();
        let mut exchange = |command: Value| {
            let probe = if command["op"] == "bind_probe" {
                queued.pop_front()
            } else {
                answered.push(command["id"].as_str().unwrap().to_owned());
                None
            };
            Ok(Reply { version: 1, accepted: true, held: None, probe, missing: None })
        };
        let resolve = |probe: &Probe| {
            Ok(ProbeResolution {
                resolved: Some(vec![Resolved {
                    source: luna_docker_proxy::host_bind::Source {
                        path: r"E:\real".into(),
                        identity: "directory".into(),
                        parents: vec![],
                        read_only: probe.binds[0].read_only,
                    },
                    granted: false,
                    remember_folder: Some(r"E:\real".into()),
                }]),
                ..Default::default()
            })
        };
        let (stop, rx) = mpsc::channel();
        let mut polls = 0;
        let started = Instant::now();
        serve(
            &rx,
            &AtomicBool::new(true),
            |command| {
                if command["op"] == "list" {
                    return Ok((None, false));
                }
                assert_eq!(command["op"], "bind_probe");
                polls += 1;
                let worked = service_bind(&mut exchange, resolve, &mut offers, &mut network_offers)?;
                if !worked {
                    stop.send(()).unwrap();
                }
                Ok((None, worked))
            },
            |_| panic!("no holds queued"),
            |_| panic!("no active claim"),
            || Ok(true),
            |_| panic!("no decision to remember"),
        )
        .unwrap();
        assert_eq!(polls, 17);
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(queued.is_empty());
        assert_eq!(answered.len(), 16);
        assert_eq!(offers.len(), 15);
        assert_eq!(offers[&answered[0]].1, [r"E:\real"]);
        assert!(!offers.contains_key(&answered[15]));

        let mut q: Question = serde_json::from_value(json!({
            "id":answered[0],"environment":env,"fields":["host-read"],"image":"img","command":[],
            "entrypoint":[],"target":"test","remember_folders":[r"E:\sidecar-spelling"]
        }))
        .unwrap();
        offer_remember(&mut q, &offers);
        assert_eq!(q.remember_folders, [r"E:\real"]);
        offers.get_mut(&answered[0]).unwrap().1 = vec!["x".repeat(16500)];
        offer_remember(&mut q, &offers);
        assert!(q.remember_folders.is_empty());
    }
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
                        Ok((Some(serde_json::from_value(question.clone()).unwrap()), false))
                    } else {
                        assert_eq!(command["id"], id);
                        tx.send(()).unwrap();
                        Ok((None, false))
                    }
                },
                |q| {
                    register(&mut PENDING.lock().unwrap(), env.clone(), 42, q)?;
                    Ok(Claim { window: 42, env: env.clone(), id: q.id.clone() })
                },
                |_| match mode {
                    "disconnect" => Err(INVALID.into()),
                    "approve" => Ok(Some(Decision::Once)),
                    _ => Ok(Some(Decision::Deny)),
                },
                || Ok(mode != "replaced"),
                |_| panic!("one-time replies are never saved"),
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
        let a = || Answer { environment: env.clone(), id: id.clone(), allow: true, remember: false };
        let q = question(&env, &id);
        register(&mut map, env.clone(), 5, &q).unwrap();
        assert!(register(&mut map, env.clone(), 6, &q).is_err());
        for _ in 1..LIMIT {
            register(&mut map, super::super::fresh_id(), 5, &q).unwrap();
        }
        assert!(register(&mut map, super::super::fresh_id(), 5, &q).is_err());
        assert!(decide(&mut map, 6, a()).is_err());
        assert!(decide(&mut map, 5, Answer { id: "b".repeat(32), ..a() }).is_err());
        assert!(decide(&mut map, 5, Answer { environment: super::super::fresh_id(), ..a() }).is_err());
        assert!(decide(&mut map, 5, Answer { remember: true, ..a() }).is_err());
        assert!(decide(&mut map, 5, a()).unwrap().is_none());
        assert!(decide(&mut map, 5, a()).is_err());
        let p = map.get_mut(&env).unwrap();
        p.response = None;
        p.at -= DEADLINE;
        assert!(decide(&mut map, 5, a()).is_err());
    }

    fn question(env: &EnvironmentId, id: &str) -> Question {
        serde_json::from_value(json!({"environment":env,"id":id,"fields":["request"],
            "image":"","target":"container","entrypoint":[],"command":[]}))
        .unwrap()
    }

    #[test]
    fn net_join_approval_always_saves_the_verified_network_without_implicitly_saving_folders() {
        let mut map = PendingMap::new();
        let env = super::super::fresh_id();
        let id = "d".repeat(32);
        let mut q = question(&env, &id);
        q.joins_network = true;
        q.networks = vec![NetworkJoin { id: "a".repeat(64), name: "dev".into(), members: vec![], omitted: 0 }];
        q.remember_folders = vec![r"E:\work".into()];
        register(&mut map, env.clone(), 5, &q).unwrap();
        let answer = Answer { environment: env.clone(), id, allow: true, remember: false };
        assert!(decide(&mut map, 5, answer).unwrap().is_some());
        assert!(matches!(map[&env].response, Some(Decision::Remember { folders: false })));
    }

    #[test]
    fn net_join_preview_yields_to_the_required_question_details() {
        let env = super::super::fresh_id();
        let network = NetworkJoin { id: "a".repeat(64), name: "dev".into(), members: vec![], omitted: 2 };
        let mut sample = json!({"environment":env,"id":"c".repeat(32),"fields":["request"],"image":"","target":"container",
            "entrypoint":[],"command":[""],"joins_network":true,"networks":[network]});
        let base: Question = serde_json::from_value(sample.clone()).unwrap();
        sample["command"][0] = json!("x".repeat(16384 - serde_json::to_vec(&base).unwrap().len() - 20));
        let mut question: Question = serde_json::from_value(sample).unwrap();
        assert!(question.valid());
        question.networks[0].members.push(("pc-service".into(), "test/example-image".into()));
        assert!(!question.valid());
        fit_network_preview(&mut question);
        assert!(question.valid());
        assert_eq!(question.networks[0].id, network.id);
        assert_eq!(question.networks[0].omitted, 3);
    }

    #[test]
    fn control_refuses_wrong_environment_and_unbounded_or_unknown_frames() {
        let env = super::super::fresh_id();
        let mut q = json!({"version":1,"accepted":true,"held":{"id":"a".repeat(32),"environment":env,"fields":["privileged"],"image":"img","command":[],"entrypoint":[],"target":"test"}});
        let check = |v: &Value| read(&mut format!("{v}\n").as_bytes(), &env);
        assert!(check(&q).unwrap().held.is_some());
        q["held"]["environment"] = json!(super::super::fresh_id());
        assert!(check(&q).is_err());
        q["held"] = Value::Null;
        q["host"] = json!(1);
        assert!(check(&q).is_err());
        assert!(read(&mut vec![b' '; 16385].as_slice(), &env).is_err());
    }
}
