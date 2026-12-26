//! One exchange per downstream and upstream connection. Only the two
//! authenticated raw-stream routes can take the buffered bytes after a 101.
use super::{Error, Result, deny};
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 65536;
const MAX_BODY: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);
pub const VERSION: &str = "1.45";
pub type Reader = BufReader<UnixStream>;

// A quiet events/logs connection may never produce the next byte. Stop
// the corresponding upstream read on a full close without treating an
// attach client's write half-close as withdrawal of interest in stdout.
fn watch_disconnect<T>(client: &UnixStream, upstream: &UnixStream, run: impl FnOnce() -> T) -> T {
    std::thread::scope(|scope| {
        let (done, stop) = std::sync::mpsc::channel::<()>();
        let _watcher = std::thread::Builder::new().spawn_scoped(scope, move || {
            let mut fd = libc::pollfd { fd: client.as_raw_fd(), events: 0, revents: 0 };
            while matches!(stop.recv_timeout(Duration::from_millis(250)), Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
                // SAFETY: fd describes the live socket borrowed for this scope.
                if unsafe { libc::poll(&mut fd, 1, 0) } > 0 {
                    let _ = upstream.shutdown(Shutdown::Both);
                    break;
                }
            }
        });
        let result = run();
        drop(done);
        result
    })
}

const MAX_ARCHIVE: usize = 64 * 1024 * 1024;
static UPLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
pub struct Request {
    pub _upload: Option<tokio::sync::SemaphorePermit<'static>>,
    pub method: String,
    pub short_wait: bool,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub upgrade: bool,
    pub session: Vec<(String, String)>,
}

// Recompute the remaining budget for every socket read so a trickle
// cannot renew the timeout indefinitely.
struct Deadline<'a> {
    input: &'a mut Reader,
    end: Instant,
}
impl Deadline<'_> {
    fn arm(&self) -> io::Result<()> {
        let remaining = self.end.checked_duration_since(Instant::now()).filter(|v| !v.is_zero()).ok_or(io::ErrorKind::TimedOut)?;
        self.input.get_ref().set_read_timeout(Some(remaining))
    }
}
impl Read for Deadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.arm()?;
        self.input.read(buf)
    }
}
impl BufRead for Deadline<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.arm()?;
        self.input.fill_buf()
    }
    fn consume(&mut self, n: usize) {
        self.input.consume(n)
    }
}

pub const MAX_STOP: u32 = 600;
fn budget(target: &str) -> Duration {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let long = Duration::from_secs(300);
    match path.rsplit('/').next().unwrap_or_default() {
        "create" | "start" | "wait" | "build" | "load" => long,
        "stop" | "restart" | "kill" => {
            let t = form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "t").and_then(|(_, v)| v.parse::<u32>().ok());
            t.map_or(long, |seconds| Duration::from_secs(u64::from(seconds.min(MAX_STOP))) + TIMEOUT)
        }
        _ => TIMEOUT,
    }
}

fn head(input: &mut Deadline<'_>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    loop {
        let n = input.take((MAX_HEAD - bytes.len()) as u64).read_until(b'\n', &mut bytes)?;
        if n < 2 || !bytes.ends_with(b"\r\n") {
            return deny("invalid HTTP header");
        }
        if n == 2 {
            return Ok(bytes);
        }
    }
}

fn length(value: &str) -> Result<usize> {
    if !value.bytes().all(|c| c.is_ascii_digit()) {
        return deny("invalid length");
    }
    value.parse().map_err(|_| Error::Denied("invalid length"))
}

// Decode tar uploads only. Reject chunk extensions and trailers. The
// engine receives one explicit length and no client framing headers.
fn archive(input: &mut Deadline<'_>) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    for _ in 0..65536 {
        let mut line = Vec::new();
        input.by_ref().take(20).read_until(b'\n', &mut line)?;
        let Some(n) = line
            .strip_suffix(b"\r\n")
            .filter(|s| s.iter().all(u8::is_ascii_hexdigit))
            .and_then(|s| usize::from_str_radix(std::str::from_utf8(s).ok()?, 16).ok())
        else {
            return deny("invalid chunk size");
        };
        let start = body.len();
        if n > MAX_ARCHIVE - start {
            return deny("archive too large");
        }
        body.resize(start + n, 0);
        input.read_exact(&mut body[start..])?;
        let mut end = [0; 2];
        input.read_exact(&mut end)?;
        if end != *b"\r\n" {
            return deny("unsupported chunk ending");
        }
        if n == 0 {
            return Ok(body);
        }
    }
    deny("too many chunks")
}

impl Request {
    pub fn read(input: &mut Reader) -> Result<Self> {
        let mut request = Deadline { input, end: Instant::now() + TIMEOUT };
        let bytes = head(&mut request)?;
        let mut headers = [httparse::EMPTY_HEADER; 128];
        let mut msg = httparse::Request::new(&mut headers);
        if !matches!(msg.parse(&bytes),Ok(httparse::Status::Complete(n)) if n==bytes.len()) || msg.version != Some(1) {
            return deny("invalid HTTP request");
        }
        let method = msg.method.ok_or(Error::Denied("method required"))?;
        let target = msg.path.ok_or(Error::Denied("path required"))?;
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let path = match path.strip_prefix("/v1.45") {
            Some(rest) if rest.starts_with('/') => rest,
            None if matches!(path, "/_ping" | "/version" | "/grpc" | "/session") => path,
            _ => return deny("only API v1.45 is supported"),
        };
        if path.contains(['%', '#', '\\']) || path.contains("//") || path.split('/').any(|p| matches!(p, "." | "..")) {
            return deny("invalid path");
        }
        let mut seen = std::collections::HashSet::new();
        let upload = method == "POST" && matches!(path, "/build" | "/images/load" | "/images/create");
        let mut chunked = false;
        let mut size = 0;
        let mut connection = false;
        let mut upgrade = false;
        let h2c = matches!(path, "/grpc" | "/session");
        let mut session = Vec::new();
        let mut short_wait = false;
        for h in msg.headers.iter() {
            let key = h.name.to_ascii_lowercase();
            let value = std::str::from_utf8(h.value).map_err(|_| Error::Denied("invalid header"))?;
            match key.as_str() {
                "transfer-encoding" if upload && !chunked && value.eq_ignore_ascii_case("chunked") => chunked = true,
                "transfer-encoding" | "trailer" | "expect" => return deny("unsupported request framing"),
                "host" | "content-length" | "connection" | "upgrade" | "content-encoding" if !seen.insert(key.clone()) => {
                    return deny("repeated header");
                }
                "content-length" => size = length(value)?,
                "user-agent" => {
                    let agent = value.to_ascii_lowercase();
                    short_wait |= ["docker-sdk-python", "docker-py", "testcontainers", "docker-java", "tc-java", "tc-go"]
                        .iter()
                        .any(|name| agent.contains(name));
                }
                "connection" if value.eq_ignore_ascii_case("upgrade") => connection = true,
                "connection" if !value.eq_ignore_ascii_case("close") && !value.eq_ignore_ascii_case("keep-alive") => {
                    return deny("invalid connection");
                }
                "upgrade" if value.eq_ignore_ascii_case(if h2c { "h2c" } else { "tcp" }) => upgrade = true,
                "x-docker-expose-session-uuid"
                | "x-docker-expose-session-name"
                | "x-docker-expose-session-sharedkey"
                | "x-docker-expose-session-sharedkey-encoded"
                | "x-docker-expose-session-grpc-method"
                    if path == "/session" =>
                {
                    if key != "x-docker-expose-session-grpc-method" && !seen.insert(key.clone()) {
                        return deny("duplicate session header");
                    }
                    session.push((key, value.into()));
                }
                "upgrade" | "content-encoding" => return deny("unsupported encoding or upgrade"),
                _ => (),
            }
        }
        if (h2c && (!upgrade || method != "POST" || size != 0 || !query.is_empty()))
            || connection != upgrade
            || !seen.contains("host")
            || (chunked && seen.contains("content-length"))
            || size > if upload { MAX_ARCHIVE } else { MAX_BODY }
        {
            return deny("invalid headers or oversized request");
        }
        let _upload = if upload && (chunked || size > MAX_BODY) {
            Some(UPLOADS.try_acquire().map_err(|_| Error::Denied("too many uploads"))?)
        } else {
            None
        };
        let mut body = if chunked {
            archive(&mut request)?
        } else {
            let mut body = vec![0; size];
            request.read_exact(&mut body)?;
            body
        };
        if path == "/images/load" && !body.is_empty() {
            // What is checked and sent from here on is Luna's own copy.
            body = crate::archive::rebuild(&body)?;
        }
        request.input.get_ref().set_read_timeout(Some(TIMEOUT))?;
        let mut keys = std::collections::HashSet::new();
        let query = form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .map(|(key, value)| {
                if (!(path == "/build" && key == "t") && !keys.insert(key.clone())) || value.contains('\0') {
                    return deny("invalid query");
                }
                Ok((key, value))
            })
            .collect::<Result<_>>()?;
        Ok(Self { short_wait, method: method.into(), path: path.into(), query, body, upgrade, session, _upload })
    }
    pub fn check(&self, keys: &[&str], body: bool, upgrade: bool) -> Result<()> {
        if self.query.iter().any(|(key, _)| !keys.contains(&key.as_str())) || (!body && !self.body.is_empty()) || self.upgrade && !upgrade {
            return deny("unsupported parameter, body or upgrade");
        }
        Ok(())
    }
    pub fn param(&self, key: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    pub fn target(&self, path: &str) -> String {
        let query = form_urlencoded::Serializer::new(String::new()).extend_pairs(&self.query).finish();
        if query.is_empty() { path.into() } else { format!("{path}?{query}") }
    }
}

pub fn reply(client: &mut UnixStream, status: u16, body: &[u8]) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Engine response",
    };
    write!(
        client,
        "HTTP/1.1 {status} {reason}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )?;
    client.write_all(body)
}
pub fn error_response(client: &mut UnixStream, status: u16) -> io::Result<()> {
    message(
        client,
        status,
        match status {
            404 => "resource not found",
            409 => "resource conflict",
            _ => "engine request failed",
        },
    )
}

pub fn message(client: &mut UnixStream, status: u16, message: &str) -> io::Result<()> {
    let text = if message.starts_with("Luna:") { message.to_owned() } else { explain(message) };
    reply(client, status, json!({"message":text}).to_string().as_bytes())
}

pub struct Response {
    input: Reader,
    end: Instant,
    status: u16,
    raw: Vec<u8>,
    chunked: bool,
    size: Option<usize>,
}
impl Response {
    pub fn open(engine: &Path, method: &str, target: &str, body: &[u8], upgrade: bool) -> Result<Self> {
        let mut stream = UnixStream::connect(engine)?;
        let end = Instant::now() + budget(target);
        stream.set_write_timeout(Some(TIMEOUT))?;
        let media = if matches!(target.split('?').next(), Some("/build" | "/images/create" | "/images/load")) {
            "application/x-tar"
        } else {
            "application/json"
        };
        let connection = if upgrade { "Upgrade\r\nUpgrade: tcp" } else { "close" };
        write!(
            stream,
            "{method} /v{VERSION}{target} HTTP/1.1\r\nHost: docker\r\nConnection: {connection}\r\nContent-Type: {media}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )?;
        stream.write_all(body)?;
        Self::read(stream, end, upgrade)
    }
    pub fn h2c(engine: &Path, request: &Request, prefix: &str, environment: &str) -> Result<Self> {
        let mut stream = UnixStream::connect(engine)?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        write!(stream, "POST {} HTTP/1.1\r\nHost: docker\r\nConnection: Upgrade\r\nUpgrade: h2c\r\nContent-Length: 0\r\n", request.path)?;
        let mut uuid = false;
        let mut shared = "";
        let mut encoded = "";
        for (k, v) in &request.session {
            if k == "x-docker-expose-session-uuid" {
                uuid = true;
                write!(stream, "{k}: {}\r\n", crate::solve::scoped(prefix, v)?)?;
            } else if k == "x-docker-expose-session-sharedkey" {
                shared = v;
            } else if k == "x-docker-expose-session-sharedkey-encoded" {
                encoded = v;
            } else {
                write!(stream, "{k}: {v}\r\n")?;
            }
        }
        if request.path == "/session" {
            if !uuid {
                return deny("missing session id");
            }
            // Hash the wire representation, including its encoding flag.
            // Send a plain ASCII key even for an encoded client value.
            use sha2::{Digest, Sha256};
            let key = Sha256::digest(format!("{encoded}\0{shared}"));
            write!(stream, "x-docker-expose-session-sharedkey: {environment}:{key:x}\r\n")?;
        }
        stream.write_all(b"\r\n")?;
        Self::read(stream, Instant::now() + TIMEOUT, true)
    }
    pub fn into_h2(self, client: &mut UnixStream) -> Result<Reader> {
        if self.status != 101 {
            return Err(Error::Engine);
        }
        client.write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: h2c\r\n\r\n")?;
        Ok(self.input)
    }
    fn read(stream: UnixStream, end: Instant, upgrade: bool) -> Result<Self> {
        let mut input = BufReader::new(stream);
        let raw = match head(&mut Deadline { input: &mut input, end }) {
            // The engine hung up instead of answering, which is no bad answer.
            Err(Error::Denied(_)) if (Deadline { input: &mut input, end }).fill_buf()?.is_empty() => {
                return Err(io::Error::from(io::ErrorKind::ConnectionAborted).into());
            }
            raw => raw?,
        };
        let mut headers = [httparse::EMPTY_HEADER; 128];
        let mut msg = httparse::Response::new(&mut headers);
        if !matches!(msg.parse(&raw), Ok(httparse::Status::Complete(_))) {
            return Err(Error::Engine);
        }
        let status = msg.code.ok_or(Error::Engine)?;
        if status == 101 && !upgrade {
            return Err(Error::Engine);
        }
        let mut chunked = false;
        let mut size = None;
        for h in msg.headers.iter() {
            if h.name.eq_ignore_ascii_case("transfer-encoding") {
                chunked = h.value.eq_ignore_ascii_case(b"chunked")
            }
            if h.name.eq_ignore_ascii_case("content-length") {
                size = Some(length(std::str::from_utf8(h.value).map_err(|_| Error::Engine)?)?)
            }
        }
        Ok(Self { input, end, status, raw, chunked, size })
    }

    pub fn json(engine: &Path, method: &str, target: &str, body: &Value) -> Result<(u16, Value)> {
        let data = if body.is_null() { Vec::new() } else { serde_json::to_vec(body)? };
        let mut response = Self::open(engine, method, target, &data, false)?;
        if response.status >= 400 {
            return Ok((response.status, Value::Null));
        }
        let mut input = Deadline { input: &mut response.input, end: response.end };
        let mut out = Vec::new();
        const MAX: usize = 32 * 1024 * 1024;
        if response.chunked {
            loop {
                let mut line = String::new();
                input.by_ref().take(32).read_line(&mut line)?;
                let n = usize::from_str_radix(line.trim(), 16).map_err(|_| Error::Engine)?;
                if n == 0 {
                    break;
                }
                if n > MAX - out.len() {
                    return Err(Error::Engine);
                }
                let len = out.len();
                out.resize(len + n, 0);
                input.read_exact(&mut out[len..])?;
                let mut crlf = [0; 2];
                input.read_exact(&mut crlf)?;
                if crlf != *b"\r\n" {
                    return Err(Error::Engine);
                }
            }
        } else {
            input.take(MAX as u64 + 1).read_to_end(&mut out)?;
            if out.len() > MAX || response.size.is_some_and(|n| n != out.len()) {
                return Err(Error::Engine);
            }
        }
        Ok((response.status, if out.is_empty() { Value::Null } else { serde_json::from_slice(&out)? }))
    }

    pub fn relay(self, client: Reader) -> io::Result<()> {
        watch_disconnect(&client.get_ref().try_clone()?, &self.input.get_ref().try_clone()?, || self.pipe(client))
    }

    fn pipe(mut self, mut client: Reader) -> io::Result<()> {
        if self.status >= 400 {
            return error_response(client.get_mut(), self.status);
        }
        client.get_mut().write_all(&self.raw)?;
        self.input.get_ref().set_read_timeout(None)?;
        if self.status != 101 {
            io::copy(&mut self.input, client.get_mut())?;
            return Ok(());
        }
        let mut to_engine = self.input.get_ref().try_clone()?;
        let mut to_client = client.get_ref().try_clone()?;
        client.get_ref().set_read_timeout(None)?;
        std::thread::scope(|s| {
            std::thread::Builder::new().spawn_scoped(s, move || {
                let _ = io::copy(&mut client, &mut to_engine);
                let _ = to_engine.shutdown(Shutdown::Write);
            })?;
            let result = io::copy(&mut self.input, &mut to_client);
            let _ = to_client.shutdown(Shutdown::Write);
            result.map(|_| ())
        })
    }
}

// Events are newline-delimited JSON. HTTP chunk boundaries need not
// coincide with records. Reframe the filtered stream by connection close.
impl Response {
    pub fn events(self, client: &mut UnixStream, keep: impl FnMut(&Value) -> bool) -> Result<()> {
        watch_disconnect(&client.try_clone()?, &self.input.get_ref().try_clone()?, || self.filter_events(client, keep))
    }

    fn filter_events(self, client: &mut UnixStream, mut keep: impl FnMut(&Value) -> bool) -> Result<()> {
        if self.status != 200 {
            error_response(client, self.status)?;
            return Ok(());
        }
        client.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n")?;
        self.records(|event, line| {
            if keep(event) {
                client.write_all(line)?
            }
            Ok(())
        })
    }

    pub fn records(mut self, mut visit: impl FnMut(&Value, &[u8]) -> Result<()>) -> Result<()> {
        if self.status != 200 {
            return Err(Error::Engine);
        }
        self.input.get_ref().set_read_timeout(None)?;
        let mut line = Vec::new();
        let mut remaining = self.size;
        loop {
            let mut chunk = if self.chunked {
                let mut header = String::new();
                self.input.by_ref().take(32).read_line(&mut header)?;
                let n = usize::from_str_radix(header.trim(), 16).map_err(|_| Error::Engine)?;
                if n == 0 {
                    if !line.is_empty() {
                        return Err(Error::Engine);
                    }
                    break;
                }
                n
            } else {
                usize::MAX
            };
            while chunk > 0 {
                let n = self.input.by_ref().take(chunk.min(MAX_BODY - line.len()) as u64).read_until(b'\n', &mut line)?;
                if n == 0 {
                    return if self.chunked || !line.is_empty() || remaining.is_some_and(|n| n != 0) { Err(Error::Engine) } else { Ok(()) };
                }
                if let Some(size) = &mut remaining {
                    *size = size.checked_sub(n).ok_or(Error::Engine)?;
                }
                chunk -= n;
                if line.ends_with(b"\n") {
                    let event: Value = serde_json::from_slice(&line)?;
                    visit(&event, &line)?;
                    line.clear()
                }
            }
            let mut crlf = [0; 2];
            self.input.read_exact(&mut crlf)?;
            if crlf != *b"\r\n" {
                return Err(Error::Engine);
            }
        }
        Ok(())
    }
}

pub fn explain(reason: &str) -> String {
    let advice = match reason {
        "resource not found" => "Only resources created in this environment are visible. Check the name or create a new resource here.",
        crate::proxy::VOLUME_TAKEN => "Volume names are shared with This PC and its other environments. Choose a free one.",
        crate::model::TMPFS_OPTION => "Use only size, nr_inodes, mode, uid, gid, rw, ro, exec, noexec, nosuid and nodev.",
        crate::proxy::NETWORK_MISSING => "Create it first with docker network create, or check the name with docker network ls.",
        crate::proxy::NETWORK_UNPINNED => "Remove it and create it again. For Compose: docker compose up --force-recreate.",
        crate::model::GATEWAY_PRIORITY => "The environment speaks v1.45. Remove gw_priority from the network settings.",
        "resource conflict" => "The resource is in use or the name is taken. Check this environment's workloads or choose a free name.",
        "engine request failed" => {
            "Docker could not complete the request. Check Docker Desktop and the environment status in Luna before retrying."
        }
        crate::host_bind::OWN_LIMIT => {
            "Remove containers with Windows folder mounts that this environment no longer needs, then try again."
        }
        crate::host_bind::SHARED_LIMIT => {
            "Remove containers with Windows folder mounts, or whole environments, that are no longer needed, then try again."
        }
        "engine and runtime paths are private" | "drive roots are private" | "bind below writable host directory" => {
            "This mount could expose host data or the Docker engine. Use a folder inside this environment's project instead."
        }
        crate::images::INVALID_DIGEST => "Write a pinned image as name@sha256: followed by 64 lowercase hex digits.",
        crate::images::PINNED => "A pull this environment does not own keeps the image by digest. Remove the image from This PC.",
        crate::images::DIGEST_CONFLICT => "The request pins the image to two different digests. Send only one.",
        crate::archive::METADATA_KEY => {
            "Export the image again with docker save or docker buildx build --output type=docker, without custom metadata fields."
        }
        crate::archive::FOLDER_SIZE => "Export the image again with docker save, or pack the files again with tar.",
        "invalid image archive" => "Use an uncompressed Docker archive containing manifest.json and no legacy repositories file.",
        "invalid JSON or unsupported fields" | "noncanonical JSON object" => {
            "Use Docker API v1.45 with supported fields, each spelled exactly once."
        }
        reason if reason.contains("label") => "Luna reserves its ownership labels. Remove the Luna labels from the image or request.",
        reason if reason.contains("image name") || reason.contains("tag") => {
            "Shared image tags are protected. Choose a free tag or one owned by this environment."
        }
        reason
            if reason.contains("volume")
                || reason.contains("mount")
                || reason.contains("bind")
                || reason.contains("work source")
                || reason.contains("project") =>
        {
            "Use a local volume created here or a real directory under the project folder. Create missing parent folders as the project owner."
        }
        reason if reason.contains("network") || reason.contains("namespace") => {
            "Use this environment's bridge or disable networking. Remove foreign namespace references."
        }
        reason if reason.contains("version") || reason.contains("framing") || reason.contains("header") => {
            "Use the Docker CLI with API version negotiation or send a single unambiguous API v1.45 request."
        }
        reason if reason.contains("limit") || reason.contains("too many") || reason.contains("busy") => {
            "Reduce the request size or number of concurrent operations and try again."
        }
        _ => {
            "This operation or option is outside Luna's Docker policy. Remove the unsupported option or use an environment-local Docker API v1.45 operation."
        }
    };
    format!("Luna: {reason}. {advice}")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse_req(head: &str) -> Result<Request> {
        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(head.as_bytes()).unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        Request::read(&mut BufReader::new(server))
    }

    #[test]
    fn archive_framing_and_upgrade_gate() {
        let head = "POST /v1.45/build?t=a&t=b HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n";
        let req = parse_req(&format!("{head}\r\n2\r\nab\r\n3\r\ncde\r\n0\r\n\r\n")).unwrap();
        assert_eq!(req.body, b"abcde");
        assert_eq!(req.query.len(), 2);
        for tail in [
            "Content-Length: 3\r\n\r\n",
            "Transfer-Encoding: chunked\r\n\r\n",
            "\r\n1;x=y\r\na\r\n0\r\n\r\n",
            "\r\n0\r\nX: y\r\n\r\n",
            "\r\n4000001\r\n",
            "\r\n1\r\na\n\n",
        ] {
            assert!(parse_req(&format!("{head}{tail}")).is_err());
        }
        let upgrade = "HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: h2c\r\n\r\n";
        for path in ["/grpc", "/session", "/v1.45/grpc"] {
            assert!(parse_req(&format!("POST {path} {upgrade}")).is_ok())
        }
        for path in ["/build", "/grpc?a=x", "/v1.44/grpc", "/v1.45/info", "/v1.45/containers/x/attach"] {
            assert!(parse_req(&format!("POST {path} {upgrade}")).is_err())
        }
    }

    #[test]
    fn session_key_cannot_choose_another_environment() {
        let root = tempfile::tempdir().unwrap();
        let socket = root.path().join("socket");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let engine = std::thread::spawn(move || {
            let mut reader = BufReader::new(listener.accept().unwrap().0);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut head).unwrap(), 0)
            }
            reply(reader.get_mut(), 200, b"").unwrap();
            head
        });
        let req=parse_req("POST /session HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: h2c\r\nX-Docker-Expose-Session-Uuid: session\r\nX-Docker-Expose-Session-Sharedkey: other:shared\r\nX-Docker-Expose-Session-Sharedkey-Encoded: 1\r\n\r\n").unwrap();
        Response::h2c(&socket, &req, "local-", "guest").unwrap();
        let head = engine.join().unwrap();
        assert!(head.contains("x-docker-expose-session-uuid: local-session\r\n"));
        assert!(head.contains("x-docker-expose-session-sharedkey: guest:"));
        assert!(!head.contains("other:shared") && !head.contains("sharedkey-encoded"));
    }

    #[test]
    fn budgets_and_expired_body() {
        for operation in ["create", "start", "wait"] {
            assert_eq!(budget(&format!("/containers/id/{operation}")), Duration::from_secs(300))
        }
        for operation in ["stop", "restart", "kill"] {
            assert_eq!(budget(&format!("/containers/id/{operation}?t=610")), Duration::from_secs(630))
        }
        assert_eq!(budget("/version"), TIMEOUT);
        let (_client, server) = UnixStream::pair().unwrap();
        let mut reader = BufReader::new(server);
        let mut deadline = Deadline { input: &mut reader, end: Instant::now() };
        assert_eq!(deadline.read_exact(&mut [0]).unwrap_err().kind(), io::ErrorKind::TimedOut);
        let request = parse_req("GET /v1.45/info HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n").unwrap();
        assert!(request.check(&[], false, false).is_err());
    }

    #[test]
    fn chunk_boundaries_are_independent_of_json_and_event_boundaries() {
        let root = tempfile::tempdir().unwrap();
        let socket = root.path().join("socket");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            for chunks in [vec!["{\"ab", "c\":1}"], vec!["{\"a\":", "1}\n{\"a\":2}\n{\"a\" ", ":3}\n"]] {
                let (stream, _) = listener.accept().unwrap();
                let mut req = BufReader::new(stream);
                let mut line = String::new();
                while !line.ends_with("\r\n\r\n") {
                    assert_ne!(req.read_line(&mut line).unwrap(), 0)
                }
                let mut stream = req.into_inner();
                stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
                for chunk in chunks {
                    write!(stream, "{:x}\r\n{chunk}\r\n", chunk.len()).unwrap();
                }
                stream.write_all(b"0\r\n\r\n").unwrap();
            }
        });
        assert_eq!(Response::json(&socket, "GET", "/version", &Value::Null).unwrap(), (200, json!({"abc":1})));
        let response = Response::open(&socket, "GET", "/events", &[], false).unwrap();
        let (mut client, mut down) = UnixStream::pair().unwrap();
        response.events(&mut down, |v| v["a"] != 2).unwrap();
        drop(down);
        let mut out = String::new();
        client.read_to_string(&mut out).unwrap();
        assert!(out.ends_with("\r\n\r\n{\"a\":1}\n{\"a\" :3}\n"));
        server.join().unwrap();
    }
    #[test]
    fn strict_heads_and_versions() {
        for fields in [
            "Content-Length: 1\r\nTransfer-Encoding: chunked",
            "Content-Length: 0\r\ncontent-length: 0",
            "Content-length: +2",
            "Content-Length: 0, 0",
            "Content-Length: 99999999",
            "Connection: Upgrade",
            "Upgrade: tcp",
            "Transfer-Encoding: identity",
            "x: a\r\n more",
            "x: a\nbad: b",
            "x : b",
            "x: a\rmore",
        ] {
            assert!(parse_req(&format!("GET /_ping HTTP/1.1\r\nHost: x\r\n{fields}\r\n\r\n")).is_err(), "{fields}");
        }
        for path in [
            "/containers/json",
            "/v1.44/info",
            "/v1.46/version",
            "/v1.450/info",
            "/v1.45//info",
            "/v1.45/%69nfo",
            "/v1.45/../info",
            "/v1.45/info?a=1&%61=2",
        ] {
            assert!(parse_req(&format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n")).is_err(), "{path}");
        }
        assert!(parse_req("GET /v1.45/info HTTP/1.1\r\nHost: x\r\n\r\n").is_ok());
    }
    #[test]
    fn upgrade_carries_buffered_bytes_and_half_close() {
        let (mut client, down) = UnixStream::pair().unwrap();
        let (up, mut engine) = UnixStream::pair().unwrap();
        let response = Response {
            end: Instant::now() + TIMEOUT,
            input: BufReader::new(up),
            raw: b"101\r\n".to_vec(),
            status: 101,
            chunked: false,
            size: None,
        };
        let relay = std::thread::spawn(move || response.relay(BufReader::new(down)));
        client.write_all(b"input").unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        let mut got = String::new();
        engine.read_to_string(&mut got).unwrap();
        assert_eq!(got, "input");
        engine.write_all(b"reply").unwrap();
        engine.shutdown(Shutdown::Write).unwrap();
        got.clear();
        client.read_to_string(&mut got).unwrap();
        assert_eq!(got, "101\r\nreply");
        relay.join().unwrap().unwrap();
    }
}
