use super::{
    Error, Result,
    control::{Control, Details},
    deny, host_bind,
    model::{self, OWNER, hex_id, identifier, name, parse},
    net_join, strict,
    sweep::Cursor,
    wire::{self, Reader, Request, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

// Keep permits through serialization and downstream writes, including
// slow readers. Long-running relays release them after the response head.
struct Permit<'a>(&'a Permits);
#[derive(Default)]
struct Permits {
    active: Mutex<usize>,
    freed: Condvar,
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.0.active.lock().unwrap() -= 1;
        self.0.freed.notify_one();
    }
}
impl Permits {
    /// Compose creates a project's volumes side by side, so a request past
    /// the limit waits its turn. The guest's connection limit bounds how
    /// many wait.
    fn take(&self, patience: Duration) -> Result<Permit<'_>> {
        let (mut active, _) = self.freed.wait_timeout_while(self.active.lock().unwrap(), patience, |n| *n >= MAX_BUFFERED).unwrap();
        if *active >= MAX_BUFFERED {
            return deny("proxy busy");
        }
        *active += 1;
        Ok(Permit(self))
    }
}
const MAX_BUFFERED: usize = 4;
const PERMIT_PATIENCE: Duration = Duration::from_secs(30);

const MAX_EXECS: usize = 256;
// Reconcile against a complete engine inventory before expiring an unresolved stamp.
const GRACE: u64 = host_bind::RESERVATION_GRACE_SECS;
const IMAGE_MINUTES: u64 = 10;
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}
const MAX_PENDING: usize = 1024;
const STAMP: &str = host_bind::STAMP;
pub const VOLUME_TAKEN: &str = "the volume name is taken outside this environment";
pub const NETWORK_MISSING: &str = "network is missing or not available to this environment";
pub const NETWORK_UNPINNED: &str = "the container has no recorded ID for one of its networks; recreate the container";
const NETWORK_TARGET_MISSING: &str = "container network target is missing or not owned by this environment";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub environment: String,
    #[serde(default)]
    pub environment_name: String,
    pub gid: u32,
    pub control_uid: u32,
    pub guest_work: String,
    pub default_network: String,
    pub work_volume: Option<String>,
    #[serde(default)]
    pub work_as_owner: bool,
    pub socket_volume: String,
    private_volumes: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipts {
    environment: String,
    containers: BTreeSet<String>,
    #[serde(default)]
    pending: BTreeSet<String>,
    #[serde(skip)]
    removed: VecDeque<String>,
    pub(crate) networks: BTreeSet<String>,
    volumes: BTreeMap<String, String>,
    execs: BTreeMap<String, String>,
    #[serde(default)]
    started: BTreeSet<String>,
    #[serde(default)]
    pending_at: BTreeMap<String, u64>,
    #[serde(default)]
    pending_images: BTreeMap<String, String>,
    #[serde(default)]
    exec_at: BTreeMap<String, u64>,
    #[serde(default, rename = "writable", skip_serializing)]
    _legacy_writable: BTreeSet<String>,
    #[serde(default)]
    pending_binds: BTreeMap<String, Vec<host_bind::Source>>,
    #[serde(default)]
    pending_joinable: BTreeSet<String>,
    #[serde(skip)]
    inspecting: BTreeSet<String>,
    #[serde(default)]
    host_binds: BTreeMap<String, Vec<host_bind::Source>>,
    #[serde(default)]
    host_bind_stamps: BTreeMap<String, String>,
    #[serde(default)]
    release_binds: BTreeSet<String>,
    #[serde(default)]
    joinable: BTreeSet<String>,
    /// The stamps of the volumes the engine does not list, and since when.
    #[serde(skip)]
    absent: BTreeMap<String, (String, Instant)>,
}
pub struct Proxy {
    pub config: Config,
    pub control: Control,
    pub work: PathBuf,
    pub images: std::sync::Arc<crate::images::Images>,
    pub engine: PathBuf,
    private: PathBuf,
    receipts: Mutex<Receipts>,
    asked_networks: Cursor<String>,
    asked_volumes: Cursor<String>,
    join_admission: Mutex<()>,
    buffered: Permits,
}

fn owned(value: &Value, env: &str) -> bool {
    value["Labels"][OWNER] == env
}
/// Whether this is the very volume a receipt was written for, not another
/// one under its name.
fn stamped(volume: &Value, stamp: &str) -> Result<bool> {
    let labels = volume.get("Labels").filter(|labels| labels.is_null() || labels.is_object()).ok_or(Error::Engine)?;
    Ok(labels[STAMP] == stamp)
}
fn id(value: &Value) -> Result<String> {
    value["Id"].as_str().filter(|s| hex_id(s)).map(str::to_owned).ok_or(Error::Engine)
}
fn network_mode(value: &Value) -> Result<&str> {
    value["HostConfig"]["NetworkMode"].as_str().ok_or(Error::Engine)
}
fn output(client: &mut Reader, (status, body): (u16, Value)) -> Result<Option<Response>> {
    if status >= 400 {
        wire::error_response(client.get_mut(), status)?;
        return Ok(None);
    }
    let data = if status == 204 || status == 304 { Vec::new() } else { serde_json::to_vec(&body)? };
    wire::reply(client.get_mut(), status, &data)?;
    Ok(None)
}
fn not_found<T>() -> Result<T> {
    Err(Error::Missing)
}

pub fn save_file(private: &std::path::Path, name: &str, state: &impl Serialize) -> Result<()> {
    let path = private.join(format!("{name}.new"));
    let mut file = OpenOptions::new().mode(0o600).custom_flags(libc::O_NOFOLLOW).write(true).truncate(true).create(true).open(&path)?;
    file.write_all(&serde_json::to_vec(state)?)?;
    file.sync_all()?;
    fs::rename(path, private.join(format!("{name}.json")))?;
    fs::File::open(private)?.sync_all()?;
    Ok(())
}

impl Proxy {
    pub fn new(config: Config, engine: PathBuf, private: PathBuf, work: PathBuf) -> io::Result<Self> {
        if config.gid == 0
            || !identifier(&config.environment)
            || !identifier(&config.default_network)
            || matches!(config.default_network.as_str(), "host" | "none" | "bridge" | "default")
            || hex_id(&config.default_network)
            || !config.guest_work.starts_with('/')
            || config.guest_work.ends_with('/')
            || config.private_volumes.is_empty()
            || config.private_volumes.iter().any(|v| !identifier(v) || Some(v) == config.work_volume.as_ref() || *v == config.socket_volume)
            || config.work_volume.as_ref().is_some_and(|v| *v == config.socket_volume || !identifier(v))
            || !identifier(&config.socket_volume)
        {
            return Err(io::Error::other("invalid sidecar configuration"));
        }
        let receipts: Receipts = match fs::read(private.join("receipts.json")) {
            Ok(bytes) => strict(&bytes).map_err(|_| io::Error::other("invalid receipts"))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Receipts { environment: config.environment.clone(), ..Default::default() },
            Err(e) => return Err(e),
        };
        if receipts.environment != config.environment {
            return Err(io::Error::other("wrong environment"));
        }
        Ok(Self {
            images: crate::images::Images::new(engine.clone(), private.clone(), &config.environment)?,
            config,
            engine,
            private,
            work,
            control: Control::default(),
            receipts: Mutex::new(receipts),
            asked_networks: Cursor::default(),
            asked_volumes: Cursor::default(),
            join_admission: Mutex::new(()),
            buffered: Permits::default(),
        })
    }
    fn save(&self, state: &Receipts) -> Result<()> {
        save_file(&self.private, "receipts", state)
    }
    pub fn reserved(&self, v: &str) -> bool {
        Some(v) == self.config.work_volume.as_deref()
            || v == self.config.socket_volume
            || self.config.private_volumes.iter().any(|p| p == v)
    }
    // Never pass a client-supplied executable, user or container to exec.
    // The host installs our ID on a private tmpfs after verifying the
    // sidecar and binary. The helper is an unprivileged work owner.
    pub fn prepare_sources(&self, paths: &[&str]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        if !self.config.work_as_owner {
            return paths.iter().try_for_each(|path| model::ensure_source(&self.work, path));
        }
        let owner = std::fs::read_to_string("/control/self")?;
        if !hex_id(&owner) {
            return Err(Error::Engine);
        }
        let data = serde_json::to_string(paths)?;
        if data.len() > 65536 {
            return deny("too many project bind paths");
        }
        let payload = json!({"Cmd":["/binvol/luna","--docker-proxy-work",data],"User":"1000:1000","Privileged":false});
        let (201, created) = Response::json(&self.engine, "POST", &format!("/containers/{owner}/exec"), &payload)? else {
            return Err(Error::Engine);
        };
        let key = id(&created)?;
        if Response::json(&self.engine, "POST", &format!("/exec/{key}/start"), &json!({"Detach":true}))?.0 != 200 {
            return Err(Error::Engine);
        }
        for _ in 0..50 {
            let v = self.get(&format!("/exec/{key}/json"))?;
            if v["ContainerID"] != owner || v["ID"] != key {
                return Err(Error::Engine);
            }
            if v["Running"] == false && !v["ExitCode"].is_null() {
                if v["ExitCode"] == 0 {
                    return Ok(());
                }
                return deny(
                    "project bind source must be a readable file or directory without symlinks and its parent must allow creation",
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        deny("project folder creation timed out")
    }
    fn get(&self, path: &str) -> Result<Value> {
        match Response::json(&self.engine, "GET", path, &Value::Null)? {
            (200, value) => Ok(value),
            (404, _) => not_found(),
            _ => Err(Error::Engine),
        }
    }

    fn volume_owned(&self, v: &Value, r: &Receipts) -> bool {
        let Some(key) = v["Name"].as_str() else { return false };
        !self.reserved(key)
            && owned(v, &self.config.environment)
            && v["Driver"] == "local"
            && (v["Options"].is_null() || v["Options"] == json!({}))
            && r.volumes.get(key).is_some_and(|stamp| v["Labels"][STAMP] == *stamp)
    }
    // Reserve Error::Missing for an engine 404 so deletion can retire the receipt.
    fn check_volume(&self, key: &str, r: &Receipts) -> Result<bool> {
        if !identifier(key) || !r.volumes.contains_key(key) || self.reserved(key) {
            return Ok(false);
        }
        let v = self.get(&format!("/volumes/{key}"))?;
        Ok(v["Name"] == key && self.volume_owned(&v, r))
    }
    pub fn volume(&self, key: &str, r: &Receipts) -> Result<()> {
        if self.check_volume(key, r)? { Ok(()) } else { not_found() }
    }
    /// A mount may name a volume of this environment or a free name, whose
    /// volume is created with the container. A name held elsewhere is refused.
    pub fn check_mounted_volume(&self, key: &str, r: &Receipts) -> Result<()> {
        name(key)?;
        if self.reserved(key) {
            return deny(VOLUME_TAKEN);
        }
        match self.get(&format!("/volumes/{key}")) {
            Ok(v) if v["Name"] == key && self.volume_owned(&v, r) => Ok(()),
            Ok(_) => deny(VOLUME_TAKEN),
            Err(Error::Missing) => Ok(()),
            Err(e) => Err(e),
        }
    }
    fn create_volume(&self, mut v: model::Volume, r: &mut Receipts) -> Result<(u16, Value)> {
        v.check(self)?;
        let key = v.Name.clone().unwrap();
        match self.get(&format!("/volumes/{key}")) {
            Ok(existing) if self.volume_owned(&existing, r) => return Ok((201, existing)),
            Ok(_) => return Ok((409, Value::Null)),
            Err(Error::Missing) => (),
            Err(e) => return Err(e),
        }
        let stamp = format!("{:032x}", super::control::random()?);
        v.Labels.as_mut().unwrap().insert(STAMP.into(), stamp.clone());
        // Recorded first: a lost answer must not leave a volume of ours that
        // we refuse. Alone the receipt grants nothing, the stamp must match.
        r.volumes.insert(key.clone(), stamp.clone());
        self.save(r)?;
        let result = Response::json(&self.engine, "POST", "/volumes/create", &serde_json::to_value(v)?)?;
        // The engine answers with a volume another client made meanwhile.
        let taken = result.0 == 201 && (result.1["Name"] != key || result.1["Labels"][STAMP] != stamp || !owned(&result.1, &r.environment));
        if taken || matches!(result.0, 400..=499) {
            r.volumes.remove(&key);
            self.save(r)?;
        }
        if taken { Ok((409, Value::Null)) } else { Ok(result) }
    }
    /// The engine would create a missing volume without our labels, so do it
    /// here, as the last step before the container's own create.
    fn create_volumes(&self, create: &model::Create, r: &mut Receipts) -> Result<()> {
        for key in create.volumes().into_iter().filter(|key| !self.reserved(key)) {
            match self.create_volume(model::Volume { Name: Some(key.into()), ..Default::default() }, r)?.0 {
                201 => (),
                409 => return deny(VOLUME_TAKEN),
                // The engine's own rule for names, such as their least length.
                400 => return deny(model::INVALID_NAME),
                _ => return Err(Error::Engine),
            }
        }
        Ok(())
    }
    fn check_volume_removal(&self) -> Result<()> {
        // On a manager, even an unforced delete can fall back to a Swarm volume after a local miss.
        let info = self.get("/info").map_err(|_| Error::Engine)?;
        match info["Swarm"]["ControlAvailable"].as_bool() {
            Some(false) => Ok(()),
            Some(true) => deny("volume removal is unavailable on a Swarm manager"),
            None => Err(Error::Engine),
        }
    }
    fn remove_volume(&self, req: &Request, key: &str, r: &mut Receipts) -> Result<(u16, Value)> {
        req.check(&["force"], false, false)?;
        // Docker's form booleans accept any other nonempty value as true.
        let force = req.param("force").unwrap_or_default().trim().to_ascii_lowercase();
        let force = !matches!(force.as_str(), "" | "0" | "no" | "false" | "none");
        let mut result = match self.check_volume(key, r) {
            Ok(true) => {
                self.check_volume_removal()?;
                // Force makes Moby try a same-named Swarm volume even after local removal succeeds.
                Response::json(&self.engine, "DELETE", &format!("/volumes/{key}"), &Value::Null)?
            }
            Err(Error::Missing) => (404, Value::Null),
            // Until inspection proves ownership, forced removal is a no-op.
            _ if force => return Ok((204, Value::Null)),
            Ok(false) => return not_found(),
            Err(e) => return Err(e),
        };
        if result.0 == 404 {
            r.volumes.remove(key);
            if let Err(e) = self.save(r) {
                eprintln!("Could not persist removal of a missing Docker volume receipt: {e:?}");
            }
            if force {
                result.0 = 204;
            }
        } else if (200..300).contains(&result.0) {
            r.volumes.remove(key);
            self.save(r)?;
        }
        Ok(result)
    }
    fn resource(&self, kind: &str, key: &str, r: &Receipts) -> Result<(String, Value)> {
        if !identifier(key) {
            return not_found();
        }
        let container = kind == "containers";
        let suffix = if container { "/json" } else { "" };
        let v = self.get(&format!("/{kind}/{key}{suffix}"))?;
        let key = id(&v)?;
        if if container {
            r.containers.contains(&key) && owned(&v["Config"], &r.environment)
        } else {
            r.networks.contains(&key) && owned(&v, &r.environment) && v["Driver"] == "bridge"
        } {
            Ok((key, v))
        } else {
            not_found()
        }
    }
    pub fn network(&self, key: &str, r: &Receipts) -> Result<String> {
        self.resource("networks", key, r).map(|(id, _)| id)
    }

    fn list_networks(&self, req: &Request) -> Result<Value> {
        req.check(&["filters"], false, false)?;
        let dangling = if let Some(filters) = req.param("filters") {
            let filters: BTreeMap<String, Value> = strict(filters.as_bytes())?;
            if filters.keys().any(|key| !matches!(key.as_str(), "name" | "id" | "label" | "driver" | "scope" | "type" | "dangling")) {
                return deny("unsupported network filter");
            }
            filters.contains_key("dangling")
        } else {
            false
        };
        if dangling && !self.control.network_grants().is_empty() {
            return deny("the dangling filter is unavailable with This PC network grants");
        }
        let mut reply = self.get(&req.target("/networks"))?;
        let networks = reply.as_array_mut().ok_or(Error::Engine)?;
        let r = self.receipts.lock().unwrap();
        // A dangling query sent before a grant arrived still gets an owned-only result.
        let grants = self.control.network_grants();
        networks.retain_mut(|network| {
            if network_owned(network, &r) {
                return true;
            }
            let visible = !dangling
                && crate::net_join::eligible(network).is_some()
                && network["Id"].as_str().is_some_and(|id| grants.iter().any(|grant| grant == id));
            if visible {
                redact_network_endpoints(network, &r);
            }
            visible
        });
        Ok(reply)
    }

    fn inspect_network(&self, req: &Request, key: &str) -> Result<Value> {
        req.check(&["verbose", "scope"], false, false)?;
        if !identifier(key) {
            return not_found();
        }
        let inspected = self.get(&req.target(&format!("/networks/{key}")));
        let r = self.receipts.lock().unwrap();
        let grants = self.control.network_grants();
        let mut network = inspected?;
        if network_owned(&network, &r) && network["Driver"] == "bridge" {
            if let Some(containers) = network["Containers"].as_object_mut() {
                containers.retain(|id, _| r.containers.contains(id));
            }
            return Ok(network);
        }
        let id = id(&network)?;
        if crate::net_join::eligible(&network).is_none() || !grants.contains(&id) {
            return not_found();
        }
        redact_network_endpoints(&mut network, &r);
        Ok(network)
    }
    pub fn network_for_join(&self, key: &str, r: &Receipts, foreign: &mut BTreeSet<String>) -> Result<String> {
        if !identifier(key) {
            return not_found();
        }
        let network = self.get(&format!("/networks/{key}"))?;
        let id = id(&network)?;
        if r.networks.contains(&id) && owned(&network, &r.environment) && network["Driver"] == "bridge" {
            return Ok(id);
        }
        if crate::net_join::eligible(&network).is_none() {
            return not_found();
        }
        foreign.insert(id.clone());
        Ok(id)
    }

    fn has_foreign_network(&self, inspected: &Value, r: &Receipts) -> bool {
        self.foreign_endpoints(inspected, r).next().is_some()
    }

    fn foreign_endpoints<'a>(&'a self, inspected: &'a Value, r: &'a Receipts) -> impl Iterator<Item = &'a Value> {
        inspected["NetworkSettings"]["Networks"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, endpoint)| {
                *name != &self.config.default_network
                    && !matches!(name.as_str(), "none" | "host" | "bridge")
                    && !endpoint["NetworkID"].as_str().is_some_and(|id| r.networks.contains(id))
            })
            .map(|(_, endpoint)| endpoint)
    }

    fn check_joinable(&self, inspected: &Value, container: &str, r: &Receipts, prefix: &str) -> Result<()> {
        let name = inspected["Name"].as_str().and_then(|name| name.strip_prefix('/')).unwrap_or_default();
        let hostname = inspected["Config"]["Hostname"].as_str().unwrap_or_default();
        if !model::prefixed_hostname(name, prefix) || !model::prefixed_hostname(hostname, prefix) {
            return Err(Error::Refusal(format!("This PC network joins require a container name and hostname starting with {prefix}.")));
        }
        if inspected["Config"]["MacAddress"].as_str().is_some_and(|mac| !mac.is_empty()) {
            return deny("a This PC network join cannot set a MAC address");
        }
        if !r.joinable.contains(container) || !model::restricted_network_caps(&inspected["HostConfig"]) {
            return deny("recreate the container with NET_RAW dropped and without privileged access or added network capabilities");
        }
        let mode = network_mode(inspected)?;
        if mode == "host" || mode.starts_with("container:") {
            return deny("a This PC network cannot be added to a shared network namespace");
        }
        Ok(())
    }
    fn container(&self, key: &str, r: &Receipts) -> Result<String> {
        self.resource("containers", key, r).map(|(id, _)| id)
    }
    fn container_inventory(&self, environment: &str) -> Result<Value> {
        self.get(&format!("/containers/json?all=1&{}", labeled(environment, json!({}))))
    }

    fn network_container_id(&self, key: &str, r: &Receipts) -> Result<String> {
        if !identifier(key) {
            return deny(NETWORK_TARGET_MISSING);
        }
        if hex_id(key) {
            return Ok(key.into());
        }
        // A daemon prefix lookup would report ambiguity with foreign IDs.
        let inventory = self.container_inventory(&r.environment)?;
        let candidates = inventory.as_array().ok_or(Error::Engine)?.iter().filter_map(|row| {
            let id = row["Id"].as_str()?;
            (r.containers.contains(id) && owned(row, &r.environment)).then_some((id, &row["Names"]))
        });
        if let Some((id, _)) = candidates.clone().find(|(_, names)| {
            names.as_array().into_iter().flatten().filter_map(Value::as_str).any(|name| name.strip_prefix('/') == Some(key))
        }) {
            return Ok(id.into());
        }
        let mut prefixes = candidates.map(|(id, _)| id).filter(|id| id.starts_with(key));
        let id = prefixes.next().ok_or(Error::Denied(NETWORK_TARGET_MISSING))?;
        if prefixes.next().is_some() {
            return deny("container network target matches multiple owned container IDs");
        }
        Ok(id.into())
    }

    fn check_network_container(&self, key: &str, r: &Receipts) -> Result<()> {
        let mut key = key.to_owned();
        let mut visited = BTreeSet::new();
        loop {
            if !hex_id(&key) || !r.containers.contains(&key) {
                return deny(NETWORK_TARGET_MISSING);
            }
            if !visited.insert(key.clone()) {
                return deny("container network targets form a cycle");
            }
            let inspected = match self.get(&format!("/containers/{key}/json")) {
                Err(Error::Missing) => return deny(NETWORK_TARGET_MISSING),
                result => result?,
            };
            // Docker can interpret a vanished ID as another container's name.
            if inspected["Id"] != key || !owned(&inspected["Config"], &r.environment) {
                return deny(NETWORK_TARGET_MISSING);
            }
            let mode = network_mode(&inspected)?;
            if mode == "host" || inspected["NetworkSettings"]["Networks"].get("host").is_some() {
                return deny("container network target uses the host network");
            }
            if self.has_foreign_network(&inspected, r) {
                return deny("container network target is attached to a This PC network");
            }
            let Some(donor) = mode.strip_prefix("container:") else { return Ok(()) };
            // The immediate donor can itself have inherited a namespace.
            key = donor.to_owned();
        }
    }

    pub fn network_container(&self, key: &str, r: &Receipts) -> Result<String> {
        let id = self.network_container_id(key, r)?;
        self.check_network_container(&id, r)?;
        Ok(id)
    }

    fn list(&self, req: &Request, r: &mut Receipts) -> Result<Value> {
        req.check(if req.path == "/containers/json" { &["filters", "all", "size", "limit"] } else { &["filters"] }, false, false)?;
        let limit = match req.param("limit") {
            Some("-1") | None => 0,
            Some(n) => n.parse::<usize>().map_err(|_| Error::Denied("invalid limit"))?,
        };
        // Docker's positive limit also selects stopped containers. Send
        // that part upstream, but count only the rows visible to the caller.
        let mut query = form_urlencoded::Serializer::new(String::new());
        for (k, v) in &req.query {
            if k == "limit" || (k == "all" && limit > 0) {
                continue;
            }
            if req.path == "/containers/json" && k == "filters" {
                let filters: BTreeMap<String, Value> = strict(v.as_bytes())?;
                if filters.keys().any(|key| matches!(key.as_str(), "before" | "since")) {
                    return deny("unsupported list cursor");
                }
            }
            query.append_pair(k, v);
        }
        if limit > 0 {
            query.append_pair("all", "1");
        }
        let mut body = self.get(&format!("{}?{}", req.path, query.finish()))?;
        if req.path == "/containers/json" && r.recover_list(body.as_array().ok_or(Error::Engine)?) {
            self.save(r)?;
        }
        if req.path == "/volumes" {
            if let Some(items) = body["Volumes"].as_array_mut() {
                items.retain(|v| self.volume_owned(v, r))
            } else {
                body["Volumes"] = json!([])
            }
            body["Warnings"] = Value::Null;
        } else {
            body.as_array_mut()
                .ok_or(Error::Engine)?
                .retain(|v| owned(v, &r.environment) && v["Id"].as_str().is_some_and(|key| r.containers.contains(key)));
        }
        if limit > 0 {
            body.as_array_mut().ok_or(Error::Engine)?.truncate(limit)
        }
        Ok(body)
    }

    fn create(&self, client: &Reader, req: &Request) -> Result<(u16, Value)> {
        let mut r = self.receipts.lock().unwrap();
        let mut risks = Vec::new();
        let mut exec = None;
        let mut privileged_exec = false;
        let mut path = req.path.clone();
        let mut details = Details::default();
        let mut binds = Vec::new();
        let mut resolved = Vec::new();
        let mut foreign = BTreeSet::new();
        let mut backend = None;
        let mut lowers_logs = false;
        let stamp = format!("{:032x}", super::control::random()?);
        let mut body = match req.path.as_str() {
            "/containers/create" => {
                req.check(&["name", "platform"], true, false)?;
                if let Some(key) = req.param("name") {
                    name(key)?
                }
                let mut create: model::Create = parse(&req.body)?;
                lowers_logs = create.lowers_logs();
                risks = create.prepare(self, &r, &mut foreign)?;
                self.pin_networks(req, &mut create, &foreign)?;
                binds = create.host_binds();
                if !risks.is_empty() || !binds.is_empty() || !foreign.is_empty() {
                    details.image = create.Image.clone().unwrap_or_default();
                    details.target = req.param("name").unwrap_or("(automatic name)").into();
                    details.command = create.Cmd.clone().unwrap_or_default();
                    details.entrypoint = create.Entrypoint.clone().unwrap_or_default();
                }
                create.Labels.as_mut().unwrap().insert(STAMP.into(), stamp.clone());
                serde_json::to_value(create)?
            }
            "/volumes/create" => {
                req.check(&[], true, false)?;
                return self.create_volume(parse(&req.body)?, &mut r);
            }
            "/networks/create" => {
                req.check(&[], true, false)?;
                let mut n: model::Network = parse(&req.body)?;
                n.check(&r.environment)?;
                if n.Name.as_ref() == Some(&self.config.default_network) {
                    return deny("reserved network");
                }
                n.CheckDuplicate = Some(true);
                serde_json::to_value(n)?
            }
            _ => {
                req.check(&[], true, false)?;
                if r.execs.len() >= MAX_EXECS {
                    return deny("too many pending execs");
                }
                let target = req.path.trim_start_matches("/containers/").trim_end_matches("/exec");
                let key = self.container(target, &r)?;
                path = format!("/containers/{key}/exec");
                let e: model::Exec = parse(&req.body)?;
                if e.Privileged == Some(true) {
                    let inspected = self.get(&format!("/containers/{key}/json"))?;
                    if id(&inspected)? != key || !owned(&inspected["Config"], &r.environment) {
                        return not_found();
                    }
                    if self.has_foreign_network(&inspected, &r) {
                        return deny("privileged exec is unavailable on a This PC network");
                    }
                    privileged_exec = true;
                    details.image = inspected["Config"]["Image"].as_str().ok_or(Error::Engine)?.into();
                    details.command = e.Cmd.clone().unwrap_or_default();
                    details.target = format!("{target} ({key})");
                    risks.push("Privileged exec".into())
                }
                exec = Some(key);
                serde_json::to_value(e)?
            }
        };
        let mut expected_image = None;
        let join = if foreign.is_empty() {
            None
        } else {
            let endpoints = &body["NetworkingConfig"]["EndpointsConfig"];
            let aliases = foreign.iter().map(|id| Ok((id.clone(), endpoint_aliases(&endpoints[id])?))).collect::<Result<_>>()?;
            Some(net_join::Join {
                container: None,
                name: req.param("name").unwrap_or_default().into(),
                hostname: body["Hostname"].as_str().ok_or(Error::Engine)?.into(),
                aliases,
            })
        };
        if !risks.is_empty() || path == "/containers/create" {
            drop(r);
            if !binds.is_empty() {
                let info = self.get("/info")?;
                let desktop = info["OperatingSystem"].as_str().is_some_and(|os| os == "Docker Desktop");
                let current = desktop
                    .then(|| info["KernelVersion"].as_str().and_then(host_bind::Backend::from_kernel))
                    .flatten()
                    .ok_or(Error::Denied("unknown Docker Desktop Windows mount layout"))?;
                backend = Some(current);
                resolved = self.control.resolve_binds(&self.config.environment, &stamp, host_bind::Action::Check, binds.clone())?;
                let mut create: model::Create = serde_json::from_value(body)?;
                create.rewrite_host_binds(current, &resolved, &mut risks)?;
                body = serde_json::to_value(create)?;
                details.checked_request = Some(stamp.clone());
            }
            self.describe_network_joins(&stamp, join.as_ref(), &mut risks, &mut details)?;
            if !risks.is_empty() {
                use sha2::{Digest, Sha256};
                // Include both the canonical input and the resolution of
                // names to IDs. Exclude only the random per-create stamp.
                let mut prepared = body.clone();
                if path == "/containers/create"
                    && let Some(labels) = prepared["Labels"].as_object_mut()
                {
                    labels.remove(STAMP);
                }
                let mut original: Value = serde_json::from_slice(&req.body)?;
                original.sort_all_objects();
                prepared.sort_all_objects();
                let mut query = req.query.clone();
                query.sort_unstable();
                let identities = resolved.iter().map(|bind| &bind.source).collect::<Vec<_>>();
                let digest =
                    Sha256::digest(serde_json::to_vec(&(&req.method, &req.path, query, &path, original, prepared, identities))?).into();
                self.control.hold(client, &self.config.environment, risks, details, digest, req.short_wait)?;
            }
            if path == "/containers/create" {
                let source = body["Image"].as_str().ok_or(Error::Denied("missing image"))?;
                expected_image = Some(self.images.container_image(source)?);
            }
            r = self.receipts.lock().unwrap();
            // Names might have moved during approval or image inspection.
            if let Some(key) = &exec {
                let (id, inspected) = self.resource("containers", key, &r)?;
                if id != *key {
                    return not_found();
                }
                if privileged_exec {
                    if self.has_foreign_network(&inspected, &r) {
                        return deny("privileged exec is unavailable on a This PC network");
                    }
                    // Exec can leave processes in the container after its receipt expires.
                    if r.joinable.remove(key) {
                        self.save(&r)?;
                    }
                }
            } else {
                let (prepared, networks) = self.reprepare_create(req, &r, backend, &resolved, &stamp)?;
                if networks != foreign || serde_json::to_value(prepared)? != body {
                    return deny("request changed during approval");
                }
            }
        }
        // Persist a single-use creation stamp before sending. A timeout
        // can lose the response even though the engine created the object.
        let sources = resolved.iter().map(|bind| bind.source.clone()).collect::<Vec<_>>();
        if let Some((image, image_ports)) = &expected_image {
            if r.pending.len() + r.release_binds.len() >= MAX_PENDING {
                return deny("too many pending creates");
            }
            let mut prepared: model::Create = serde_json::from_value(body)?;
            prepared.publish_all_ports(image_ports)?;
            if sources.is_empty() && foreign.is_empty() {
                prepared.materialize(self)?;
                self.create_volumes(&prepared, &mut r)?;
            }
            body = serde_json::to_value(prepared)?;
            r.check_binds(&sources)?;
            r.pending_images.insert(stamp.clone(), image.clone());
            r.pending.insert(stamp.clone());
            r.pending_at.insert(stamp.clone(), now());
            if !sources.is_empty() {
                r.pending_binds.insert(stamp.clone(), sources.clone());
            }
            if model::restricted_network_caps(&body["HostConfig"]) {
                r.pending_joinable.insert(stamp.clone());
            }
            self.save(&r)?;
        }
        if exec.is_some() && r.execs.len() >= MAX_EXECS {
            return deny("too many pending execs");
        }
        let mut join_guard = None;
        if !sources.is_empty() || !foreign.is_empty() {
            drop(r);
            let checked = (|| {
                if !sources.is_empty() {
                    let fresh = self.control.resolve_binds(&self.config.environment, &stamp, host_bind::Action::Reserve, binds)?;
                    if !same_binds(&resolved, &fresh) {
                        return deny("host bind changed or overlaps writable host access");
                    }
                }
                // Keep this proxy's DNS check and engine mutation together
                // without holding the receipts lock during the native check.
                join_guard = join.as_ref().map(|_| self.join_admission.lock().unwrap());
                self.verify_network_joins(&stamp, join.as_ref())
            })();
            r = self.receipts.lock().unwrap();
            let ready = checked.and_then(|()| {
                if !r.pending.contains(&stamp) || (!sources.is_empty() && r.pending_binds.get(&stamp) != Some(&sources)) {
                    return deny("host bind changed or overlaps writable host access");
                }
                // Volume names and network ownership can change while
                // Reserve runs. Check them again before sending to Docker.
                let (mut prepared, networks) = self.reprepare_create(req, &r, backend, &resolved, &stamp)?;
                let (_, ports) = expected_image.as_ref().ok_or(Error::Engine)?;
                prepared.publish_all_ports(ports)?;
                if networks != foreign || serde_json::to_value(&prepared)? != body {
                    return deny("request changed during host access checks");
                }
                prepared.materialize(self)?;
                self.create_volumes(&prepared, &mut r)
            });
            if let Err(why) = ready {
                r.cancel_pending(&stamp);
                if !sources.is_empty() {
                    r.release_binds.insert(stamp.clone());
                }
                self.save(&r)?;
                drop(r);
                if !sources.is_empty() {
                    self.release_bind(&stamp)?;
                }
                return Err(why);
            }
        }
        let mut result = Response::json(&self.engine, "POST", &req.target(&path), &body)?;
        drop(join_guard);
        if let Some((expected, _)) = expected_image
            && result.0 < 500
        {
            if result.0 != 201 {
                r.cancel_pending(&stamp);
                self.save(&r)?;
                drop(r);
                if !sources.is_empty() {
                    self.release_bind(&stamp)?;
                }
                return Ok(result);
            }
            let key = id(&result.1)?;
            // Withhold ownership until inspection finishes, while keeping
            // the creation stamp recoverable if this process exits.
            r.inspecting.insert(stamp.clone());
            drop(r);
            let actual = self.get(&format!("/containers/{key}/json"));
            if !matches!(actual,Ok(ref v) if v["Id"]==key && v["Image"]==expected) {
                let cleanup = Response::json(&self.engine, "DELETE", &format!("/containers/{key}?force=1&v=1"), &Value::Null);
                let mut r = self.receipts.lock().unwrap();
                r.inspecting.remove(&stamp);
                r.cancel_pending(&stamp);
                self.save(&r)?;
                if !matches!(cleanup, Ok((204 | 404, _))) {
                    return Err(Error::Engine);
                }
                return deny("container image changed during creation");
            }
            let mut r = self.receipts.lock().unwrap();
            r.inspecting.remove(&stamp);
            r.promote_pending(&stamp, &key);
            self.save(&r)?;
            drop(r);
            if !sources.is_empty() {
                let _ = self.control.resolve_binds(&self.config.environment, &stamp, host_bind::Action::Commit, Vec::new());
            }
            // The Docker CLI and Compose print these.
            if lowers_logs {
                let warnings = &mut result.1["Warnings"];
                if !warnings.is_array() {
                    *warnings = json!([]);
                }
                warnings.as_array_mut().ok_or(Error::Engine)?.push(json!(model::LOG_LOWERED));
            }
            return Ok(result);
        }
        if result.0 == 201 {
            if let Some(key) = exec {
                let exec_id = id(&result.1)?;
                r.exec_at.insert(exec_id.clone(), now());
                r.execs.insert(exec_id, key);
            } else if path == "/networks/create" {
                r.networks.insert(id(&result.1)?);
            }
            self.save(&r)?;
        }
        Ok(result)
    }

    fn reprepare_create(
        &self,
        req: &Request,
        r: &Receipts,
        backend: Option<host_bind::Backend>,
        resolved: &[host_bind::Resolved],
        stamp: &str,
    ) -> Result<(model::Create, BTreeSet<String>)> {
        let mut fresh: model::Create = parse(&req.body)?;
        let mut foreign = BTreeSet::new();
        let mut risks = fresh.prepare(self, r, &mut foreign)?;
        self.pin_networks(req, &mut fresh, &foreign)?;
        if let Some(backend) = backend {
            fresh.rewrite_host_binds(backend, resolved, &mut risks)?;
        }
        fresh.Labels.as_mut().unwrap().insert(STAMP.into(), stamp.into());
        Ok((fresh, foreign))
    }

    fn pin_networks(&self, req: &Request, create: &mut model::Create, foreign: &BTreeSet<String>) -> Result<()> {
        if !foreign.is_empty() {
            let prefix = model::network_prefix(&self.config.environment_name)?;
            create.pin_networks(foreign, &prefix, req.param("name").unwrap_or_default())?;
        }
        Ok(())
    }

    fn describe_network_joins(
        &self,
        stamp: &str,
        join: Option<&net_join::Join>,
        risks: &mut Vec<String>,
        details: &mut Details,
    ) -> Result<()> {
        if let Some(join) = join {
            let networks = self.control.resolve_networks(&self.config.environment, stamp, join.clone(), false)?;
            if networks.iter().any(|network| !network.granted) {
                risks.push("Join a This PC network".into());
                details.joins_network = true;
                details.checked_request = Some(stamp.into());
            }
        }
        Ok(())
    }

    fn verify_network_joins(&self, stamp: &str, join: Option<&net_join::Join>) -> Result<()> {
        if let Some(join) = join {
            self.control.resolve_networks(&self.config.environment, stamp, join.clone(), true)?;
        }
        Ok(())
    }

    fn connect_network(&self, client: &Reader, req: &Request, key: &str) -> Result<(u16, Value)> {
        req.check(&[], true, false)?;
        let mut connect: model::Connect = parse(&req.body)?;
        let mut foreign = BTreeSet::new();
        let r = self.receipts.lock().unwrap();
        let (container, inspected) = self.resource("containers", connect.Container.as_deref().unwrap_or_default(), &r)?;
        let network = self.network_for_join(key, &r, &mut foreign)?;
        let prefix = if foreign.is_empty() {
            connect.EndpointConfig = Some(connect.EndpointConfig.take().unwrap_or_default().own(&network)?);
            None
        } else {
            let prefix = model::network_prefix(&self.config.environment_name)?;
            self.check_joinable(&inspected, &container, &r, &prefix)?;
            connect.EndpointConfig = Some(connect.EndpointConfig.take().unwrap_or_default().foreign(&network, &prefix)?);
            Some(prefix)
        };
        drop(r);
        connect.Container = Some(container.clone());
        let mut body = serde_json::to_value(connect)?;
        let mut guard = None;
        if let Some(prefix) = prefix {
            use sha2::{Digest, Sha256};
            let stamp = format!("{:032x}", super::control::random()?);
            let mut details = Details { target: container.clone(), ..Default::default() };
            let mut risks = Vec::new();
            let join = net_join::Join {
                container: Some(container.clone()),
                name: inspected["Name"].as_str().and_then(|name| name.strip_prefix('/')).ok_or(Error::Engine)?.into(),
                hostname: inspected["Config"]["Hostname"].as_str().ok_or(Error::Engine)?.into(),
                aliases: BTreeMap::from([(network.clone(), endpoint_aliases(&body["EndpointConfig"])?)]),
            };
            self.describe_network_joins(&stamp, Some(&join), &mut risks, &mut details)?;
            if !risks.is_empty() {
                body.sort_all_objects();
                let digest = Sha256::digest(serde_json::to_vec(&("network connect", &network, &body))?).into();
                self.control.hold(client, &self.config.environment, risks, details, digest, req.short_wait)?;
            }
            let admission = self.join_admission.lock().unwrap();
            self.verify_network_joins(&stamp, Some(&join))?;
            let r = self.receipts.lock().unwrap();
            let (current, inspected) = self.resource("containers", &container, &r)?;
            if current != container {
                return not_found();
            }
            self.check_joinable(&inspected, &container, &r, &prefix)?;
            if inspected["Name"].as_str().and_then(|name| name.strip_prefix('/')) != Some(&join.name)
                || inspected["Config"]["Hostname"] != join.hostname
            {
                return deny("container DNS identities changed during approval");
            }
            let inventory = self.container_inventory(&r.environment)?;
            let donor = format!("container:{container}");
            if inventory.as_array().ok_or(Error::Engine)?.iter().any(|row| row["HostConfig"]["NetworkMode"] == donor) {
                return deny("another container shares this network namespace");
            }
            guard = Some((r, admission));
        }
        let response = Response::json(&self.engine, "POST", &req.target(&format!("/networks/{network}/connect")), &body);
        drop(guard);
        response
    }

    fn release_bind(&self, stamp: &str) -> Result<bool> {
        if self.control.resolve_binds(&self.config.environment, stamp, host_bind::Action::Release, Vec::new()).is_err() {
            return Ok(false);
        }
        let mut r = self.receipts.lock().unwrap();
        if r.release_binds.remove(stamp) {
            self.save(&r)?;
        }
        Ok(true)
    }

    pub(crate) fn release_expired_binds(&self) {
        let releases = self.receipts.lock().unwrap().release_binds.iter().take(16).cloned().collect::<Vec<_>>();
        for stamp in releases {
            if !matches!(self.release_bind(&stamp), Ok(true)) {
                break;
            }
        }
    }

    pub(crate) fn missing_bind_receipts(&self, mut ids: Vec<String>) -> Option<Vec<String>> {
        let r = self.receipts.try_lock().ok()?;
        ids.retain(|id| !r.pending.contains(id) && !r.host_bind_stamps.values().any(|stamp| stamp == id));
        Some(ids)
    }

    fn verify_binds(&self, sources: &[host_bind::Source]) -> Result<()> {
        if sources.is_empty() {
            return Ok(());
        }
        let id = format!("{:032x}", super::control::random()?);
        let binds = sources.iter().map(|s| host_bind::Bind { source: s.path.clone(), read_only: s.read_only }).collect();
        let checked = self
            .control
            .resolve_binds(&self.config.environment, &id, host_bind::Action::Verify, binds)
            .map_err(|_| Error::Denied("host bind could not be rechecked; recreate the container"))?;
        if !checked.iter().map(|bind| &bind.source).eq(sources) {
            return deny("host bind changed since creation; recreate the container");
        }
        Ok(())
    }

    pub fn dispatch(&self, client: &mut Reader, req: Request) -> Result<Option<Response>> {
        let permit = self.buffered.take(PERMIT_PATIENCE)?;
        if super::control::gone(client.get_ref()) {
            return deny("client left before its turn");
        }
        let parts = req.path[1..].split('/').collect::<Vec<_>>();
        let method = req.method.as_str();
        let route = (method, parts.as_slice());
        match route {
            ("POST", ["build"] | ["images", "load" | "create"]) => {
                let (response, operation) = self.images.begin(&req, &self.config)?;
                drop(permit);
                drop(req);
                operation.stream(response, client.get_mut());
                return Ok(None);
            }
            ("POST", ["images", middle @ .., "tag"]) if !middle.is_empty() => {
                return output(client, self.images.tag(&req, &middle.join("/"))?);
            }
            ("DELETE", ["images", middle @ ..]) if !middle.is_empty() => {
                return output(client, self.images.remove(&req, &middle.join("/"))?);
            }
            ("GET", ["events"]) => {
                req.check(&["since", "until", "filters"], false, false)?;
                let response = Response::open(&self.engine, method, &req.target("/events"), &[], false)?;
                drop(permit);
                let _ = response.events(client.get_mut(), |event| self.event_visible(event));
                return Ok(None);
            }
            ("POST", [kind @ ("containers" | "volumes" | "networks"), "prune"]) => return output(client, (200, self.prune(&req, kind)?)),
            ("GET" | "HEAD", ["_ping"]) => {
                req.check(&[], false, false)?;
                self.get("/version")?;
                // A native core may have exited between Drain and Docker
                // stop. A new owner must replace that process on adoption.
                if self.control.draining() {
                    wire::reply(client.get_mut(), 503, &[])?;
                    return Ok(None);
                }
                let body = if method == "HEAD" { "" } else { "OK" };
                write!(
                    client.get_mut(),
                    "HTTP/1.1 200 OK\r\nAPI-Version: {}\r\nOSType: linux\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{body}",
                    wire::VERSION
                )?;
                return Ok(None);
            }
            ("GET", ["version"]) => {
                req.check(&[], false, false)?;
                let v = self.get("/version")?;
                // Without Components the Docker CLI makes its Engine section
                // of these. buildx tells the BuildKit version by Version.
                let version = json!({
                    "Version":v["Version"].as_str(), "ApiVersion":wire::VERSION, "MinAPIVersion":wire::VERSION,
                    "Os":v["Os"].as_str(), "Arch":v["Arch"].as_str(),
                });
                return output(client, (200, version));
            }
            ("GET", ["info"]) => {
                req.check(&[], false, false)?;
                let v = self.get("/info")?;
                // Attached Compose uses the engine clock to subscribe to
                // container events before it starts the services.
                let info = json!({
                    "OSType":"linux", "Architecture":v["Architecture"], "ServerVersion":v["ServerVersion"],
                    "NCPU":v["NCPU"], "MemTotal":v["MemTotal"], "SystemTime":v["SystemTime"].as_str(),
                });
                return output(client, (200, info));
            }
            ("GET", ["images", "json"]) => req.check(&["all", "filters", "digests", "shared-size"], false, false)?,
            ("GET", ["images", middle @ .., "json"])
                if !middle.is_empty()
                    && middle.iter().all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.:@".contains(&c))) =>
            {
                req.check(&["platform"], false, false)?
            }
            ("GET", ["containers", "json"] | ["volumes"]) => {
                let list = self.list(&req, &mut self.receipts.lock().unwrap())?;
                return output(client, (200, list));
            }
            ("GET", ["networks"]) => return output(client, (200, self.list_networks(&req)?)),
            ("GET", ["networks", key]) => return output(client, (200, self.inspect_network(&req, key)?)),
            ("POST", ["containers" | "networks" | "volumes", "create"] | ["containers", _, "exec"]) => {
                let result = self.create(client, &req)?;
                return output(client, result);
            }
            ("POST", ["networks", key, "connect"]) => return output(client, self.connect_network(client, &req, key)?),
            _ => return self.target(client, &req, &parts, permit),
        }
        Ok(Some(Response::open(&self.engine, method, &req.target(&req.path), &[], false)?))
    }

    fn target(&self, client: &mut Reader, req: &Request, parts: &[&str], permit: Permit) -> Result<Option<Response>> {
        let [kind, key, tail @ ..] = parts else { return deny("unsupported Docker endpoint") };
        let method = req.method.as_str();
        let mut r = self.receipts.lock().unwrap();
        let mut body = Vec::new();
        let mut stream = false;
        let mut start_binds = Vec::new();
        let mut start_networks = BTreeSet::new();
        let id = match (*kind, method, tail) {
            ("containers", "GET", ["json" | "logs" | "stats" | "top" | "changes"])
            | (
                "containers",
                "POST",
                ["start" | "stop" | "restart" | "kill" | "pause" | "unpause" | "wait" | "attach" | "resize" | "rename"],
            )
            | ("containers", "DELETE", []) => {
                let keys: &[&str] = match tail {
                    ["json"] => &["size"],
                    ["logs"] => &["stdout", "stderr", "follow", "since", "until", "timestamps", "tail", "details"],
                    ["stats"] => &["stream", "one-shot"],
                    ["stop" | "restart" | "kill"] => {
                        if req.param("t").is_some_and(|s| !matches!(s.parse::<u32>(), Ok(0..=wire::MAX_STOP))) {
                            return deny("unsupported stop timeout");
                        }
                        &["t", "signal"]
                    }
                    ["wait"] => &["condition"],
                    ["attach"] => &["stdin", "stdout", "stderr", "stream", "logs", "detachKeys"],
                    ["resize"] => &["w", "h"],
                    ["rename"] => {
                        name(req.param("name").unwrap_or_default())?;
                        &["name"]
                    }
                    [] => &["v", "force"],
                    _ => &[],
                };
                stream = matches!(tail, ["attach" | "logs" | "stats" | "wait"]);
                req.check(keys, false, tail == ["attach"])?;
                let (id, inspected) = self.resource("containers", key, &r)?;
                if tail == ["rename"] && self.has_foreign_network(&inspected, &r) {
                    return deny("disconnect from the This PC network before renaming this container");
                }
                if matches!(tail, ["start" | "restart"]) {
                    start_binds = r.host_binds.get(&id).cloned().unwrap_or_default();
                    if start_binds.is_empty() && has_host_binds(&inspected) {
                        return deny("host bind has no identity receipt; recreate the container");
                    }
                    let mode = network_mode(&inspected)?;
                    if r.joinable.contains(&id)
                        && !mode.starts_with("container:")
                        && inspected["Config"]["NetworkDisabled"] != true
                        && !inspected["NetworkSettings"]["Networks"].is_object()
                    {
                        return deny("container network attachments could not be verified; recreate the container");
                    }
                    for endpoint in self.foreign_endpoints(&inspected, &r) {
                        // By name alone the engine would take whatever network
                        // has the name at the start.
                        if endpoint["NetworkID"] == "" {
                            return deny(NETWORK_UNPINNED);
                        }
                        if !r.joinable.contains(&id) {
                            return deny(
                                "network attachment predates the shared-network checks, or its network was removed; recreate the container",
                            );
                        }
                        let identity = endpoint["NetworkID"]
                            .as_str()
                            .filter(|id| net_join::valid_id(id))
                            .ok_or(Error::Denied("This PC network attachment has no verified ID; recreate the container"))?;
                        start_networks.insert(identity.to_owned());
                    }
                    // The primary mode can still carry the recorded ID when
                    // Docker omits the corresponding endpoint from inspect.
                    if !matches!(mode, "" | "default" | "bridge" | "host" | "none")
                        && mode != self.config.default_network
                        && !mode.starts_with("container:")
                        && !r.networks.contains(mode)
                    {
                        if !r.joinable.contains(&id) || !net_join::valid_id(mode) {
                            return deny("This PC network attachment has no verified ID; recreate the container");
                        }
                        start_networks.insert(mode.into());
                    }
                }
                if matches!(tail, ["start" | "restart"])
                    && let Some(donor) = network_mode(&inspected)?.strip_prefix("container:")
                {
                    self.check_network_container(donor, &r)?;
                }
                id
            }
            ("containers", "GET" | "HEAD", ["archive"]) => {
                req.check(&["path"], false, false)?;
                stream = true;
                self.container(key, &r)?
            }
            ("volumes", "GET", []) => {
                req.check(&["force"], false, false)?;
                self.volume(key, &r)?;
                key.to_string()
            }
            ("volumes", "DELETE", []) => {
                let result = self.remove_volume(req, key, &mut r)?;
                drop(r);
                return output(client, result);
            }
            ("networks", "DELETE", []) => {
                req.check(&["verbose", "scope"], false, false)?;
                self.network(key, &r)?
            }
            ("networks", "POST", ["disconnect"]) => {
                req.check(&[], true, false)?;
                let mut connect: model::Connect = parse(&req.body)?;
                if let Some(endpoint) = &mut connect.EndpointConfig {
                    endpoint.check()?
                }
                let (container, inspected) = self.resource("containers", connect.Container.as_deref().unwrap_or_default(), &r)?;
                let mut foreign = BTreeSet::new();
                let network = self.network_for_join(key, &r, &mut foreign)?;
                if !foreign.is_empty() {
                    let attached = inspected["NetworkSettings"]["Networks"]
                        .as_object()
                        .is_some_and(|networks| networks.values().any(|endpoint| endpoint["NetworkID"] == network));
                    if !attached || connect.Force == Some(true) {
                        return not_found();
                    }
                }
                connect.Container = Some(container);
                body = serde_json::to_vec(&connect)?;
                network
            }
            ("exec", "GET", ["json"]) | ("exec", "POST", ["start" | "resize"]) => {
                let owner = r.execs.get(*key).ok_or(Error::Missing)?;
                if self.container(owner, &r)? != *owner {
                    return not_found();
                }
                if tail == ["start"] {
                    req.check(&[], true, true)?;
                    body = serde_json::to_vec(&parse::<model::Start>(&req.body)?)?;
                    r.started.insert(key.to_string());
                    self.save(&r)?;
                    stream = true;
                } else {
                    req.check(&["w", "h"], false, false)?
                }
                key.to_string()
            }
            _ => return deny("unsupported Docker endpoint"),
        };
        let mut path = format!("/{kind}/{id}");
        if let [suffix] = tail {
            path.push('/');
            path.push_str(suffix)
        }
        let target = req.target(&path);
        // Keep mutable volume names and the rename check serialized with
        // other engine mutations, including a concurrent network connect.
        let guard = if *kind == "volumes" || tail == ["rename"] {
            Some(r)
        } else {
            drop(r);
            None
        };
        if stream {
            return Ok(Some(Response::open(&self.engine, method, &target, &body, req.upgrade)?));
        }
        let data = if body.is_empty() { Value::Null } else { serde_json::from_slice(&body)? };
        self.verify_binds(&start_binds)?;
        for id in start_networks {
            if !self.get(&format!("/networks/{id}")).is_ok_and(|network| network["Id"] == id) {
                return deny("network attachment no longer resolves to its recorded ID; recreate the container");
            }
        }
        // These answer with no body to keep, and a stop can take as long as
        // the container's grace period.
        let _permit = (*kind != "containers" || !matches!(tail, ["start" | "stop" | "restart" | "kill"])).then_some(permit);
        let result = Response::json(&self.engine, method, &target, &data)?;
        if method == "DELETE" && (200..300).contains(&result.0) {
            let mut r = guard.unwrap_or_else(|| self.receipts.lock().unwrap());
            if *kind == "containers" {
                r.retire(&id);
            } else {
                r.networks.remove(&id);
            }
            self.save(&r)?;
        } else {
            drop(guard);
        }
        output(client, result)
    }
}

/// The query for what carries this environment's owner label.
fn labeled(environment: &str, mut filters: Value) -> String {
    filters["label"] = json!([format!("{OWNER}={environment}")]);
    form_urlencoded::Serializer::new(String::new()).append_pair("filters", &filters.to_string()).finish()
}

fn endpoint_aliases(endpoint: &Value) -> Result<Vec<String>> {
    if endpoint["Aliases"].is_null() { Ok(Vec::new()) } else { Ok(serde_json::from_value(endpoint["Aliases"].clone())?) }
}

fn network_owned(network: &Value, r: &Receipts) -> bool {
    owned(network, &r.environment) && network["Id"].as_str().is_some_and(|id| r.networks.contains(id))
}

fn redact_network_endpoints(network: &mut Value, r: &Receipts) {
    let Some(fields) = network.as_object_mut() else { return };
    // Keep the v1.45 network configuration. Other fields can describe
    // endpoints indirectly, such as Services and Peers in verbose inspect.
    fields.retain(|key, value| match key.as_str() {
        "Containers" => {
            if let Some(endpoints) = value.as_object_mut() {
                endpoints.retain(|id, _| r.containers.contains(id));
            } else {
                *value = Value::Null;
            }
            true
        }
        "Name" | "Id" | "Created" | "Scope" | "Driver" | "EnableIPv4" | "EnableIPv6" | "IPAM" | "Internal" | "Attachable" | "Ingress"
        | "ConfigFrom" | "ConfigOnly" | "Options" | "Labels" => true,
        _ => false,
    });
}

fn same_binds(before: &[host_bind::Resolved], after: &[host_bind::Resolved]) -> bool {
    before.iter().zip(after).all(|(old, new)| old.source == new.source && (!old.granted || new.granted))
}

fn has_host_binds(container: &Value) -> bool {
    [&container["Mounts"], &container["HostConfig"]["Mounts"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .any(|m| m["Type"] == "bind")
        || container["HostConfig"]["Binds"].as_array().is_some_and(|binds| !binds.is_empty())
}

impl Receipts {
    pub(crate) fn check_binds(&self, sources: &[host_bind::Source]) -> Result<()> {
        for (i, source) in sources.iter().enumerate() {
            if sources[..i]
                .iter()
                .chain(self.host_binds.values().chain(self.pending_binds.values()).flatten())
                .any(|old| host_bind::overlaps(source, old))
            {
                return deny("host bind overlaps writable host access");
            }
        }
        Ok(())
    }

    fn forget_pending(&mut self, stamp: &str) {
        self.pending.remove(stamp);
        self.pending_at.remove(stamp);
        self.pending_images.remove(stamp);
        self.pending_binds.remove(stamp);
        self.pending_joinable.remove(stamp);
    }

    fn cancel_pending(&mut self, stamp: &str) {
        if self.pending_binds.contains_key(stamp) {
            self.release_binds.insert(stamp.into());
        }
        self.forget_pending(stamp);
    }

    fn promote_pending(&mut self, stamp: &str, key: &str) {
        if let Some(binds) = self.pending_binds.remove(stamp) {
            self.host_binds.insert(key.into(), binds);
            self.host_bind_stamps.insert(key.into(), stamp.into());
        }
        if self.pending_joinable.remove(stamp) {
            self.joinable.insert(key.into());
        }
        self.forget_pending(stamp);
        self.containers.insert(key.into());
    }
    // Only run after a complete, successful list and stamp recovery.
    fn expire(&mut self, time: u64) -> bool {
        let mut changed = false;
        let before = self.pending.len() + self.execs.len();
        self.pending.retain(|key| {
            let at = self.pending_at.entry(key.clone()).or_insert_with(|| {
                changed = true;
                time
            });
            self.inspecting.contains(key) || time.saturating_sub(*at) < GRACE
        });
        self.pending_at.retain(|key, _| self.pending.contains(key));
        self.pending_images.retain(|key, _| self.pending.contains(key));
        self.pending_joinable.retain(|key| self.pending.contains(key));
        self.pending_binds.retain(|key, _| {
            if self.pending.contains(key) {
                true
            } else {
                self.release_binds.insert(key.clone());
                false
            }
        });
        self.execs.retain(|key, _| {
            let at = self.exec_at.entry(key.clone()).or_insert_with(|| {
                changed = true;
                time
            });
            self.started.contains(key) || time.saturating_sub(*at) < GRACE
        });
        self.exec_at.retain(|key, _| self.execs.contains_key(key));
        changed || before != self.pending.len() + self.execs.len()
    }
    fn retire(&mut self, key: &str) {
        if self.containers.remove(key) {
            self.joinable.remove(key);
            self.host_binds.remove(key);
            if let Some(stamp) = self.host_bind_stamps.remove(key) {
                self.release_binds.insert(stamp);
            }
            self.removed.push_back(key.into());
            if self.removed.len() > 1024 {
                self.removed.pop_front();
            }
            self.execs.retain(|_, owner| owner != key);
            self.started.retain(|id| self.execs.contains_key(id));
            self.exec_at.retain(|id, _| self.execs.contains_key(id));
        }
    }

    fn recover(&mut self, key: &str, labels: &Value, image: Option<&str>) -> bool {
        if hex_id(key)
            && labels[OWNER] == self.environment
            && let Some(stamp) = labels[STAMP].as_str()
            && self.pending_images.get(stamp).is_none_or(|expected| Some(expected.as_str()) == image)
            && self.pending.contains(stamp)
            && !self.inspecting.contains(stamp)
        {
            self.promote_pending(stamp, key);
            return true;
        }
        false
    }

    fn recover_list(&mut self, rows: &[Value]) -> bool {
        let mut changed = false;
        for row in rows {
            if let Some(key) = row["Id"].as_str() {
                changed |= self.recover(key, &row["Labels"], row["ImageID"].as_str())
            }
        }
        changed
    }

    fn shows(&self, event: &Value) -> bool {
        let actor = &event["Actor"];
        let Some(id) = actor["ID"].as_str() else { return false };
        if actor["Attributes"].get(OWNER).is_some_and(|v| *v != self.environment) {
            return false;
        }
        match event["Type"].as_str() {
            Some("container") if actor["Attributes"][OWNER] == self.environment => {
                self.containers.contains(id)
                    || matches!(event["Action"].as_str(), Some("die" | "destroy")) && self.removed.iter().any(|old| old == id)
            }
            Some("network") => self.networks.contains(id),
            Some("volume") => self.volumes.get(id).is_some_and(|stamp| actor["Attributes"].get(STAMP).is_none_or(|v| *v == *stamp)),
            _ => false,
        }
    }
}

impl Proxy {
    pub(crate) fn event_visible(&self, event: &Value) -> bool {
        let mut r = self.receipts.lock().unwrap();
        let actor = &event["Actor"];
        if event["Type"] == "container"
            && let Some(key) = actor["ID"].as_str().filter(|s| hex_id(s))
            && let Some(stamp) = actor["Attributes"][STAMP].as_str()
            && r.pending.contains(stamp)
        {
            // Events have no trustworthy image ID. For lost replies the
            // pending stamp must also match the originally inspected image.
            let mut image = None;
            if r.pending_images.contains_key(stamp) {
                drop(r);
                let Ok(v) = self.get(&format!("/containers/{key}/json")) else { return false };
                if v["Id"] != key || v["Config"]["Labels"][STAMP] != stamp {
                    return false;
                }
                image = v["Image"].as_str().map(str::to_owned);
                r = self.receipts.lock().unwrap();
            }
            if r.recover(key, &actor["Attributes"], image.as_deref()) && self.save(&r).is_err() {
                return false;
            }
        }
        r.shows(event)
    }

    pub fn reconcile(&self) -> Result<()> {
        let execs = {
            let mut r = self.receipts.lock().unwrap();
            let body = self.container_inventory(&r.environment)?;
            let rows = body.as_array().ok_or(Error::Engine)?;
            let live = rows.iter().filter(|v| owned(v, &r.environment)).map(id).collect::<Result<BTreeSet<_>>>()?;
            let changed = r.recover_list(rows);
            let gone = r.containers.difference(&live).cloned().collect::<Vec<_>>();
            for key in &gone {
                r.retire(key)
            }
            if r.expire(now()) || changed || !gone.is_empty() {
                self.save(&r)?
            }
            r.execs.keys().map(|key| (key.clone(), r.started.contains(key))).collect::<Vec<_>>()
        };
        // Release the lock across potentially many independent inspections.
        // Never retire an exec that started after this pass took its snapshot.
        let mut expired = Vec::new();
        for (key, started) in execs {
            match self.get(&format!("/exec/{key}/json")) {
                Err(Error::Missing) => expired.push(key),
                Ok(v) if v["Running"] == false && (started || v["Pid"].as_u64().unwrap_or(0) > 0) => expired.push(key),
                _ => (),
            }
        }
        if !expired.is_empty() {
            let mut r = self.receipts.lock().unwrap();
            for key in expired {
                r.execs.remove(&key);
                r.exec_at.remove(&key);
                r.started.remove(&key);
            }
            self.save(&r)?;
        }
        Ok(())
    }

    /// Retires the receipts of what another client removed from the engine.
    /// Each kind stands alone, and a pass that cannot tell leaves the
    /// receipts to a later one. The engine reads every image to list them, so
    /// tags have their turn less often.
    pub fn sweep(&self, minute: u64) {
        let _ = self.sweep_networks();
        let _ = self.sweep_volumes(Duration::from_secs(GRACE));
        if minute.is_multiple_of(IMAGE_MINUTES) {
            let _ = self.images.sweep();
        }
    }

    /// The engine never gives a network ID twice, and a receipt is written
    /// only once it has answered with one. So an ID the list lacks and the
    /// engine then does not know is gone for good.
    pub(crate) fn sweep_networks(&self) -> Result<()> {
        let known = self.receipts.lock().unwrap().networks.clone();
        if known.is_empty() {
            return Ok(());
        }
        let list = self.get(&format!("/networks?{}", labeled(&self.config.environment, json!({}))))?;
        let live = list.as_array().ok_or(Error::Engine)?.iter().map(id).collect::<Result<BTreeSet<_>>>()?;
        let absent: Vec<_> = known.difference(&live).collect();
        let (gone, outcome) = self.asked_networks.ask(&absent, |key| match self.get(&format!("/networks/{key}")) {
            Err(Error::Missing) => Ok(true),
            answer => answer.map(|_| false),
        });
        if !gone.is_empty() {
            let mut r = self.receipts.lock().unwrap();
            for key in gone {
                r.networks.remove(key);
            }
            self.save(&r)?;
        }
        outcome
    }

    /// A volume's receipt is older than the volume, and stays when the answer
    /// to its creation is lost: the engine can still be making it. So the
    /// volume has to stay away for `grace` before its receipt goes. The stamp
    /// tells it from another volume that took the name.
    pub(crate) fn sweep_volumes(&self, grace: Duration) -> Result<()> {
        let known = self.receipts.lock().unwrap().volumes.clone();
        if known.is_empty() {
            return Ok(());
        }
        // Only the local driver's: one of another that is down would leave
        // the list incomplete, which the engine tells in a warning.
        let list = self.get(&format!("/volumes?{}", labeled(&self.config.environment, json!({"driver":["local"]}))))?;
        if !list["Warnings"].is_null() && list["Warnings"].as_array().is_none_or(|warnings| !warnings.is_empty()) {
            return Err(Error::Engine);
        }
        let rows = match list.get("Volumes").ok_or(Error::Engine)? {
            Value::Null => &[],
            rows => rows.as_array().ok_or(Error::Engine)?.as_slice(),
        };
        let mut live = BTreeSet::new();
        for row in rows {
            let key = row["Name"].as_str().ok_or(Error::Engine)?;
            if let Some(stamp) = known.get(key)
                && stamped(row, stamp)?
            {
                live.insert(key);
            }
        }
        let now = Instant::now();
        let mut due = Vec::new();
        {
            let mut r = self.receipts.lock().unwrap();
            let mut before = std::mem::take(&mut r.absent);
            for (key, stamp) in known.iter().filter(|(key, _)| !live.contains(key.as_str())) {
                let since = before.remove(key).filter(|(old, _)| old == stamp).map_or(now, |(_, since)| since);
                if now.duration_since(since) >= grace {
                    due.push(key);
                }
                r.absent.insert(key.clone(), (stamp.clone(), since));
            }
        }
        let (mut gone, outcome) = self.asked_volumes.ask(&due, |key| match self.get(&format!("/volumes/{key}")) {
            Err(Error::Missing) => Ok(true),
            Ok(v) if v["Name"] == *key => Ok(!stamped(&v, &known[key])?),
            answer => Err(answer.err().unwrap_or(Error::Engine)),
        });
        let mut r = self.receipts.lock().unwrap();
        // A creation under the same name meanwhile has a stamp of its own.
        gone.retain(|key| r.volumes.get(*key) == known.get(*key));
        if !gone.is_empty() {
            for key in gone {
                r.volumes.remove(key);
                r.absent.remove(key);
            }
            self.save(&r)?;
        }
        outcome
    }

    // An engine-wide prune cannot check receipts. Enumerate under the
    // environment lock and let the engine refuse resources still in use.
    fn prune(&self, req: &Request, kind: &str) -> Result<Value> {
        req.check(&["filters"], false, false)?;
        let mut filters = BTreeMap::new();
        if let Some(raw) = req.param("filters") {
            let parsed: BTreeMap<String, Value> = strict(raw.as_bytes())?;
            if kind == "volumes" && !parsed.contains_key("all") {
                return deny("volume prune requires all=true");
            }
            for (key, value) in parsed {
                match key.as_str() {
                    "label" => {
                        filters.insert(key, value);
                    }
                    "all" if kind == "volumes" && (value == json!(["true"]) || value == json!({"true":true})) => (),
                    _ => return deny("unsupported prune filters"),
                }
            }
        } else if kind == "volumes" {
            return deny("volume prune requires all=true");
        }
        let (path, deleted) = match kind {
            "containers" => ("/containers/json", "ContainersDeleted"),
            "volumes" => ("/volumes", "VolumesDeleted"),
            _ => ("/networks", "NetworksDeleted"),
        };
        let mut query = vec![("filters".into(), serde_json::to_string(&filters)?)];
        if kind == "containers" {
            query.push(("all".into(), "1".into()))
        }
        let list = Request {
            short_wait: false,
            method: "GET".into(),
            path: path.into(),
            query,
            body: vec![],
            upgrade: false,
            session: vec![],
            _upload: None,
        };
        let mut r = self.receipts.lock().unwrap();
        if kind == "volumes" {
            self.check_volume_removal()?;
        }
        let data = self.list(&list, &mut r)?;
        let values = if kind == "volumes" { &data["Volumes"] } else { &data };
        let mut removed = Vec::new();
        for row in values.as_array().ok_or(Error::Engine)? {
            let key = if kind == "volumes" { row["Name"].as_str().ok_or(Error::Engine)?.into() } else { id(row)? };
            if kind == "containers" && !matches!(row["State"].as_str(), Some("created" | "exited" | "dead")) {
                continue;
            }
            let status = Response::json(&self.engine, "DELETE", &format!("/{kind}/{key}"), &Value::Null)?.0;
            if (200..300).contains(&status) {
                match kind {
                    "containers" => {
                        r.retire(&key);
                    }
                    "volumes" => {
                        r.volumes.remove(&key);
                    }
                    _ => {
                        r.networks.remove(&key);
                    }
                }
                removed.push(key);
            }
        }
        self.save(&r)?;
        Ok(json!({deleted:removed,"SpaceReclaimed":0}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_buffer_permits_are_released() {
        let all = Permits::default();
        let mut permits = (0..4).map(|_| all.take(Duration::ZERO).unwrap()).collect::<Vec<_>>();
        assert!(matches!(all.take(Duration::from_millis(1)), Err(Error::Denied("proxy busy"))));
        // Twelve more, as Compose sends them, each get a turn.
        let began = std::time::Instant::now();
        std::thread::scope(|s| {
            let waiting = (0..12).map(|_| s.spawn(|| all.take(Duration::from_secs(20)).is_ok())).collect::<Vec<_>>();
            permits.pop();
            assert!(waiting.into_iter().all(|turn| turn.join().unwrap()));
        });
        assert!(began.elapsed() < Duration::from_secs(10), "a freed slot woke nobody");
        drop(permits);
        assert_eq!(*all.active.lock().unwrap(), 0);
    }
    #[test]
    fn targeted_stop_releases_the_environment_lock() {
        use std::{
            io::BufRead,
            os::unix::net::{UnixListener, UnixStream},
        };
        let root = tempfile::tempdir().unwrap();
        let config=strict(br#"{"environment":"guest","default_network":"guest-net","gid":1000,"control_uid":1001,"guest_work":"/work","work_volume":"work","socket_volume":"ipc","private_volumes":["state"]}"#).unwrap();
        let socket = root.path().join("engine");
        let listener = UnixListener::bind(&socket).unwrap();
        let proxy = Proxy::new(config, socket, root.path().into(), root.path().into()).unwrap();
        let id = "c".repeat(64);
        proxy.receipts.lock().unwrap().containers.insert(id.clone());
        std::thread::scope(|s| {
            s.spawn(|| {
                for (i, reply) in [json!({"Id":id,"Config":{"Labels":{OWNER:"guest"}}}), json!({})].into_iter().enumerate() {
                    let mut reader = Reader::new(listener.accept().unwrap().0);
                    let mut head = String::new();
                    while !head.ends_with("\r\n\r\n") {
                        assert_ne!(reader.read_line(&mut head).unwrap(), 0)
                    }
                    if i == 1 {
                        assert!(head.contains(&format!("/{id}/stop?t=600 ")));
                        assert!(proxy.receipts.try_lock().is_ok());
                        assert_eq!(*proxy.buffered.active.lock().unwrap(), 0);
                    }
                    wire::reply(reader.get_mut(), 200, reply.to_string().as_bytes()).unwrap();
                }
            });
            let (mut client, server) = UnixStream::pair().unwrap();
            client.write_all(b"POST /v1.45/containers/test/stop?t=600 HTTP/1.1\r\nHost: docker\r\n\r\n").unwrap();
            super::super::server::exchange(server, &proxy);
        });
    }
    #[test]
    fn image_checks_release_the_lock_and_withhold_ownership_until_verified() {
        use std::{
            io::{BufRead, Read},
            os::unix::net::{UnixListener, UnixStream},
        };
        let root = tempfile::tempdir().unwrap();
        let config=strict(br#"{"environment":"guest","default_network":"guest-net","gid":1000,"control_uid":1001,"guest_work":"/work","work_volume":"work","socket_volume":"ipc","private_volumes":["state"]}"#).unwrap();
        let socket = root.path().join("engine");
        let listener = UnixListener::bind(&socket).unwrap();
        let proxy = Proxy::new(config, socket, root.path().into(), root.path().into()).unwrap();
        let key = "d".repeat(64);
        let image = format!("sha256:{}", "a".repeat(64));
        std::thread::scope(|s| {
            s.spawn(|| {
                for (i, (status, reply)) in
                    [(200, json!({"Id":image,"Config":null})), (201, json!({"Id":key})), (200, json!({"Id":key,"Image":image}))]
                        .into_iter()
                        .enumerate()
                {
                    let mut reader = Reader::new(listener.accept().unwrap().0);
                    let mut head = String::new();
                    while !head.ends_with("\r\n\r\n") {
                        assert_ne!(reader.read_line(&mut head).unwrap(), 0)
                    }
                    if status == 200 {
                        assert!(head.starts_with("GET "));
                        let mut state = proxy.receipts.try_lock().unwrap();
                        assert!(state.containers.is_empty());
                        if i == 2 {
                            let stamp = state.pending.first().unwrap().clone();
                            assert!(!state.recover(&key, &json!({OWNER:"guest",STAMP:stamp}), Some(&image)));
                            proxy.save(&state).unwrap();
                            let mut after_exit: Receipts = strict(&fs::read(root.path().join("receipts.json")).unwrap()).unwrap();
                            assert!(after_exit.containers.is_empty());
                            assert!(after_exit.recover(&key, &json!({OWNER:"guest",STAMP:stamp}), Some(&image)));
                        } else {
                            assert!(state.pending.is_empty());
                        }
                    } else {
                        let size = head.lines().find_map(|s| s.strip_prefix("Content-Length: ")).unwrap().parse::<usize>().unwrap();
                        reader.read_exact(&mut vec![0; size]).unwrap();
                    }
                    wire::reply(reader.get_mut(), status, reply.to_string().as_bytes()).unwrap();
                }
            });
            let (mut client, server) = UnixStream::pair().unwrap();
            client
                .write_all(b"POST /v1.45/containers/create HTTP/1.1\r\nHost: test\r\nContent-Length: 13\r\n\r\n{\"Image\":\"i\"}")
                .unwrap();
            super::super::server::exchange(server, &proxy);
        });
        assert!(proxy.receipts.lock().unwrap().containers.contains(&key));
    }

    #[test]
    fn pending_and_never_started_receipts_expire_and_queue_host_bind_release() {
        let mut r = Receipts::default();
        r.pending.insert("lost".into());
        r.pending_binds.insert(
            "lost".into(),
            vec![host_bind::Source { path: r"E:\test".into(), read_only: true, identity: "file".into(), parents: vec![] }],
        );
        r.execs.insert("unstarted".into(), "c".into());
        r.execs.insert("running".into(), "c".into());
        r.started.insert("running".into());
        assert!(r.expire(100));
        assert!(!r.expire(100 + GRACE - 1));
        assert!(r.release_binds.is_empty());
        assert!(r.expire(100 + GRACE));
        assert!(r.pending.is_empty() && r.pending_at.is_empty());
        assert!(r.pending_binds.is_empty() && r.release_binds.contains("lost"));
        assert_eq!(r.execs.len(), 1);
        assert!(r.exec_at.contains_key("running"));
    }

    #[test]
    fn host_bind_release_survives_lost_create_reply_and_container_removal() {
        let mut r = Receipts { environment: "guest".into(), ..Default::default() };
        let id = "a".repeat(64);
        let stamp = "b".repeat(32);
        r.pending.insert(stamp.clone());
        r.pending_binds.insert(
            stamp.clone(),
            vec![host_bind::Source { path: r"E:\test".into(), read_only: true, identity: "file".into(), parents: vec![] }],
        );
        assert!(r.recover(&id, &json!({OWNER:"guest",STAMP:stamp}), None));
        assert!(r.host_binds.contains_key(&id) && r.release_binds.is_empty());
        r.retire(&id);
        assert!(!r.host_binds.contains_key(&id) && r.release_binds.contains(&stamp));
    }

    #[test]
    fn visibility_requires_receipts_and_checks_available_labels() {
        let mut r = Receipts { environment: "guest".into(), ..Default::default() };
        let mut event = json!({"Type":"container","Actor":{"ID":"c","Attributes":{OWNER:"guest"}}});
        assert!(!r.shows(&event));
        r.containers.insert("c".into());
        assert!(r.shows(&event));
        event["Actor"]["Attributes"][OWNER] = json!("other");
        assert!(!r.shows(&event));
        let mut event = json!({"Type":"volume","Actor":{"ID":"data","Attributes":{OWNER:"guest",STAMP:"old"}}});
        r.volumes.insert("data".into(), "new".into());
        assert!(!r.shows(&event));
        let network = json!({"Type":"network","Actor":{"ID":"net"}});
        assert!(!r.shows(&network));
        r.networks.insert("net".into());
        assert!(r.shows(&network));
        assert!(r.shows(&json!({"Type":"volume","Actor":{"ID":"data"}})));
        assert!(!r.shows(&json!({"Type":"volume","Actor":{"ID":"foreign"}})));
        assert!(!r.shows(&json!({"Type":"container","Actor":{"ID":"c"}})));
        event["Actor"]["Attributes"][STAMP] = json!("new");
        assert!(r.shows(&event));
    }
}
