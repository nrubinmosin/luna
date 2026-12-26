//! Host preflight. The sidecar itself only needs Unix sockets.
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

pub mod host_bind;
pub mod net_join;

/// Probe both loopbacks directly, without consulting HTTP proxy settings.
pub fn engine_exposed() -> bool {
    [IpAddr::V4(Ipv4Addr::LOCALHOST), IpAddr::V6(Ipv6Addr::LOCALHOST)].map(|ip| ping(SocketAddr::new(ip, 2375))).contains(&true)
}

fn ping(addr: SocketAddr) -> bool {
    let timeout = Duration::from_secs(1);
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, timeout) else { return false };
    // A listener that accepts the connection can expose the engine even
    // if the HTTP response is delayed, truncated or deliberately unusual.
    if stream.set_write_timeout(Some(timeout)).is_ok() {
        let _ = stream.write_all(b"GET /_ping HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    }
    true
}

#[cfg(test)]
mod probe_tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    #[test]
    fn loopback_ping() {
        for reply in ["200 OK\r\n\r\nOK", "403 Forbidden\r\n\r\n", "odd", ""] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut client, _) = listener.accept().unwrap();
                let mut head = [0; 13];
                client.read_exact(&mut head).unwrap();
                assert_eq!(&head, b"GET /_ping HT");
                if !reply.is_empty() {
                    let _ = write!(client, "HTTP/1.1 {reply}");
                }
            });
            assert!(ping(addr));
            server.join().unwrap();
        }
    }
}

#[cfg(target_os = "linux")]
mod archive;
#[cfg(target_os = "linux")]
mod control;
#[cfg(target_os = "linux")]
mod grpc;
#[cfg(target_os = "linux")]
mod images;
#[cfg(target_os = "linux")]
mod model;
#[cfg(target_os = "linux")]
mod proxy;
#[cfg(target_os = "linux")]
mod server;
#[cfg(target_os = "linux")]
mod solve;
#[cfg(target_os = "linux")]
mod sweep;
#[cfg(target_os = "linux")]
mod wire;
#[cfg(target_os = "linux")]
use server::{Error, Result, deny, strict};

#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
pub use server::run;

/// The same verified Linux asset supplies the guest and the two sidecar
/// entry points. These modes never open the desktop or a core endpoint.
#[cfg(target_os = "linux")]
pub fn mode() -> Option<std::io::Result<()>> {
    match std::env::args_os().nth(1)?.to_str()? {
        "--docker-proxy" => Some(run()),
        "--docker-proxy-work" => Some(prepare_work()),
        "--docker-proxy-control" => Some(control::relay()),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn prepare_work() -> std::io::Result<()> {
    use std::{io::Error, path::Path};
    // SAFETY: geteuid has no preconditions or side effects.
    if unsafe { libc::geteuid() } != 1000 {
        return Err(Error::other("expected the work owner"));
    }
    let arg = std::env::args_os().nth(2).ok_or_else(|| Error::other("missing project paths"))?;
    let paths: Vec<String> = serde_json::from_slice(arg.as_encoded_bytes())?;
    for path in paths {
        model::ensure_source(Path::new("/work"), &path).map_err(|_| Error::other("cannot prepare project bind source"))?;
    }
    Ok(())
}
