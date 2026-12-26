mod account_blocks;
mod account_settings;
mod account_use;
mod accounts;
mod activity;
mod admit;
mod agentlog;
mod agents;
mod applied;
mod background;
mod backlog;
mod boundary;
#[cfg(test)]
mod capability_map;
mod checkout;
mod claude;
mod cli;
mod codex;
#[cfg(test)]
mod context_page;
mod core_volume;
mod corecmd;
mod corelink;
mod coreproc;
mod desktop;
mod diagnostics;
mod editor;
mod elevation;
mod emit;
mod endpoint;
// Used by the Docker environment provisioner.
#[allow(dead_code)]
mod environments;
#[cfg(luna_test)]
mod fake_cli;
// build.rs stamps the binary with it; compiled here for its tests.
#[cfg(test)]
mod fingerprint;
#[cfg(test)]
mod golden;
#[cfg(target_os = "linux")]
mod guest_attachment;
mod held;
mod http;
mod hub;
mod identity;
mod ipc;
#[cfg(unix)]
mod keeper;
mod library;
mod lifecycle;
#[cfg(test)]
mod live;
mod log;
mod mcp;
mod media;
mod native;
mod paths;
mod patience;
mod peer;
mod power;
mod procs;
mod provider;
mod pty;
mod relay;
mod release_signature;
mod runtime;
mod secret;
mod settings;
mod stamped;
mod starts;
mod sysmenu;
mod throttle;
mod to_compact;
mod token_use;

use std::sync::{Arc, Mutex, PoisonError};

/// The transcript readers as pure functions of a file's bytes, for the fuzz
/// targets in fuzz/: the one way into the crate from outside it.
#[doc(hidden)]
pub mod transcripts {
    pub use crate::agents::{Ask, AskQuestion, Message};
    pub use crate::claude::session::{messages_in, read_transcript, TranscriptRead};
    pub use crate::codex::session::{read_rollout, RolloutRead, Tail};
}

/// The test build kept out of the way of the person at the screen while an
/// agent drives it (`LUNA_TEST_WINDOW=background`, which
/// `scripts/test-build.ps1 -Background` sets): its window is made off screen,
/// without taking focus and without a taskbar button. The release ignores the
/// variable.
pub(crate) fn background() -> bool {
    paths::is_test() && std::env::var("LUNA_TEST_WINDOW").is_ok_and(|v| v == "background")
}

/// The exe: the window (native.rs), or, as its arguments say, the core, the
/// exit watcher or the keeper.
pub fn run() {
    // Dropped last, whichever way this ends.
    let _log = log::Flushed;
    #[cfg(all(luna_test, target_os = "linux"))]
    if corelink::test_start_from_args() {
        return;
    }
    #[cfg(luna_test)]
    if environments::provision_test::from_args() || fake_cli::from_args() {
        return;
    }
    // The exit watcher, the keeper and the core are this same exe; none may
    // become a second Luna window.
    if relay::from_args()
        || lifecycle::watch_from_args()
        || procs::keeper_from_args()
        || coreproc::from_args()
        || coreproc::fingerprint_from_args()
        || coreproc::stop_from_args()
        || desktop::gsync::undo_from_args()
        || library::hooks_left_from_args()
    {
        return;
    }
    let restarting = lifecycle::wait_for_previous();
    log::install_panic_hook();
    // One window per data folder: a second launch brings the running one up
    // and exits, before it starts anything (the run record, the CLI refresh,
    // the settings sync). No claim under LUNA_DEV_TOKEN in the test build,
    // which a script runs beside the Luna a person is using; in the
    // background a second launch, a script's, leaves the window where it is
    // (desktop/single.rs). A window a tray Restart started waits out the one
    // it replaces rather than hand itself over to it. Held until the process
    // ends, or until the window is known not to open. A claim that fails
    // stops the launch: a window without it would run beside the one that
    // has it, two windows on one core and one data folder.
    let single = match desktop::single::claim(desktop::bring_up, restarting) {
        Ok(desktop::single::Claim::First(guard)) => guard,
        Ok(desktop::single::Claim::Second) => return,
        Err(e) => {
            log::error("app", &format!("{e}; this launch of Luna stops"));
            return;
        }
    };
    #[cfg(windows)]
    paths::note_local_data_use();
    // Nothing of the window's was started when it cannot open (no usable GPU
    // device, shaders that do not compile): the log says why, the person is
    // told where to read it, and the core, if one runs, runs on with its
    // sessions. gpui says so by returning an error or by a panic.
    let single = Arc::new(Mutex::new(Some(single)));
    end_on_a_panic_before_the_window(&single);
    if let Err(why) = native::run() {
        window_failed(&why, &single);
    }
}

/// Has a panic of this thread, the window's, end the launch as a window that
/// cannot open does, as long as it is not open. In the hook, since the panic
/// may never get back to `run`: the window's own view and its first draw run
/// inside a window procedure, which Rust aborts at rather than unwind through.
/// (Where DirectX will not start on any device, `attach_gpu` of
/// gpui_platform_windows panics outside of one.) A panic once the window is
/// open goes on as one.
fn end_on_a_panic_before_the_window(single: &Arc<SingleGuard>) {
    let window = std::thread::current().id();
    // `run`'s stays the one that is dropped as it ends.
    let single = Arc::downgrade(single);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        if std::thread::current().id() != window || native::opened() {
            return;
        }
        if let Some(single) = single.upgrade() {
            window_failed(&panic_text(info.payload()), &single);
            log::flush();
            std::process::exit(1);
        }
    }));
}

/// The single instance's claim, until a window that cannot open lets it go.
type SingleGuard = Mutex<Option<desktop::single::Guard>>;

fn window_failed(why: &str, single: &SingleGuard) {
    log::error("window", &format!("the window cannot open: {why}"));
    // Let go of the single instance before anything waits on the person: a
    // launch while the box is up, once the GPU is back, would otherwise hand
    // itself over to this process, which has no window to bring up.
    drop(single.lock().unwrap_or_else(PoisonError::into_inner).take());
    cannot_open(why);
}

/// What a panic said, for the person and the log.
fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    match (panic.downcast_ref::<&str>(), panic.downcast_ref::<String>()) {
        (Some(s), _) => (*s).to_owned(),
        (_, Some(s)) => s.clone(),
        _ => "it panicked as it opened".to_owned(),
    }
}

/// Says on screen that the window could not open, and where the log says
/// why: a launch that ends with nothing shown, after an update say, would
/// otherwise look as if Luna never started. Windows only; not for the test
/// build in the background, which puts nothing on the screen of the person
/// at it. Returns once the box is closed. The box is a thread's of its own: it
/// passes on its thread's messages, and a window half open, stopped in the
/// middle of a draw, must take none. So where that thread cannot be started
/// there is no box: the log has said why.
fn cannot_open(why: &str) {
    #[cfg(windows)]
    if !background() {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND};
        let text = HSTRING::from(window_failed_text(why, log::path()));
        let title = HSTRING::from(desktop::product_name());
        // SAFETY: both strings outlive the call; no owner window.
        let show = || unsafe { MessageBoxW(None, &text, &title, MB_OK | MB_ICONERROR | MB_SETFOREGROUND) };
        std::thread::scope(|scope| {
            if let Ok(shown) = std::thread::Builder::new().name("cannot-open".into()).spawn_scoped(scope, show) {
                let _ = shown.join();
            }
        });
    }
    #[cfg(not(windows))]
    let _ = why;
}

/// What `cannot_open` says.
#[cfg_attr(not(windows), allow(dead_code))]
fn window_failed_text(why: &str, log: &std::path::Path) -> String {
    format!(
        "{} could not open its window: {why}\n\nYour chats and their sessions are untouched. The log has the details:\n{}",
        desktop::product_name(),
        log.display()
    )
}

#[cfg(test)]
mod tests {
    /// What a panic said is what is told, whichever way it was raised.
    #[test]
    fn a_panic_is_told_by_what_it_said() {
        let text = |f: fn()| super::panic_text(std::panic::catch_unwind(f).unwrap_err().as_ref());
        assert_eq!(text(|| panic!("failed to initialize DirectX")), "failed to initialize DirectX");
        assert_eq!(text(|| panic!("failed to initialize {}", "DirectX")), "failed to initialize DirectX");
        assert_eq!(text(|| std::panic::panic_any(7)), "it panicked as it opened");
    }

    /// The message names why and the log a person can open.
    #[test]
    fn a_window_that_cannot_open_names_the_log() {
        let log = std::path::Path::new("D:/Luna/luna.log");
        let text = super::window_failed_text("no usable Direct3D device", log);
        assert!(text.contains("no usable Direct3D device") && text.contains(&log.display().to_string()), "{text}");
    }
}
