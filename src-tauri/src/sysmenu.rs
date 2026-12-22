//! The end of the Windows session, told to the window by subclassing it:
//! hooking its window procedure for the life of the window.
//! The detached Windows core receives the same messages through its own
//! hidden top-level window and records a confirmed session end.
//!
//! On sign-out, shutdown and reboot, Windows sends every top-level window
//! WM_ENDSESSION and then ends the process itself; Restart Manager (an
//! installer, an update) sends it to close Luna alone. The hook sits on every
//! top-level window of the thread, because Windows hands the message to them
//! one at a time. It first writes what the host holds of the window's (the
//! chat list first: `drain_with_session`, bounded, on this thread, whatever
//! gpui is doing), then gets the reason Windows gives into the log
//! (lifecycle.rs) with how that went, and passes the message on: gpui's
//! hidden platform window runs the app's quit (the window's `on_quit`: its
//! place and theme written, the tray removed, events stopped, the power
//! request let go) and then exits, as the tray's Quit does. gpui cannot run
//! that quit while its app is borrowed (a message handled inside an update):
//! it then only posts WM_QUIT, which Windows may not wait for, so the drain is
//! the hook's own and the run is marked ended on purpose only after it.

#[cfg(windows)]
use std::sync::atomic::{AtomicU8, Ordering};

/// How Windows is ending the session, once it has said: not yet (0),
/// Restart Manager closing Luna alone (1), the whole session (2).
#[cfg(windows)]
static ENDING: AtomicU8 = AtomicU8::new(0);

/// What the hook writes before it passes the message on (the window's
/// writers, `drain_with_session`): Ok, or what was not written.
#[cfg(windows)]
static DRAIN: std::sync::OnceLock<fn() -> Result<(), String>> = std::sync::OnceLock::new();

/// Has the session's end write what the host holds before the message goes
/// on to gpui (`drain`: bounded, safe to run on the window's thread whatever
/// gpui is doing). Set before `exit_with_session`.
pub fn drain_with_session(drain: fn() -> Result<(), String>) {
    #[cfg(windows)]
    let _ = DRAIN.set(drain);
    #[cfg(not(windows))]
    let _ = drain;
}

/// Whether Windows is ending the session at all (a shutdown, a restart, a
/// sign-out, or Restart Manager closing Luna): the hook has already drained
/// the writers once (`drain_with_session`).
pub fn session_ending() -> bool {
    #[cfg(windows)]
    {
        ENDING.load(Ordering::SeqCst) != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether Windows is ending the whole session (a shutdown, a restart, a
/// sign-out): a way out then waits for no model ask, which ends with
/// everything else, where Restart Manager closing Luna alone ends only Luna.
pub fn session_ending_whole() -> bool {
    #[cfg(windows)]
    {
        ENDING.load(Ordering::SeqCst) == 2
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// What WM_ENDSESSION's flags say ends the session, for the log; and whether
/// it is Restart Manager closing Luna alone.
#[cfg(windows)]
fn why(flags: u32) -> (&'static str, bool) {
    use windows::Win32::UI::WindowsAndMessaging::{ENDSESSION_CLOSEAPP, ENDSESSION_CRITICAL, ENDSESSION_LOGOFF};
    if flags & ENDSESSION_CLOSEAPP != 0 {
        ("Windows' Restart Manager closed it (an installer or an update wanted its files)", true)
    } else if flags & ENDSESSION_LOGOFF != 0 {
        ("Windows is signing the user out", false)
    } else if flags & ENDSESSION_CRITICAL != 0 {
        ("Windows is shutting down by force", false)
    } else {
        ("Windows is shutting down or restarting", false)
    }
}

#[cfg(windows)]
fn end_session_notice(msg: u32, confirmed: bool, flags: u32) -> Option<(&'static str, bool)> {
    use windows::Win32::UI::WindowsAndMessaging::WM_ENDSESSION;
    (msg == WM_ENDSESSION && confirmed).then(|| why(flags))
}

/// The detached Windows core has no console or GPUI window to receive
/// session messages. Give it a hidden top-level window on its own thread.
#[cfg(windows)]
pub(crate) fn watch_core_session_end() {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassExW, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSEXW,
    };

    unsafe extern "system" fn core_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if let Some((reason, close_app)) = end_session_notice(msg, wparam.0 != 0, lparam.0 as u32) {
            crate::lifecycle::exiting(reason);
            if close_app {
                crate::lifecycle::end_process();
            }
            return LRESULT(0);
        }
        // SAFETY: this is the system-supplied message for our window.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn listen() -> windows::core::Result<()> {
        let name = w!("RmLunaCoreSessionEnd");
        // SAFETY: the module and window class belong to this process. The
        // hidden window and its queue belong exclusively to this thread.
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(PCWSTR::null())?.0);
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(core_proc),
                hInstance: instance,
                lpszClassName: name,
                ..Default::default()
            };
            if RegisterClassExW(&class) == 0 {
                return Err(windows::core::Error::from_thread());
            }
            let _window = CreateWindowExW(WINDOW_EX_STYLE(0), name, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(instance), None)?;
            let mut msg = MSG::default();
            loop {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    -1 => return Err(windows::core::Error::from_thread()),
                    0 => return Ok(()),
                    _ => DispatchMessageW(&msg),
                };
            }
        }
    }

    let started = std::thread::Builder::new().name("luna-core-session-end".into()).spawn(|| {
        if let Err(e) = listen() {
            crate::log::warn("app", &format!("cannot receive Windows session-end notices: {e}"));
        }
    });
    if let Err(e) = started {
        crate::log::warn("app", &format!("cannot start the Windows session-end listener: {e}"));
    }
}

/// The session's end's reason, once the window's writers were drained
/// (`DRAIN`), with how that went.
#[cfg(windows)]
fn drained(why: &str) -> String {
    match DRAIN.get().map(|drain| drain()) {
        Some(Ok(())) => format!("{why}; what the window holds was written"),
        Some(Err(e)) => {
            crate::log::error("app", &format!("as the session ended: {e}"));
            format!("{why}; not all the window holds was written ({e})")
        }
        None => why.to_owned(),
    }
}

/// Leave cleanly when Windows ends the session, before the event loop is torn
/// down underneath the messages still bound for it. Hooks every top-level
/// window this thread owns, so it does not matter which one Windows asks
/// first; the hook says why and passes the message on to gpui, which quits
/// the app the way the tray's Quit does (its hidden platform window runs the
/// app's quit, then exits).
#[cfg(windows)]
pub fn exit_with_session() {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumThreadWindows, GetMessageTime, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, WM_CHAR, WM_ENTERMENULOOP, WM_ENTERSIZEMOVE,
        WM_EXITMENULOOP, WM_EXITSIZEMOVE, WM_IME_COMPOSITION, WM_KEYDOWN, WM_POWERBROADCAST, WM_SYSKEYDOWN,
    };

    /// Only has to be stable and unique among this window's subclasses.
    const ID: usize = 2;

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
        use luna_window::diagnostics as ui;
        #[cfg(luna_test)]
        if msg == 0x805d
            && matches!(wparam.0, 2 | 60)
            && lparam.0 == 0x51b5
            && std::env::var_os("LUNA_TEST_WINDOW").as_deref() == Some(std::ffi::OsStr::new("background"))
            && std::env::var_os("LUNA_TEST_DIAGNOSTICS").is_some()
        {
            // Give each small task its own top-level breadcrumb, as when
            // dispatch keeps completing work without servicing a probe.
            for _ in 0..wparam.0 {
                let _activity = ui::doing(ui::Activity::TestBusy);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            return LRESULT(0);
        }
        let input = matches!(msg, WM_CHAR | WM_KEYDOWN | WM_SYSKEYDOWN | WM_IME_COMPOSITION);
        let _activity = ui::doing(if input { ui::Activity::KeyDispatch } else { ui::Activity::NativeMessage });
        let _input_time = input.then(|| {
            // SAFETY: both functions read timestamps without pointers. The
            // message clock is the low 32 bits of the system tick count.
            let age = unsafe { (GetTickCount64() as u32).wrapping_sub(GetMessageTime() as u32) };
            ui::keys::input_time(u64::from(if age <= 60_000 { age } else { 0 }) * 1000)
        });
        match msg {
            WM_ENTERSIZEMOVE | WM_ENTERMENULOOP => ui::modal(true),
            WM_EXITSIZEMOVE | WM_EXITMENULOOP => ui::modal(false),
            WM_POWERBROADCAST if matches!(wparam.0 as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => ui::resumed(),
            _ => {}
        }
        // wParam FALSE is a shutdown canceled after WM_QUERYENDSESSION, which
        // nothing here acted on.
        if let Some((why, alone)) = end_session_notice(msg, wparam.0 != 0, lparam.0 as u32) {
            // From a shutdown, Windows ends the process once this returns; from
            // Restart Manager it waits for the process to end itself, which
            // gpui's quit then does. The CLI sessions are console processes and get
            // Windows' own shutdown notice; nothing here needs to kill them.
            let first = ENDING.swap(if alone { 1 } else { 2 }, Ordering::SeqCst) == 0;
            // What the host holds is written here, once, whichever window
            // Windows tells first, and the run is marked as ended on purpose
            // only once that is done, with how it went. Killed meanwhile, the
            // next start says the run ended without closing itself, which is
            // then the truth.
            if first {
                crate::lifecycle::exiting(&drained(why));
            }
        }
        // SAFETY: passes on, unchanged, a message Windows handed this subclass.
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    unsafe extern "system" fn hook(hwnd: HWND, count: LPARAM) -> BOOL {
        // SAFETY: called back from the EnumThreadWindows below, on the thread
        // that owns `hwnd`, with `count` pointing at its `hooked`.
        unsafe {
            if SetWindowSubclass(hwnd, Some(proc_), ID, 0).as_bool() {
                *(count.0 as *mut usize) += 1;
            }
        }
        BOOL(1) // keep enumerating
    }

    let mut hooked: usize = 0;
    // SAFETY: enumerates the calling thread's own windows and subclasses them
    // from that same thread; `hooked` outlives the synchronous enumeration.
    unsafe {
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(hook), LPARAM(&mut hooked as *mut usize as isize));
    }
    if hooked == 0 {
        crate::log::warn("app", "could not hook WM_ENDSESSION on any window");
    }
}

#[cfg(not(windows))]
pub fn exit_with_session() {}

#[cfg(all(test, windows))]
mod tests {
    use super::{end_session_notice, why};
    use windows::Win32::UI::WindowsAndMessaging::{
        ENDSESSION_CLOSEAPP, ENDSESSION_CRITICAL, ENDSESSION_LOGOFF, WM_ENDSESSION, WM_QUERYENDSESSION,
    };

    #[test]
    fn session_end_requires_a_confirmed_windows_notice() {
        assert_eq!(end_session_notice(WM_QUERYENDSESSION, true, 0), None);
        assert_eq!(end_session_notice(WM_ENDSESSION, false, ENDSESSION_CLOSEAPP), None);
        assert_eq!(end_session_notice(WM_ENDSESSION, true, 0), Some(why(0)));
        assert_eq!(end_session_notice(WM_ENDSESSION, true, ENDSESSION_CLOSEAPP), Some(why(ENDSESSION_CLOSEAPP)));
    }

    /// Restart Manager closing Luna alone is told from the whole session
    /// ending: only it waits for a model ask.
    #[test]
    fn the_reason_tells_restart_manager_from_the_session_ending() {
        assert!(why(ENDSESSION_CLOSEAPP).1);
        assert!(why(ENDSESSION_CLOSEAPP).0.contains("Restart Manager"));
        for whole in [0, ENDSESSION_LOGOFF, ENDSESSION_CRITICAL, ENDSESSION_LOGOFF | ENDSESSION_CRITICAL] {
            assert!(!why(whole).1, "{whole:#x}");
        }
        assert!(why(ENDSESSION_LOGOFF).0.contains("signing the user out"));
    }
}
