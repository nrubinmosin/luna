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
mod wire;
#[cfg(target_os = "linux")]
use server::{Error, Result, deny, strict};

#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    server::run()
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The Docker sidecar requires Linux.");
    std::process::exit(1)
}
#[cfg(all(test, target_os = "linux"))]
mod tests;
