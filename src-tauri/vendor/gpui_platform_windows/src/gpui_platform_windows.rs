#![cfg(target_os = "windows")]

mod clipboard;
mod destination_list;
mod dialog;
mod direct_manipulation;
mod direct_write;
mod dispatcher;
mod display;
mod events;
mod graphics;
mod keyboard;
mod platform;
// luna patch (7).
mod put_off;
// luna patch (8).
mod refused;
mod system_notifications;
mod system_settings;
mod util;
mod vsync;
mod window;
mod wrapper;

pub(crate) use clipboard::*;
pub(crate) use destination_list::*;
pub(crate) use direct_write::*;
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
// luna patch: the switch for unattended windows (window.rs).
pub use window::set_unattended_windows;
// luna patch (6): the renderer's optional observer of draws and presents.
#[cfg(feature = "d3d11")]
pub use gpui_renderer_d3d11::observe_draws;
// luna patch (7): what a window tells of frames put off.
pub use put_off::observe_frames_put_off;

pub(crate) use windows::Win32::Foundation::HWND;
