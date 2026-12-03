//! Read the system's animation preference and notify GPUI through its
//! mailbox when the desktop says it may have changed.

#[cfg(target_os = "macos")]
pub(super) fn reduced() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(target_os = "macos")]
pub(super) fn watch(_: &dyn super::Parent) {
    use objc2_app_kit::{NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification};

    let workspace = NSWorkspace::sharedWorkspace();
    let center = workspace.notificationCenter();
    let block = block2::RcBlock::new(|_| {
        super::request(super::Request::RefreshMotion);
    });
    // SAFETY: the name is AppKit's static notification name. The block
    // captures nothing and just posts to the thread-safe mailbox. The center
    // retains the observer for the app's one main window, until process exit.
    unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
            None,
            None,
            &block,
        );
    }
}

#[cfg(windows)]
pub(super) use win::{reduced, watch};

#[cfg(windows)]
mod win {
    use raw_window_handle::RawWindowHandle;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SPI_SETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_NCDESTROY,
        WM_SETTINGCHANGE,
    };

    const ID: usize = 0x4D;

    pub(in super::super) fn reduced() -> bool {
        animations_enabled().is_ok_and(|enabled| !enabled)
    }

    fn animations_enabled() -> windows::core::Result<bool> {
        let mut enabled = BOOL(1);
        // SAFETY: this SPI query writes a BOOL into the supplied storage.
        unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&mut enabled as *mut BOOL).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
        }
        Ok(enabled.as_bool())
    }

    pub(in super::super) fn watch(parent: &dyn super::super::Parent) {
        let Ok(handle) = parent.window_handle() else { return };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else { return };
        let hwnd = HWND(handle.hwnd.get() as _);
        // SAFETY: the calling thread owns the live window; the subclass
        // stores no pointer and removes itself as the window is destroyed.
        if !unsafe { SetWindowSubclass(hwnd, Some(proc_), ID, 0) }.as_bool() {
            crate::log::warn("window", "could not watch the Windows animation preference");
        }
    }

    fn setting_changed(msg: u32, wparam: WPARAM) -> bool {
        // Some setting broadcasts name an area rather than an SPI action.
        // Re-read on those too, without dereferencing their lParam.
        msg == WM_SETTINGCHANGE && (wparam.0 == SPI_SETCLIENTAREAANIMATION.0 as usize || wparam.0 == 0)
    }

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
        if setting_changed(msg, wparam) {
            super::super::request(super::super::Request::RefreshMotion);
        }
        // SAFETY: Windows called this subclass with a live HWND. Forward
        // the original message, including WM_NCDESTROY, to the next proc.
        unsafe {
            if msg == WM_NCDESTROY {
                let _ = RemoveWindowSubclass(hwnd, Some(proc_), ID);
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn windows_motion_reads_the_client_area_setting() {
            animations_enabled().expect("SPI_GETCLIENTAREAANIMATION");
        }

        #[test]
        fn windows_motion_refreshes_for_setting_changes() {
            assert!(setting_changed(WM_SETTINGCHANGE, WPARAM(SPI_SETCLIENTAREAANIMATION.0 as usize)));
            assert!(setting_changed(WM_SETTINGCHANGE, WPARAM(0)));
            assert!(!setting_changed(WM_SETTINGCHANGE, WPARAM(1)));
            assert!(!setting_changed(WM_NCDESTROY, WPARAM(0)));
        }
    }
}
