use super::{proxy::Proxy, wire};
use serde::Deserialize;
use serde::de::{self, DeserializeOwned, Visitor};
use std::collections::HashSet;
use std::fs::{self, Permissions};
use std::io::{self, BufReader};
use std::os::unix::{
    fs::{FileTypeExt, PermissionsExt, chown},
    net::{UnixListener, UnixStream},
};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug)]
pub enum Error {
    Denied(&'static str),
    Refusal(String),
    Missing,
    Engine,
    Io(io::Error),
}
pub type Result<T> = std::result::Result<T, Error>;
pub fn deny<T>(reason: &'static str) -> Result<T> {
    Err(Error::Denied(reason))
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::Denied("invalid JSON or unsupported fields")
    }
}

// Serde checks duplicate struct fields. Check map keys as well, including
// escaped keys, before any map can overwrite a previous value.
struct Unique;
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(Unique)
    }
}
impl<'de> Visitor<'de> for Unique {
    type Value = Unique;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON without duplicate keys")
    }
    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self, A::Error> {
        let mut keys = HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key) {
                return Err(de::Error::custom("duplicate key"));
            }
            map.next_value::<Unique>()?;
        }
        Ok(self)
    }
    fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self, A::Error> {
        while seq.next_element::<Unique>()?.is_some() {}
        Ok(self)
    }
    fn visit_bool<E>(self, _: bool) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_str<E>(self, _: &str) -> std::result::Result<Self, E> {
        Ok(self)
    }
    fn visit_unit<E>(self) -> std::result::Result<Self, E> {
        Ok(self)
    }
}
pub fn strict<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
        return deny("expected JSON object");
    }
    unique_json(bytes)
}
pub fn unique_json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice::<Unique>(bytes)?;
    Ok(serde_json::from_slice(bytes)?)
}

fn listen(path: &Path, group: Option<u32>) -> io::Result<UnixListener> {
    if let Ok(meta) = path.symlink_metadata() {
        if !meta.file_type().is_socket() {
            return Err(io::Error::other("unexpected socket path"));
        }
        fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    if let Some(gid) = group {
        chown(path, None, Some(gid))?
    }
    fs::set_permissions(path, Permissions::from_mode(if group.is_some() { 0o660 } else { 0o600 }))?;
    Ok(listener)
}

fn accept(listener: UnixListener, proxy: Arc<Proxy>, private: bool) {
    let slots = Arc::new(());
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if Arc::strong_count(&slots) > if private { 4 } else { 64 } {
            continue;
        }
        let slot = slots.clone();
        let proxy = proxy.clone();
        let timeout = Some(Duration::from_secs(30));
        if stream.set_read_timeout(timeout).is_err() || stream.set_write_timeout(timeout).is_err() {
            continue;
        }
        if std::thread::Builder::new()
            .spawn(move || {
                let _slot = slot;
                if private {
                    let _ = proxy.control.serve_with_receipts(stream, proxy.config.control_uid, |ids| proxy.missing_bind_receipts(ids));
                } else {
                    exchange(stream, &proxy);
                }
            })
            .is_err()
        {
            std::thread::sleep(Duration::from_millis(100))
        }
    }
}

pub fn exchange(stream: UnixStream, proxy: &Proxy) {
    let mut client = BufReader::new(stream);
    let request = wire::Request::read(&mut client);
    if let Ok(req) = &request
        && matches!(req.path.as_str(), "/grpc" | "/session")
    {
        match wire::Response::h2c(&proxy.engine, req, &proxy.images.prefix, &proxy.config.environment) {
            Ok(response) if req.path == "/session" => {
                let _ = response.relay(client);
            }
            Ok(response) => match response.into_h2(client.get_mut()) {
                Ok(upstream) => {
                    let _ = crate::grpc::run(client, upstream, proxy.images.clone());
                }
                Err(_) => {
                    let _ = wire::error_response(client.get_mut(), 502);
                }
            },
            Err(_) => {
                let _ = wire::error_response(client.get_mut(), 403);
            }
        }
        return;
    }
    match request.and_then(|req| proxy.dispatch(&mut client, req)) {
        Ok(Some(response)) => {
            let _ = response.relay(client);
        }
        Ok(None) => (),
        Err(e) => {
            let (code, message) = match e {
                Error::Refusal(detail) => {
                    let _ = wire::message(client.get_mut(), 403, &detail);
                    return;
                }
                Error::Missing => (404, "resource not found"),
                Error::Denied(reason) => (403, reason),
                Error::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof => return,
                _ => (502, "engine request failed"),
            };
            let _ = wire::message(client.get_mut(), code, message);
        }
    }
}

pub fn run() -> io::Result<()> {
    // Work directories must remain writable by the shared group. Set
    // this before starting threads, including the control listener.
    // SAFETY: umask takes only permission bits and no pointers.
    unsafe { libc::umask(0o007) };
    let config = strict(&fs::read("/private/config.json")?).map_err(|_| io::Error::other("invalid proxy config"))?;
    let proxy = Arc::new(Proxy::new(config, "/var/run/docker.sock".into(), "/private".into(), "/work".into())?);
    let private = fs::File::open("/control")?;
    if rustix::fs::fstatfs(&private)?.f_type != libc::TMPFS_MAGIC || private.metadata()?.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::other("control directory must be private tmpfs"));
    }
    let control = listen(Path::new("/control/control.sock"), None)?;
    let socket = listen(Path::new("/shared/docker.sock"), Some(proxy.config.gid))?;
    proxy.reconcile().map_err(|_| io::Error::other("receipt reconciliation failed"))?;
    let events = proxy.clone();
    std::thread::Builder::new().spawn(move || {
        loop {
            let _ = events.images.watch(&events.control);
            std::thread::sleep(Duration::from_secs(5));
        }
    })?;
    let worker = proxy.clone();
    std::thread::Builder::new().spawn(move || accept(control, worker, true))?;
    let worker = proxy.clone();
    std::thread::Builder::new().spawn(move || {
        let _ = worker.images.learn_store();
        for minute in 0..=u64::MAX {
            std::thread::sleep(Duration::from_secs(60));
            let _ = worker.reconcile();
            worker.release_expired_binds();
            worker.sweep(minute);
        }
    })?;
    accept(socket, proxy, false);
    Ok(())
}
