//! Exercise the real test executable's launches and loopback guard hooks
//! with disposable fake providers. No Docker workload or model is run.
#![cfg(all(luna_test, target_os = "linux"))]

use std::fs;
use std::os::unix::fs::chown;
use std::os::unix::process::CommandExt;
use std::process::Command;

#[test]
fn both_fake_providers_run_the_guard_in_chats_and_helpers() {
    let stage = tempfile::Builder::new().prefix("fake-cli-guard-").tempdir().unwrap();
    let data = stage.path().join("test-build");
    let accounts = data.join("accounts");
    let provision = data.join("luna-test-fake-root");
    let exe = data.join("luna");
    let fixture = stage.path().join("fixture-luna-test");
    let volume = fixture.join("_data");
    let work = volume.join("work");
    fs::create_dir_all(&accounts).unwrap();
    fs::create_dir_all(&work).unwrap();
    fs::write(&provision, b"luna disposable fake accounts v1\n").unwrap();
    fs::copy(env!("CARGO_BIN_EXE_luna"), &exe).unwrap();

    // The pinned Linux build container runs its test harness as root,
    // while fake providers have the same non-root admission as real ones.
    // SAFETY: geteuid has no memory or process-state preconditions.
    let root = unsafe { libc::geteuid() } == 0;
    let mut run = Command::new("/usr/bin/timeout");
    if root {
        for path in [stage.path(), &data, &accounts, &provision, &exe, &fixture, &volume, &work] {
            chown(path, Some(65534), Some(65534)).unwrap();
        }
        run.uid(65534).gid(65534);
    }
    let output = run
        .args(["--kill-after=5", "180"])
        .arg(exe)
        .arg("fake-cli-check")
        .current_dir(stage.path())
        .env("HOME", stage.path())
        // Use the build image's curl, not a path supplied by the test caller.
        .env("PATH", "/usr/bin:/bin")
        .env("LUNA_FAKE_CLI", "1")
        .env("LUNA_DOCKER_ENVIRONMENT", "0123456789abcdef0123456789abcdef")
        .env("LUNA_ENVIRONMENT_VOLUME", &volume)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let log = fs::read_to_string(data.join("luna.log")).unwrap_or_default();
        let tail = log.lines().rev().take(24).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        panic!("{}\n{stdout}\n{}\n{tail}", output.status, String::from_utf8_lossy(&output.stderr));
    }
    for provider in ["claude", "codex"] {
        assert!(stdout.contains(&format!("{provider} fake PTY and helper Docker guard passed")), "{stdout}");
    }
}
