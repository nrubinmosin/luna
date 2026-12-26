//! Image tags are mutable. A receipt authorizes only the recorded
//! (canonical name, image ID) pair, never other names for that digest.
use crate::{
    Error, Result,
    control::Control,
    deny,
    proxy::Config,
    sweep::Cursor,
    wire::{Request, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
};
#[derive(Clone, Debug, Ord, PartialOrd, Eq, PartialEq, Serialize, Deserialize)]
pub struct Tag(pub String);
impl Tag {
    pub fn parse(name: &str) -> Result<Self> {
        let bad = Error::Denied("invalid image name");
        if name.len() > 384 || name.contains('@') {
            return Err(bad);
        }
        let (repo, tag) = match name.rsplit_once(':') {
            Some((repo, tag)) if !tag.contains('/') => (repo, tag),
            _ => (name, "latest"),
        };
        if tag.len() > 128 || !crate::model::identifier(tag) || repo.is_empty() || repo == "sha256" || crate::model::hex_id(repo) {
            return Err(bad);
        }
        let (host, path) = match repo.split_once('/') {
            Some((host, rest)) if host.contains(['.', ':']) || host == "localhost" => (host, rest),
            _ => ("docker.io", repo),
        };
        let host = if host == "index.docker.io" { "docker.io" } else { host };
        let domain = match host.split_once(':') {
            Some((domain, port)) if port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok() => domain,
            Some(_) => return Err(bad),
            _ => host,
        };
        let valid = |s: &str| {
            crate::model::identifier(s)
                && !s.bytes().any(|b| b.is_ascii_uppercase())
                && s.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
        };
        // Docker's domain components take no underscore or dot run.
        let label = |s: &str| valid(s) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !domain.split('.').all(label) || !path.split('/').all(valid) {
            return Err(bad);
        }
        let library = if host == "docker.io" && !path.contains('/') { "library/" } else { "" };
        Ok(Tag(format!("{host}/{library}{path}:{tag}")))
    }
}

const MAX_RECEIPTS: usize = 4096;
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    environment: String,
    tags: BTreeMap<Tag, String>,
    #[serde(skip)]
    pending: BTreeSet<Tag>,
    /// The names a running `sweep` may still retire. A reservation takes its
    /// own out: what the engine said before it no longer counts.
    #[serde(skip)]
    doubted: BTreeSet<Tag>,
}
pub struct Images {
    engine: PathBuf,
    private: PathBuf,
    state: Mutex<State>,
    /// The image store this process began on, until it finds another.
    store: Mutex<Option<String>>,
    asked: Cursor<Tag>,
    pub prefix: String,
    pub buffers: Arc<tokio::sync::Semaphore>,
}
pub struct Lease {
    images: Arc<Images>,
    names: BTreeSet<Tag>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = self.images.state.lock().unwrap();
        for name in &self.names {
            state.pending.remove(name);
        }
    }
}
impl Images {
    pub fn new(engine: PathBuf, private: PathBuf, environment: &str) -> io::Result<Arc<Self>> {
        let state: State = match std::fs::read(private.join("images.json")) {
            Ok(bytes) => crate::strict(&bytes).map_err(|_| io::Error::other("invalid image receipts"))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => State { environment: environment.to_owned(), ..Default::default() },
            Err(e) => return Err(e),
        };
        if state.tags.len() > MAX_RECEIPTS || state.environment != environment {
            return Err(io::Error::other("wrong image receipt environment"));
        }
        let prefix = format!("luna-{:032x}-", crate::control::random().map_err(|_| io::Error::other("randomness unavailable"))?);
        Ok(Arc::new(Self {
            engine,
            private,
            state: Mutex::new(state),
            store: Mutex::default(),
            asked: Cursor::default(),
            prefix,
            buffers: Arc::new(tokio::sync::Semaphore::new(4)),
        }))
    }
    fn save(&self, state: &State) -> Result<()> {
        crate::proxy::save_file(&self.private, "images", state)
    }
    fn inspect(&self, name: &str) -> Result<Option<Value>> {
        match Response::json(&self.engine, "GET", &format!("/images/{name}/json"), &Value::Null)? {
            (200, v) if v["Id"].as_str().is_some_and(digest) => Ok(Some(v)),
            (404, _) => Ok(None),
            _ => Err(Error::Engine),
        }
    }
    /// The storage driver, and whether it is a containerd snapshotter: the two
    /// kinds of image store share some driver names.
    fn current_store(&self) -> Result<String> {
        let (200, info) = Response::json(&self.engine, "GET", "/info", &Value::Null)? else { return Err(Error::Engine) };
        let driver = info["Driver"].as_str().filter(|driver| !driver.is_empty()).ok_or(Error::Engine)?;
        let kind = info["DriverStatus"].as_array().into_iter().flatten().find(|row| row[0] == "driver-type");
        Ok(format!("{driver} {}", kind.and_then(|row| row[1].as_str()).unwrap_or_default()))
    }
    /// For the start of the process, before the engine can have changed its
    /// store. Without this no tag receipt is retired.
    pub fn learn_store(&self) -> Result<()> {
        *self.store.lock().unwrap() = Some(self.current_store()?);
        Ok(())
    }
    /// Every tag is missing from a store it was not made on. An engine loads
    /// only the containers of its own store, but with `live-restore` this
    /// process can outlive the engine's restart on another one. From then on
    /// the receipts can be of either store, so this never holds again.
    fn same_store(&self) -> Result<()> {
        let current = self.current_store()?;
        let mut store = self.store.lock().unwrap();
        store.take_if(|store| *store != current);
        if store.is_some() { Ok(()) } else { Err(Error::Engine) }
    }
    pub fn reserve(self: &Arc<Self>, names: BTreeSet<Tag>) -> Result<Lease> {
        let mut state = self.state.lock().unwrap();
        if names.len() > 32 || state.pending.len() + names.len() > 256 {
            return deny("too many image names");
        }
        if !names.is_disjoint(&state.pending) {
            return deny("image name busy");
        }
        // Include in-flight creates without blocking replacement of existing tags.
        if state.tags.len() + state.pending.iter().chain(&names).filter(|tag| !state.tags.contains_key(*tag)).count() > MAX_RECEIPTS {
            return deny("image receipt limit reached");
        }
        state.doubted.retain(|name| !names.contains(name));
        state.pending.extend(names.iter().cloned());
        drop(state);
        let lease = Lease { images: self.clone(), names };
        lease.check()?;
        Ok(lease)
    }

    /// Retires the receipts whose tag another client removed or gave to
    /// another image. It takes the engine's whole list and then its answer
    /// for that very name, both given after the last reservation of it and by
    /// the image store the receipts are from. Any other outcome keeps the
    /// receipt for a later pass.
    pub fn sweep(&self) -> Result<()> {
        let receipts = {
            let mut state = self.state.lock().unwrap();
            if state.tags.is_empty() {
                return Ok(());
            }
            state.doubted = state.tags.keys().filter(|name| !state.pending.contains(name)).cloned().collect();
            state.tags.clone()
        };
        let (200, list) = Response::json(&self.engine, "GET", "/images/json", &Value::Null)? else { return Err(Error::Engine) };
        let live = listed(&list)?;
        let absent: Vec<_> =
            receipts.iter().filter(|(name, id)| !live.contains(&((*name).clone(), id.as_str()))).map(|(name, _)| name).collect();
        if absent.is_empty() {
            return Ok(());
        }
        self.same_store()?;
        let (mut gone, outcome) = self.asked.ask(&absent, |name| Ok(self.inspect(&name.0)?.is_none_or(|v| v["Id"] != receipts[name])));
        if gone.is_empty() {
            return outcome;
        }
        // Again, for the answers since.
        self.same_store()?;
        let mut state = self.state.lock().unwrap();
        gone.retain(|name| state.doubted.contains(*name));
        if !gone.is_empty() {
            for name in gone {
                state.tags.remove(name);
            }
            self.save(&state)?;
        }
        outcome
    }
}

/// Every tag in the engine's image list with the image it names. One row of
/// another shape makes the whole list worthless as proof of an absence.
fn listed(list: &Value) -> Result<BTreeSet<(Tag, &str)>> {
    let mut live = BTreeSet::new();
    for image in list.as_array().ok_or(Error::Engine)? {
        let id = image["Id"].as_str().filter(|id| digest(id)).ok_or(Error::Engine)?;
        match image.get("RepoTags").ok_or(Error::Engine)? {
            Value::Null => (),
            names => {
                for name in names.as_array().ok_or(Error::Engine)? {
                    // No receipt can hold a name that does not parse.
                    if let Ok(name) = Tag::parse(name.as_str().ok_or(Error::Engine)?) {
                        live.insert((name, id));
                    }
                }
            }
        }
    }
    Ok(live)
}

impl Lease {
    fn check(&self) -> Result<()> {
        for name in &self.names {
            if let Some(v) = self.images.inspect(&name.0)?
                && !self.images.state.lock().unwrap().tags.get(name).is_some_and(|id| v["Id"] == *id)
            {
                return deny("foreign image name");
            }
        }
        Ok(())
    }

    pub fn record(&self, id: &str) -> Result<()> {
        if !digest(id) {
            return Err(Error::Engine);
        }
        for name in &self.names {
            let v = self.images.inspect(&name.0)?.ok_or(Error::Engine)?;
            if v["Id"] != id {
                return deny("image changed while building");
            }
        }
        self.save(id)
    }
    fn save(&self, id: &str) -> Result<()> {
        let mut state = self.images.state.lock().unwrap();
        for name in &self.names {
            state.tags.insert(name.clone(), id.into());
        }
        self.images.save(&state)
    }
}

fn digest(id: &str) -> bool {
    id.strip_prefix("sha256:").is_some_and(crate::model::hex_id)
}

fn short_id(s: &str) -> bool {
    (12..64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn named(req: &Request, key: &str) -> Result<Tag> {
    let repo = req.param(key).ok_or(Error::Denied("missing image repository"))?;
    match req.param("tag") {
        Some(tag) if !tag.is_empty() => Tag::parse(&format!("{repo}:{tag}")),
        _ => Tag::parse(repo),
    }
}

pub const INVALID_DIGEST: &str = "invalid image digest";
pub const DIGEST_CONFLICT: &str = "conflicting image digests";
pub const PINNED: &str = "image also pinned by digest";

/// The digest that pins an image, spelled the one way Docker accepts.
fn pin(value: &str) -> Result<&str> {
    if !digest(value) || value.bytes().any(|b| b.is_ascii_uppercase()) {
        return deny(INVALID_DIGEST);
    }
    Ok(value)
}
/// Splits `name[:tag]@digest`. The name part is still to be parsed.
fn pinned(reference: &str) -> Result<(&str, Option<&str>)> {
    match reference.split_once('@') {
        Some((name, digest)) => Ok((name, Some(pin(digest)?))),
        None => Ok((reference, None)),
    }
}
/// The name to pull and the digest that pins it, if any. The Docker CLI and
/// Compose send the bare repository and `tag=sha256:...`. docker-py and
/// dockerode leave a tag in `fromImage` beside that. A raw API client can
/// put the digest in `fromImage`, with or without a tag in either place.
fn pull_source(req: &Request) -> Result<(Tag, Option<&str>)> {
    let image = req.param("fromImage").ok_or(Error::Denied("missing image repository"))?;
    let (name, inside) = pinned(image)?;
    match req.param("tag").filter(|tag| !tag.is_empty()) {
        // Neither character can occur in a tag.
        Some(tag) if tag.contains([':', '@']) => {
            let digest = pin(tag)?;
            if inside.is_some_and(|other| other != digest) {
                return deny(DIGEST_CONFLICT);
            }
            Ok((Tag::parse(name)?, Some(digest)))
        }
        // As the engine's WithTag does, the tag replaces one in the name.
        Some(tag) if inside.is_some() => {
            let repo = Tag::parse(name)?;
            Ok((Tag::parse(&format!("{}:{tag}", repo.0.rsplit_once(':').unwrap().0))?, inside))
        }
        Some(tag) => Ok((Tag::parse(&format!("{name}:{tag}"))?, inside)),
        None => Ok((Tag::parse(name)?, inside)),
    }
}

/// Whether a pull that took no receipt pinned the image by digest. The
/// containerd store lists such references in RepoTags and derives one
/// RepoDigests entry from the image ID for each tag, which pins nothing.
/// The graph store lists them in RepoDigests only, under a manifest
/// digest that is never the ID, and adds one on every registry pull.
fn pinned_by_digest(value: &Value, id: &str) -> Result<bool> {
    for (key, derived) in [("RepoTags", false), ("RepoDigests", true)] {
        let names = match &value[key] {
            Value::Null => continue,
            names => names.as_array().ok_or(Error::Engine)?,
        };
        for name in names {
            let name = name.as_str().ok_or(Error::Engine)?;
            match name.split_once('@') {
                Some((_, hash)) if !(derived && hash == id) => return Ok(true),
                None if derived => return Err(Error::Engine),
                _ => (),
            }
        }
    }
    Ok(false)
}
fn encode(parts: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new()).extend_pairs(parts.iter().copied()).finish()
}

impl Images {
    fn owned(&self, source: &str) -> Result<(String, Value)> {
        // Receipts cover tags only. The engine can also take a removal by
        // digest as one of every tag the repository has on that image.
        if let (name, Some(_)) = pinned(source)? {
            Tag::parse(name)?;
            return Err(Error::Missing);
        }
        let full = if crate::model::hex_id(source) { format!("sha256:{source}") } else { source.into() };
        let name = if digest(&full) || short_id(source) { None } else { Some(Tag::parse(source)?) };
        let key = name.as_ref().map_or(full.as_str(), |tag| tag.0.as_str());
        let value = self.inspect(key)?.ok_or(Error::Missing)?;
        let id = value["Id"].as_str().ok_or(Error::Engine)?.to_owned();
        let state = self.state.lock().unwrap();
        let owned = match name {
            Some(tag) => state.tags.get(&tag) == Some(&id) && !state.pending.contains(&tag),
            None => {
                (full == id || short_id(source) && id.strip_prefix("sha256:").is_some_and(|s| s.starts_with(source)))
                    && value["RepoTags"].as_array().is_some_and(|tags| {
                        tags.iter()
                            .filter_map(|s| Tag::parse(s.as_str()?).ok())
                            .any(|tag| state.tags.get(&tag) == Some(&id) && !state.pending.contains(&tag))
                    })
            }
        };
        if !owned {
            return Err(Error::Missing);
        }
        Ok((id, value))
    }

    pub fn tag(self: &Arc<Self>, req: &Request, source: &str) -> Result<(u16, Value)> {
        req.check(&["repo", "tag"], false, false)?;
        let name = named(req, "repo")?;
        let (id, _) = self.owned(source)?;
        let lease = self.reserve(BTreeSet::from([name.clone()]))?;
        let (repo, tag) = name.0.rsplit_once(':').unwrap();
        let query = encode(&[("repo", repo), ("tag", tag)]);
        let result = Response::json(&self.engine, "POST", &format!("/images/{id}/tag?{query}"), &Value::Null)?;
        if result.0 == 201 {
            lease.record(&id)?;
        }
        Ok(result)
    }

    pub fn remove(self: &Arc<Self>, req: &Request, source: &str) -> Result<(u16, Value)> {
        req.check(&["force", "noprune"], false, false)?;
        if !matches!(req.param("force"), None | Some("false" | "0")) {
            return deny("force removal refused");
        }
        let (id, value) = self.owned(source)?;
        // Both stores remove a repository's digest references with its
        // last tag or with the image. No receipt covers them.
        if pinned_by_digest(&value, &id)? {
            return deny(PINNED);
        }
        // Docker can remove every alias on deletion by digest. Require
        // every tag to be ours, never force and disable parent pruning.
        let (key, names) = if digest(source) || crate::model::hex_id(source) || short_id(source) {
            let mut names = BTreeSet::new();
            for name in value["RepoTags"].as_array().ok_or(Error::Missing)? {
                names.insert(Tag::parse(name.as_str().ok_or(Error::Engine)?)?);
            }
            if names.is_empty() {
                return Err(Error::Missing);
            }
            // A digest-only reference may exist even without a RepoTag.
            // Never remove an alias from a repository we cannot account for.
            if !value["RepoDigests"].is_null() {
                for reference in value["RepoDigests"].as_array().ok_or(Error::Engine)? {
                    let (repo, hash) = reference.as_str().and_then(|s| s.split_once('@')).ok_or(Error::Engine)?;
                    let normalized = Tag::parse(repo)?;
                    if !digest(hash)
                        || !names.iter().any(|name| name.0.rsplit_once(':').unwrap().0 == normalized.0.rsplit_once(':').unwrap().0)
                    {
                        return deny("unowned image digest");
                    }
                }
            }
            (id.clone(), names)
        } else {
            let tag = Tag::parse(source)?;
            (tag.0.clone(), BTreeSet::from([tag]))
        };
        let lease = self.reserve(names)?;
        if lease.names.iter().any(|name| self.state.lock().unwrap().tags.get(name) != Some(&id)) {
            return Err(Error::Missing);
        }
        let result = Response::json(&self.engine, "DELETE", &format!("/images/{key}?noprune=1"), &Value::Null)?;
        if result.0 == 200 {
            let mut state = self.state.lock().unwrap();
            for name in &lease.names {
                state.tags.remove(name);
            }
            self.save(&state)?;
        }
        Ok(result)
    }

    fn observe(&self, event: &Value, control: &Control) {
        if event["Type"] != "image" {
            return;
        }
        let Some(action @ ("tag" | "untag")) = event["Action"].as_str() else { return };
        let Some(name) = event["Actor"]["Attributes"]["name"].as_str().and_then(|s| Tag::parse(s).ok()) else { return };
        let state = self.state.lock().unwrap();
        if !state.pending.contains(&name)
            && let Some(id) = state.tags.get(&name)
            && let Some(actor) = event["Actor"]["ID"].as_str()
            && actor != id
            && Some(actor) != id.strip_prefix("sha256:")
        {
            control.notice(format!("Engine {action} event for {} (caller unknown)", name.0))
        }
    }

    pub fn watch(&self, control: &Control) -> Result<()> {
        let q = encode(&[("filters", r#"{"type":["image"],"event":["tag","untag"]}"#)]);
        Response::open(&self.engine, "GET", &format!("/events?{q}"), &[], false)?.records(|event, _| {
            self.observe(event, control);
            Ok(())
        })
    }

    pub fn container_image(&self, source: &str) -> Result<(String, Value)> {
        if source.is_empty()
            || source.split('/').any(|p| matches!(p, "" | "." | ".."))
            || !source.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:@/".contains(&b))
        {
            return deny("invalid image reference");
        }
        let v = self.inspect(source)?.ok_or(Error::Missing)?;
        let config = v.get("Config").ok_or(Error::Engine)?;
        if !config.is_null()
            && let Some(labels) = config.as_object().ok_or(Error::Engine)?.get("Labels").filter(|v| !v.is_null())
            && labels.as_object().ok_or(Error::Engine)?.keys().any(|k| k.to_ascii_lowercase().starts_with("io.github.nrubinmosin.luna"))
        {
            return deny("reserved image label");
        }
        Ok((v["Id"].as_str().ok_or(Error::Engine)?.into(), config["ExposedPorts"].clone()))
    }

    fn native(&self, req: &Request) -> Result<()> {
        if let Some(platform) = req.param("platform").filter(|s| !s.is_empty()) {
            let (status, v) = Response::json(&self.engine, "GET", "/version", &Value::Null)?;
            if status != 200 {
                return Err(Error::Engine);
            }
            let os = v["Os"].as_str().ok_or(Error::Engine)?;
            let arch = v["Arch"].as_str().ok_or(Error::Engine)?;
            let native = format!("{os}/{arch}");
            if platform.eq_ignore_ascii_case(&native) {
                return Ok(());
            }
            let accepted = match arch {
                "arm64" => platform.eq_ignore_ascii_case(&format!("{native}/v8")),
                "arm" if platform.eq_ignore_ascii_case(&format!("{native}/v7")) => {
                    // /version omits the 32-bit ARM variant.
                    let (status, info) = Response::json(&self.engine, "GET", "/info", &Value::Null)?;
                    status == 200 && matches!(info["Architecture"].as_str(), Some("armv7l" | "armv7"))
                }
                _ => false,
            };
            if !accepted {
                return deny("non-native image platform");
            }
        }
        Ok(())
    }

    pub fn begin(self: &Arc<Self>, req: &Request, config: &Config) -> Result<(Response, Operation)> {
        let mut names = BTreeSet::new();
        let mut params = Vec::new();
        let kind = match req.path.as_str() {
            "/build" => {
                self.native(req)?;
                let (tags, query) = classic(req, &config.default_network)?;
                names = tags;
                params = query;

                Kind::Build
            }
            "/images/load" => {
                req.check(&["quiet"], true, false)?;
                let targets = crate::archive::inspect(&req.body)?;
                names = targets.keys().cloned().collect();

                if !matches!(req.param("quiet"), None | Some("true" | "false" | "1" | "0")) {
                    return deny("unsupported load option");
                }
                params = req.query.clone();
                Kind::Load(targets)
            }
            "/images/create" if req.param("fromImage").is_some() => {
                req.check(&["fromImage", "tag", "platform"], false, false)?;
                self.native(req)?;
                let (name, digest) = pull_source(req)?;
                let (repo, tag) = name.0.rsplit_once(':').unwrap();
                // Never let an omitted tag become an all-tags pull. A digest
                // goes without the tag beside it, so the engine writes only
                // `repo@digest`.
                params.push(("fromImage".into(), repo.into()));
                params.push(("tag".into(), digest.unwrap_or(tag).into()));
                if let Some(platform) = req.param("platform").filter(|s| !s.is_empty()) {
                    params.push(("platform".into(), platform.to_ascii_lowercase()));
                }
                // No tag is written, so there is none to reserve or record.
                if digest.is_none() {
                    names.insert(name);
                }
                Kind::Pull
            }
            "/images/create" if req.param("fromSrc") == Some("-") => {
                req.check(&["fromSrc", "repo", "tag", "platform", "message"], true, false)?;
                if req.param("repo").is_some_and(|s| !s.is_empty()) {
                    let name = named(req, "repo")?;
                    let (repo, tag) = name.0.rsplit_once(':').unwrap();
                    params.push(("repo".into(), repo.into()));
                    params.push(("tag".into(), tag.into()));
                    names.insert(name);
                } else if req.param("tag").is_some() {
                    return deny("missing repository");
                }
                params.extend(req.query.iter().filter(|(k, _)| matches!(k.as_str(), "fromSrc" | "message" | "platform")).cloned());

                Kind::Import
            }
            _ => return deny("unsupported image operation"),
        };
        let lease = self.reserve(names)?;
        if !matches!(kind, Kind::Pull) {
            if req.body.is_empty() {
                return deny("missing archive");
            }
            lease.check()?;
        }
        let query = form_urlencoded::Serializer::new(String::new()).extend_pairs(params).finish();
        let response = Response::open(&self.engine, "POST", &format!("{}?{query}", req.path), &req.body, false)?;
        Ok((response, Operation { kind, lease }))
    }
}

type Query = Vec<(String, String)>;
fn classic(req: &Request, network: &str) -> Result<(BTreeSet<Tag>, Query)> {
    req.check(
        &[
            "version",
            "t",
            "networkmode",
            "isolation",
            "q",
            "nocache",
            "rm",
            "forcerm",
            "pull",
            "dockerfile",
            "buildargs",
            "labels",
            "target",
            "platform",
        ],
        true,
        false,
    )?;
    if req.body.is_empty() {
        return deny("missing build context");
    }
    let mut names = BTreeSet::new();
    let mut query = vec![("version".into(), "1".into()), ("rm".into(), "1".into()), ("forcerm".into(), "1".into())];
    let mut mode = network;
    for (key, value) in &req.query {
        let value = match (key.as_str(), value.as_str()) {
            ("t", name) => {
                let tag = Tag::parse(name)?;
                names.insert(tag.clone());
                tag.0
            }
            ("version", "1") | ("isolation" | "networkmode", "default" | "") | ("networkmode", "bridge") => continue,
            ("networkmode", "none") => {
                mode = "none";
                continue;
            }
            ("buildargs", s) => serde_json::to_string(&crate::strict::<BTreeMap<String, Option<String>>>(s.as_bytes())?)?,
            ("labels", s) => {
                let labels = crate::strict::<BTreeMap<String, String>>(s.as_bytes())?;
                if labels.keys().any(|k| k.to_ascii_lowercase().starts_with("io.github.nrubinmosin.luna")) {
                    return deny("reserved Luna label");
                }
                serde_json::to_string(&labels)?
            }
            ("platform", "") => continue,
            ("platform", s) => s.to_ascii_lowercase(),
            ("rm" | "forcerm", "0" | "1" | "false" | "true") => continue,
            ("nocache" | "q", "0" | "1" | "false" | "true") | ("pull", "0" | "false") | ("target", _) => value.clone(),
            ("dockerfile", file) if !file.contains('\\') && !file.split('/').any(|p| matches!(p, "" | ".." | ".")) => value.clone(),
            _ => return deny("unsupported classic build option"),
        };
        query.push((key.clone(), value))
    }
    query.push(("networkmode".into(), mode.into()));
    Ok((names, query))
}

enum Kind {
    Build,
    Load(crate::archive::Targets),
    Import,
    Pull,
}
pub struct Operation {
    kind: Kind,
    lease: Lease,
}
impl Operation {
    pub fn stream(self, response: Response, client: &mut std::os::unix::net::UnixStream) {
        let mut id = None;
        let mut failed = false;
        let mut progress = false;
        let result = response.events(client, |event| {
            progress |= event["status"].as_str().and_then(|s| s.strip_prefix("Digest: ")).is_some_and(digest);
            failed |= event.get("error").is_some() || event.get("errorDetail").is_some();
            let candidate = match self.kind {
                Kind::Build => event["aux"]["ID"].as_str(),
                Kind::Import => event["status"].as_str(),
                Kind::Pull => None,
                Kind::Load(_) => None,
            };
            if let Some(s) = candidate.filter(|s| digest(s)) {
                id = Some(s.to_owned())
            }
            true
        });
        if result.is_err() || failed || self.lease.names.is_empty() {
            return;
        }
        if let Kind::Load(targets) = &self.kind {
            // The classic store resolves Config. The containerd store
            // can resolve the descriptor instead. Either can leave an
            // alternative annotation unused. A load never grants ownership.
            for (tag, expected) in targets {
                let allowed = match self.lease.images.inspect(&tag.0) {
                    Ok(None) => true,
                    Ok(Some(v)) => v["Id"].as_str().is_some_and(|id| {
                        expected.contains(id) || self.lease.images.state.lock().unwrap().tags.get(tag).is_some_and(|owned| owned == id)
                    }),
                    Err(_) => false,
                };
                if !allowed {
                    use std::io::Write;
                    let message = "Luna: load destination changed to an unexpected image. Check local tags and load under a free name.";
                    let _ = writeln!(client, "{}", serde_json::json!({"error":message,"errorDetail":{"message":message}}));
                    break;
                }
            }
        } else if matches!(self.kind, Kind::Pull) && progress {
            // The pull progress digest identifies the manifest. On the
            // classic store the engine ID is the digest of the config.
            if let Some(tag) = self.lease.names.first()
                && let Ok(Some(v)) = self.lease.images.inspect(&tag.0)
                && let Some(resolved) = v["Id"].as_str()
            {
                let _ = self.lease.save(resolved);
            }
        } else if matches!(self.kind, Kind::Import) {
            if id.as_ref().is_none_or(|value| self.lease.record(value).is_err()) {
                use std::io::Write;
                let message = "Luna: import destination could not be verified. Check local tags and import under a free name.";
                let _ = writeln!(client, "{}", serde_json::json!({"error":message,"errorDetail":{"message":message}}));
            }
        } else if let Some(id) = id {
            let _ = self.lease.record(&id);
        }
    }
}

#[test]
fn receipt_limit_counts_outstanding_reservations() {
    let root = tempfile::tempdir().unwrap();
    let images = Images::new(root.path().join("engine"), root.path().into(), "guest").unwrap();
    {
        let mut state = images.state.lock().unwrap();
        for i in 1..MAX_RECEIPTS {
            state.tags.insert(Tag::parse(&format!("image{i}")).unwrap(), format!("sha256:{i:064x}"));
        }
        state.pending.insert(Tag::parse("pending").unwrap());
    }
    let more = BTreeSet::from([Tag::parse("new").unwrap()]);
    assert!(matches!(images.reserve(more), Err(Error::Denied("image receipt limit reached"))));
}
