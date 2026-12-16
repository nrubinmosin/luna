#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    luna_docker_proxy::run()
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The Docker sidecar requires Linux.");
    std::process::exit(1)
}
