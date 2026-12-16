// A fake provider is a ConPTY client. The test binary needs console handles
// even when optimized. The test-build script still launches the window
// without allocating a console.
#![cfg_attr(all(not(debug_assertions), not(luna_test)), windows_subsystem = "windows")]

fn main() {
    #[cfg(target_os = "linux")]
    if let Some(result) = luna_docker_proxy::mode() {
        if result.is_err() {
            std::process::exit(1);
        }
        return;
    }
    luna_lib::run()
}
