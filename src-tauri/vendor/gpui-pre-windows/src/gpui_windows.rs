#![cfg(target_os = "windows")]

mod clipboard;
// luna patch (7): expose an optional draw observer.
mod diagnostics;
mod destination_list;
mod dialog;
mod direct_manipulation;
mod direct_write;
mod directx_atlas;
mod directx_devices;
mod directx_renderer;
mod dispatcher;
mod display;
mod events;
// luna patch: Windows policy and backdrop state for the optional title bar.
mod frosted_title_bar;
mod keyboard;
mod platform;
mod system_notifications;
mod system_settings;
mod util;
mod vsync;
mod window;
mod wrapper;

pub(crate) use clipboard::*;
pub(crate) use destination_list::*;
pub(crate) use direct_write::*;
pub(crate) use directx_atlas::*;
pub(crate) use directx_devices::*;
pub(crate) use directx_renderer::*;
pub(crate) use dispatcher::*;
pub(crate) use display::*;
pub(crate) use events::*;
pub(crate) use keyboard::*;
pub(crate) use platform::*;
pub(crate) use system_notifications::*;
pub(crate) use system_settings::*;
pub(crate) use util::*;
pub(crate) use vsync::*;
pub(crate) use window::*;
pub(crate) use wrapper::*;

pub use platform::WindowsPlatform;
pub use diagnostics::observe_draws;
// luna patch: the switch for unattended windows (window.rs).
pub use window::set_unattended_windows;
// luna patch: title bar entry points for the native window.
pub use directx_renderer::mark_frosted_title_bar;
pub use frosted_title_bar::{frosted_title_bar_active, set_frosted_title_bar, supports_frosted_title_bar};

pub(crate) use windows::Win32::Foundation::HWND;
