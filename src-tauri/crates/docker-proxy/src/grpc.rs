//! Terminate both HTTP/2 links. Never forward a client path, compression
//! choice, or arbitrary metadata to the engine. A session is the reverse
//! direction (BuildKit calls the client's FileSync/auth services).
use crate::{
    images::Images,
    solve::{self, Kind},
    wire::Reader,
};
use bytes::Bytes;
use futures_util::future::{Either, select};
use h2::{RecvStream, SendStream, server::SendResponse};
use http::{HeaderMap, Request, Response};
use std::{future::poll_fn, io, sync::Arc, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::time::timeout;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const CONTROL: &str = "/moby.buildkit.v1.Control/";
const BRIDGE: &str = "/moby.buildkit.v1.frontend.LLBBridge/";
const ID: &str = "buildkit-controlapi-buildid";
const TIME: Duration = Duration::from_secs(30);

fn method(path: &str) -> Option<Kind> {
    if let Some(name) = path.strip_prefix(CONTROL) {
        return match name {
            "Solve" => Some(Kind::Solve),
            "Status" => Some(Kind::Status),
            "Info" | "ListWorkers" => Some(Kind::Relay),
            _ => None,
        };
    }
    match path.strip_prefix(BRIDGE)? {
        "Solve" => Some(Kind::Gateway),
        "ResolveImageConfig" => Some(Kind::Resolve),
        "ResolveSourceMeta" => Some(Kind::Source),
        "Ping" | "Return" | "Inputs" | "ReadFile" | "ReadDir" | "StatFile" | "Evaluate" | "Warn" => Some(Kind::Relay),
        _ => None,
    }
}

fn socket(r: Reader) -> io::Result<impl AsyncRead + AsyncWrite + Unpin> {
    let prefix = r.buffer().to_vec();
    let stream = r.into_inner();
    stream.set_nonblocking(true)?;
    let (read, write) = tokio::net::UnixStream::from_std(stream)?.into_split();
    Ok(tokio::io::join(io::Cursor::new(prefix).chain(read), write))
}

pub fn run(client: Reader, engine: Reader, images: Arc<Images>) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(2)
        .build()?
        .block_on(async move { serve(socket(client)?, socket(engine)?, images).await })
}
async fn serve(
    client: impl AsyncRead + AsyncWrite + Unpin,
    engine: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    images: Arc<Images>,
) -> Result<()> {
    let (up, connection) = timeout(TIME, h2::client::handshake(engine)).await??;
    tokio::spawn(connection);
    let mut down =
        timeout(TIME, h2::server::Builder::new().max_concurrent_streams(32).max_header_list_size(32768).handshake(client)).await??;
    while let Some(stream) = down.accept().await {
        let (req, res) = stream?;
        let images = images.clone();
        let up = up.clone();
        tokio::spawn(async move {
            let _ = rpc(req, res, up, images).await;
        });
    }
    Ok(())
}

fn refuse(mut res: SendResponse<Bytes>, reason: &'static str) -> Result<()> {
    let resp = Response::builder()
        .header("content-type", "application/grpc")
        .header("grpc-status", "7")
        .header("grpc-message", crate::wire::explain(reason))
        .body(())?;
    res.send_response(resp, true)?;
    Ok(())
}

async fn unary(input: &mut RecvStream, limit: usize) -> Result<Vec<u8>> {
    let mut frame = Vec::new();
    while let Some(b) = input.data().await {
        let b = b?;
        if frame.len() + b.len() > limit + 5 {
            return Err("message too large".into());
        }
        frame.extend_from_slice(&b);
        input.flow_control().release_capacity(b.len())?;
        if frame.len() >= 5 && (frame[0] != 0 || u32::from_be_bytes(frame[1..5].try_into()?) as usize > limit) {
            return Err("unsupported frame".into());
        }
    }
    solve::payload(&frame).map_err(|_| "invalid unary message")?;
    Ok(frame)
}

// Reserve capacity before sending. send_data alone would queue an
// unbounded response when the other end stops reading.
async fn send(out: &mut SendStream<Bytes>, mut b: Bytes) -> Result<()> {
    while !b.is_empty() {
        out.reserve_capacity(b.len());
        let n = poll_fn(|cx| out.poll_capacity(cx)).await.ok_or("closed stream")??;
        if n > 0 {
            out.send_data(b.split_to(n.min(b.len())), false)?
        }
    }
    Ok(())
}
async fn relay(mut input: RecvStream, mut out: SendStream<Bytes>, response: bool) -> Result<()> {
    while let Some(b) = input.data().await {
        let b = b?;
        let n = b.len();
        send(&mut out, b).await?;
        input.flow_control().release_capacity(n)?;
    }
    finish(&mut out, if response { input.trailers().await? } else { None })
}
fn finish(out: &mut SendStream<Bytes>, trailers: Option<HeaderMap>) -> Result<()> {
    if let Some(headers) = trailers {
        out.send_trailers(headers)?
    } else {
        out.send_data(Bytes::new(), true)?
    }
    Ok(())
}
fn identity(h: &HeaderMap) -> bool {
    !h.contains_key("content-encoding") && h.get_all("grpc-encoding").iter().all(|v| v == "identity")
}

async fn rpc(
    req: Request<RecvStream>,
    mut res: SendResponse<Bytes>,
    up: h2::client::SendRequest<Bytes>,
    images: Arc<Images>,
) -> Result<()> {
    let path = req.uri().path();
    let Some(kind) = method(path) else { return refuse(res, "BuildKit method refused") };
    let headers = req.headers();
    if req.method() != "POST"
        || req.uri().query().is_some()
        || !identity(headers)
        || !headers.get("content-type").is_some_and(|v| v == "application/grpc" || v == "application/grpc+proto")
    {
        return refuse(res, "unsupported BuildKit encoding");
    }
    let mut request = Request::post(format!("http://localhost{path}"))
        .version(http::Version::HTTP_2)
        .header("content-type", "application/grpc")
        .header("te", "trailers");
    if path.starts_with(BRIDGE) {
        let Some(id) = headers.get(ID).and_then(|v| v.to_str().ok()).and_then(|s| solve::scoped(&images.prefix, s).ok()) else {
            return refuse(res, "missing build ID");
        };
        request = request.header(ID, id)
    }
    let mut input = req.into_body();
    let mut lease = None;
    let checked = if kind != Kind::Relay {
        let Ok(_permit) = images.buffers.clone().try_acquire_owned() else { return refuse(res, "too many build messages") };
        let limit = if kind == Kind::Status { 256 } else { solve::MAX };
        let Ok(Ok(bytes)) = timeout(TIME, unary(&mut input, limit)).await else { return refuse(res, "invalid BuildKit frame") };
        if input.trailers().await?.is_some() {
            return refuse(res, "unexpected BuildKit trailers");
        }
        let checked = match solve::check(&bytes, kind, &images.prefix) {
            Ok(v) => v,
            Err(crate::Error::Denied(reason)) => return refuse(res, reason),
            Err(_) => return refuse(res, "invalid build"),
        };
        if !checked.tags.is_empty() {
            let guard = images.clone();
            match tokio::task::spawn_blocking(move || guard.reserve(checked.tags)).await? {
                Ok(v) => lease = Some(v),
                Err(_) => return refuse(res, "image name unavailable"),
            }
        }
        Some((Bytes::from(checked.frame), _permit))
    } else {
        None
    };
    let mut up = up.ready().await?;
    let (reply, mut tx) = up.send_request(request.body(())?, false)?;
    if let Some((frame, _permit)) = checked {
        timeout(TIME, send(&mut tx, frame)).await??;
        tx.send_data(Bytes::new(), true)?;
    } else {
        tokio::spawn(relay(input, tx, false));
    }
    let response = match select(reply, Box::pin(poll_fn(|cx| res.poll_reset(cx)))).await {
        Either::Left((r, _)) => r?,
        Either::Right(_) => return Ok(()),
    };
    let (parts, mut body) = response.into_parts();
    if !identity(&parts.headers) {
        return refuse(res, "unsupported engine encoding");
    }
    if body.is_end_stream() {
        res.send_response(Response::from_parts(parts, ()), true)?;
        return Ok(());
    }
    let mut out = res.send_response(Response::from_parts(parts, ()), false)?;
    let forward = async {
        if kind == Kind::Solve {
            // A trailers-only failure has no SolveResponse. Record only a
            // successful, digest-matched result before reporting success.
            let Some(first) = body.data().await else { return finish(&mut out, body.trailers().await?) };
            let first = first?;
            if first.len() > solve::MAX + 5 {
                return Err("oversized SolveResponse".into());
            }
            body.flow_control().release_capacity(first.len())?;
            let _slot = images.buffers.acquire().await?;
            let mut frame = first.to_vec();
            while let Some(b) = body.data().await {
                let b = b?;
                if frame.len() + b.len() > solve::MAX + 5 {
                    return Err("oversized SolveResponse".into());
                }
                frame.extend_from_slice(&b);
                body.flow_control().release_capacity(b.len())?;
            }
            let trailers = body.trailers().await?;
            if let Some(lease) = lease
                && trailers.as_ref().and_then(|h| h.get("grpc-status")).is_some_and(|s| s == "0")
            {
                let id = solve::digest(&frame).map_err(|_| "missing image digest")?.to_owned();
                tokio::task::spawn_blocking(move || lease.record(&id)).await?.map_err(|_| "cannot verify image")?;
            }
            send(&mut out, Bytes::from(frame)).await?;
            finish(&mut out, trailers)
        } else {
            relay(body, out, true).await
        }
    };
    forward.await
}

#[test]
fn exact_method_allowlist() {
    for name in ["Solve", "ListWorkers", "Status", "Info"] {
        assert!(method(&format!("{CONTROL}{name}")).is_some())
    }
    for name in ["ListenBuildHistory", "UpdateBuildHistory", "DiskUsage", "Prune", "Session", "Solve/", "solve", "Unknown"] {
        assert!(method(&format!("{CONTROL}{name}")).is_none())
    }
    assert!(matches!(method(&format!("{BRIDGE}Solve")), Some(Kind::Gateway)));
    assert!(matches!(method(&format!("{BRIDGE}ResolveSourceMeta")), Some(Kind::Source)));
    for name in ["NewContainer", "ExecProcess", "ReleaseContainer"] {
        assert!(method(&format!("{BRIDGE}{name}")).is_none())
    }
    assert!(method("/other.Control/Solve").is_none());
    let mut headers = HeaderMap::new();
    headers.insert("grpc-encoding", "gzip".parse().unwrap());
    assert!(!identity(&headers));
}

#[cfg(test)]
mod tests;
