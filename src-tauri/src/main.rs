// A fake provider is a ConPTY client. The test binary needs console handles
// even when optimized. The test-build script still launches the window
// without allocating a console.
#![cfg_attr(all(not(debug_assertions), not(luna_test)), windows_subsystem = "windows")]

fn main() {
    luna_lib::run()
}
