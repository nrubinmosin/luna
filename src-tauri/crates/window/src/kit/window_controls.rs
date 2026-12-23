//! The window's own controls, and the one place that decides which a
//! platform gets. macOS draws native traffic lights to the left. Windows
//! and Linux get minimize, maximize (restore, once maximized) and close
//! at the right, with a rounded tonal step under the pointer.

use super::paint::R_WELL;
use crate::glow::{Look, drawn};
use crate::scale::u;
use crate::theme::{Palette, gb};
use gpui::{Div, ElementId, Hsla, InteractiveElement, ParentElement, Stateful, Styled, div, rgb};

/// One of the window's controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Minimize,
    Maximize,
    Close,
}

/// Whether to leave the controls to the platform's title bar.
pub const fn native_controls() -> bool {
    cfg!(target_os = "macos")
}

/// A button's width: its face and a gap, which the hit target fills to the
/// bar's top and bottom edges.
const WIDTH: f32 = 32.;
/// The soft face's size.
const FACE_W: f32 = 30.;
const FACE_H: f32 = 22.;

/// One control's button (the caller gives it its click and its hit-test
/// area): `maximized` shows the restore glyph where maximize would be. A
/// tonal step under the pointer and a deeper one held, close in the red
/// accent.
pub fn control(id: &'static str, p: &Palette, which: Control, maximized: bool) -> Stateful<Div> {
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    let (back, held, lit) = if which == Control::Close {
        (c(gb::NEUTRAL_RED), c(gb::FADED_RED), p.sel_fg)
    } else {
        (p.raise, c(if p.dark { gb::DARK3 } else { gb::LIGHT3 }), p.text)
    };
    let look = Look::Control { which, maximized, fg: p.text_dim, lit, back, held };
    div()
        .id(ElementId::Name(id.into()))
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(u(WIDTH))
        .h_full()
        .child(div().relative().w(u(FACE_W)).h(u(FACE_H)).child(drawn(look, u(R_WELL)).hover()))
}
