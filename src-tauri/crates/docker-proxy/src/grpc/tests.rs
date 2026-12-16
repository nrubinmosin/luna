use super::*;
use h2::client::{ResponseFuture, SendRequest};
use tokio::sync::mpsc::{self, UnboundedReceiver};

type Call = (Request<RecvStream>, SendResponse<Bytes>);
struct Pair {
    client: SendRequest<Bytes>,
    engine: UnboundedReceiver<Call>,
    prefix: String,
    dir: tempfile::TempDir,
}
impl Pair {
    async fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let images = Images::new(dir.path().join("engine"), dir.path().to_owned(), "test")?;
        let prefix = images.prefix.clone();
        let (client, down) = tokio::io::duplex(65536);
        let (up, engine) = tokio::io::duplex(65536);
        tokio::spawn(serve(down, up, images));
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut connection = h2::server::handshake(engine).await.unwrap();
            while let Some(Ok(call)) = connection.accept().await {
                if tx.send(call).is_err() {
                    break;
                }
            }
        });
        let (client, connection) = h2::client::handshake(client).await?;
        tokio::spawn(connection);
        Ok(Self { client, engine: rx, prefix, dir })
    }
    async fn start(&self, name: &str) -> Result<(ResponseFuture, SendStream<Bytes>)> {
        let req = Request::post(format!("http://localhost{CONTROL}{name}"))
            .version(http::Version::HTTP_2)
            .header("content-type", "application/grpc")
            .body(())?;
        Ok(self.client.clone().ready().await?.send_request(req, false)?)
    }
    async fn next(&mut self) -> Call {
        self.engine.recv().await.unwrap()
    }
}
fn check(test: impl Future<Output = Result<()>>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async { timeout(Duration::from_secs(10), test).await.unwrap().unwrap() });
}
const SOLVE: &[u8] = b"\0\0\0\0\x05\x0a\x03job";

#[test]
fn split_solve_trailers_and_invalid_frames() {
    check(async {
        let mut pair = Pair::new().await?;
        let (reply, mut tx) = pair.start("Solve").await?;
        for b in SOLVE {
            tx.send_data(Bytes::copy_from_slice(&[*b]), false)?;
            tokio::task::yield_now().await;
        }
        tx.send_data(Bytes::new(), true)?;
        let (req, mut res) = pair.next().await;
        assert_eq!(req.uri().path(), format!("{CONTROL}Solve"));
        let frame = unary(&mut req.into_body(), solve::MAX).await?;
        assert!(frame.ends_with(format!("{}job", pair.prefix).as_bytes()));
        let mut out = res.send_response(Response::new(()), false)?;
        out.send_data(Bytes::from_static(&[0; 5]), false)?;
        let mut headers = HeaderMap::new();
        headers.insert("grpc-status", "0".parse()?);
        out.send_trailers(headers)?;
        let mut body = reply.await?.into_body();
        assert_eq!(unary(&mut body, solve::MAX).await?, [0; 5]);
        assert_eq!(body.trailers().await?.unwrap()["grpc-status"], "0");
        let mut compressed = SOLVE.to_vec();
        compressed[0] = 1;
        for data in [compressed, [SOLVE, SOLVE].concat()] {
            let (reply, mut tx) = pair.start("Solve").await?;
            tx.send_data(Bytes::from(data), true)?;
            assert_eq!(reply.await?.headers()["grpc-status"], "7")
        }
        assert!(pair.engine.try_recv().is_err());
        Ok(())
    });
}

#[test]
fn client_trailers_do_not_cross_and_reset_cancels_engine() {
    check(async {
        let mut pair = Pair::new().await?;
        let (reply, mut tx) = pair.start("Info").await?;
        tx.send_data(Bytes::from_static(&[0; 5]), false)?;
        let mut trailers = HeaderMap::new();
        trailers.insert(ID, "other".parse()?);
        tx.send_trailers(trailers)?;
        let (req, mut res) = pair.next().await;
        let mut body = req.into_body();
        assert_eq!(unary(&mut body, 5).await?, [0; 5]);
        assert!(body.trailers().await?.is_none());
        tx.send_reset(h2::Reason::CANCEL);
        assert!(reply.await.is_err());
        poll_fn(|cx| res.poll_reset(cx)).await?;
        Ok(())
    });
}

#[test]
fn stream_limit_recovers_after_a_reset() {
    check(async {
        let mut pair = Pair::new().await?;
        let mut calls = Vec::new();
        for _ in 0..32 {
            let (reply, mut tx) = pair.start("Info").await?;
            tx.send_data(Bytes::from_static(&[0; 5]), true)?;
            calls.push((reply, tx, pair.next().await));
        }
        let mut extra = Box::pin(async {
            let (reply, mut tx) = pair.start("Info").await.unwrap();
            tx.send_data(Bytes::from_static(&[0; 5]), true).unwrap();
            (reply, tx, pair.next().await)
        });
        assert!(timeout(Duration::from_millis(100), &mut extra).await.is_err());
        calls[0].1.send_reset(h2::Reason::CANCEL);
        let _call = extra.await;
        Ok(())
    });
}

#[test]
fn tagged_solve_reset_oversize_and_failure_release_the_lease_without_a_receipt() {
    check(async {
        let mut pair = Pair::new().await?;
        let id = format!("sha256:{}", "a".repeat(64));
        let (request, response) = solve::tests::tagged_frames(&id);
        let receipt = pair.dir.path().join("images.json");
        // Each attempt must reserve the same free name again. Only the
        // successful fourth attempt may inspect the image and save its ID.
        let mut inspections = vec![(404, serde_json::Value::Null); 4];
        inspections.push((200, serde_json::json!({"Id":id})));
        let engine = crate::tests::fake(pair.dir.path(), inspections);
        for case in ["reset", "oversize", "failure", "success"] {
            assert!(!receipt.exists());
            let (reply, mut tx) = pair.start("Solve").await?;
            tx.send_data(Bytes::copy_from_slice(&request), true)?;
            let (req, mut res) = pair.next().await;
            unary(&mut req.into_body(), solve::MAX).await?;
            if case == "reset" {
                res.send_reset(h2::Reason::INTERNAL_ERROR);
                assert!(reply.await.unwrap_err().is_reset());
                continue;
            }
            let mut out = res.send_response(Response::new(()), false)?;
            let mut body = reply.await?.into_body();
            if case == "oversize" {
                send(&mut out, Bytes::from(vec![0; solve::MAX + 6])).await?;
                assert!(matches!(body.data().await, Some(Err(_))));
                continue;
            }
            let mut trailers = HeaderMap::new();
            let status = if case == "success" { "0" } else { "13" };
            trailers.insert("grpc-status", status.parse()?);
            out.send_data(Bytes::copy_from_slice(&response), false)?;
            out.send_trailers(trailers)?;
            assert_eq!(unary(&mut body, solve::MAX).await?, response);
            assert_eq!(body.trailers().await?.unwrap()["grpc-status"], status);
        }
        let state: serde_json::Value = serde_json::from_slice(&std::fs::read(receipt)?)?;
        assert_eq!(state["tags"]["docker.io/library/target:latest"], id);
        assert!(engine.join().unwrap().iter().all(|r| r.starts_with("GET /v1.45/images/docker.io/library/target:latest/json ")));
        Ok(())
    });
}
