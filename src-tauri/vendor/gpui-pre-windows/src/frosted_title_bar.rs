//! luna patch: apply a desktop backdrop only while the user and Windows
//! allow it. All window and renderer work runs on the window thread.

use std::cell::{Cell, RefCell};

use gpui_util::ResultExt;
use windows::{
    Foundation::TypedEventHandler,
    UI::ViewManagement::UISettings,
    Win32::{
        Foundation::{HANDLE, HWND},
        Graphics::Dwm::*,
        System::{
            Power::{
                GetSystemPowerStatus, HPOWERNOTIFY, RegisterPowerSettingNotification,
                SYSTEM_POWER_STATUS, UnregisterPowerSettingNotification,
            },
            RemoteDesktop::*,
            SystemServices::GUID_POWER_SAVING_STATUS,
        },
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::*,
        },
    },
    core::PWSTR,
};

use crate::window::{WindowsWindowInner, window_from_hwnd};

pub(crate) const WM_REFRESH_FROSTED_TITLE_BAR: u32 = WM_APP + 0x4D;

pub fn supports_frosted_title_bar() -> bool {
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        let mut version = unsafe { std::mem::zeroed() };
        let status = unsafe { windows::Wdk::System::SystemServices::RtlGetVersion(&mut version) };
        status.is_ok() && version.dwBuildNumber >= 22621
    })
}

/// Set the title bar's bottom edge in physical client pixels, or zero to
/// restore the opaque window.
///
/// # Safety
///
/// `hwnd` must be a live window from this GPUI backend, on the calling thread.
pub unsafe fn set_frosted_title_bar(hwnd: HWND, height: u32) {
    if let Some(window) = window_from_hwnd(hwnd) {
        window.state.renderer.borrow_mut().request_frosted_height(height);
        let requested = height > 0;
        if window.state.frosted_title_bar.requested.replace(requested) != requested {
            // DWM may dispatch messages. Defer the backdrop change until
            // GPUI has finished painting and presenting this frame.
            post_refresh(hwnd);
        }
    }
}

/// Whether the window is using the frosted title bar.
///
/// # Safety
///
/// `hwnd` must be a live window from this GPUI backend, on the calling thread.
pub unsafe fn frosted_title_bar_active(hwnd: HWND) -> bool {
    window_from_hwnd(hwnd).is_some_and(|window| {
        window.state.renderer.borrow().frosted_title_bar_active()
    })
}

fn post_refresh(hwnd: HWND) {
    unsafe {
        PostMessageW(
            Some(hwnd),
            WM_REFRESH_FROSTED_TITLE_BAR,
            Default::default(),
            Default::default(),
        )
    }
    .log_err();
}

#[derive(Default)]
pub(crate) struct FrostedTitleBar {
    requested: Cell<bool>,
    active: Cell<bool>,
    watch: RefCell<Option<Watch>>,
    pending_refresh: Cell<(bool, bool)>,
}

impl FrostedTitleBar {
    pub(crate) fn stop_watching(&self) {
        self.requested.set(false);
        if let Ok(mut watch) = self.watch.try_borrow_mut() {
            watch.take();
        }
    }
}

impl WindowsWindowInner {
    pub(crate) fn refresh_frosted_title_bar(
        &self,
        hwnd: HWND,
        reapply_backdrop: bool,
        session_changed: bool,
    ) {
        let state = &self.state.frosted_title_bar;
        // A posted retry carries neither flag. Retain them across a reentrant
        // call so it can still reapply the backdrop or invalidate the session.
        let (pending_backdrop, pending_session) = state.pending_refresh.get();
        state.pending_refresh.set((
            reapply_backdrop || pending_backdrop,
            session_changed || pending_session,
        ));
        // DWM may dispatch messages while changing the frame.
        let Ok(mut watch) = state.watch.try_borrow_mut() else {
            post_refresh(hwnd);
            return;
        };
        let requested = state.requested.get();
        if !requested && !state.active.get() {
            state.pending_refresh.take();
            watch.take();
            return;
        }
        let Ok(renderer) = self.state.renderer.try_borrow_mut() else {
            post_refresh(hwnd);
            return;
        };
        let (reapply_backdrop, session_changed) = state.pending_refresh.take();
        let supports_composition = renderer.supports_frosted_title_bar();
        drop(renderer);
        if !requested || !supports_composition {
            watch.take();
        } else if watch.is_none() && supports_frosted_title_bar() {
            *watch = Watch::new(hwnd).log_err();
        } else if session_changed && let Some(watch) = watch.as_mut() {
            watch.local = local_session();
        }
        let allowed = watch.as_ref().is_some_and(Watch::allows_glass);
        let active = if allowed && (reapply_backdrop || !state.active.get()) {
            set_backdrop(hwnd, true).log_err().is_some()
        } else {
            allowed
        };
        if !active && (state.active.get() || allowed) {
            set_backdrop(hwnd, false).log_err();
        }
        if state.active.replace(active) != active || reapply_backdrop {
            self.state.renderer.borrow_mut().allow_frosted_title_bar(active);
            self.state.force_render_pending.set(true);
            crate::window::request_frame_on_vsync(hwnd);
        }
    }
}

struct Watch {
    hwnd: HWND,
    settings: UISettings,
    effects: Option<i64>,
    power: Option<HPOWERNOTIFY>,
    session: bool,
    local: bool,
}

impl Watch {
    fn new(hwnd: HWND) -> windows::core::Result<Self> {
        let mut watch =
            Self { hwnd, settings: UISettings::new()?, effects: None, power: None, session: false, local: local_session() };
        let address = hwnd.0 as isize;
        watch.effects = Some(watch.settings.AdvancedEffectsEnabledChanged(
            &TypedEventHandler::new(move |_, _| {
                post_refresh(HWND(address as _));
                Ok(())
            }),
        )?);
        watch.power = Some(unsafe {
            RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &GUID_POWER_SAVING_STATUS,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )?
        });
        unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)? };
        watch.session = true;
        Ok(watch)
    }

    fn allows_glass(&self) -> bool {
        let mut contrast =
            HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
        let mut power = SYSTEM_POWER_STATUS::default();
        let normal_contrast = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                Some((&raw mut contrast).cast()),
                Default::default(),
            )
        }
        .is_ok()
            && !contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
        let full_power =
            unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.SystemStatusFlag == 0;
        allows_glass(
            normal_contrast,
            full_power,
            self.local,
            self.settings.AdvancedEffectsEnabled().is_ok_and(|enabled| enabled),
        )
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(effects) = self.effects {
            self.settings.RemoveAdvancedEffectsEnabledChanged(effects).log_err();
        }
        if let Some(power) = self.power {
            unsafe { UnregisterPowerSettingNotification(power) }.log_err();
        }
        if self.session {
            unsafe { WTSUnRegisterSessionNotification(self.hwnd) }.log_err();
        }
    }
}

fn local_session() -> bool {
    // SM_REMOTESESSION can be false in an RDP session using RemoteFX.
    unsafe {
        if GetSystemMetrics(SM_REMOTESESSION) != 0 {
            return false;
        }
        let mut protocol = PWSTR::null();
        let mut bytes = 0;
        if WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSClientProtocolType,
            &mut protocol,
            &mut bytes,
        )
        .is_err()
        {
            return false;
        }
        let local = !protocol.is_null() && bytes >= size_of::<u16>() as u32 && *protocol.0 == 0;
        WTSFreeMemory(protocol.0.cast());
        local
    }
}

fn allows_glass(normal_contrast: bool, full_power: bool, local: bool, transparency: bool) -> bool {
    normal_contrast && full_power && local && transparency
}

fn set_backdrop(hwnd: HWND, enabled: bool) -> windows::core::Result<()> {
    // Keep the frame unextended so DWM does not draw caption buttons under Luna's.
    let style = if enabled { DWMSBT_TRANSIENTWINDOW } else { DWMSBT_AUTO };
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&raw const style).cast(),
            size_of_val(&style) as u32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frosted_title_bar_requires_every_policy_to_allow_it() {
        for flags in 0..16 {
            assert_eq!(
                allows_glass(flags & 1 != 0, flags & 2 != 0, flags & 4 != 0, flags & 8 != 0),
                flags == 15
            );
        }
    }
}
