//! The window's own controls, and the one place that decides which a
//! platform gets. macOS draws native traffic lights to the left. Windows
//! and Linux get minimize, maximize (restore, once maximized) and close
//! at the right, with a rounded tonal step under the pointer.

use super::paint::R_WELL;
use crate::glow::{Look, drawn};
use crate::scale::u;
use crate::theme::{Palette, gb};
use gpui::{Div, Edges, ElementId, Hsla, InteractiveElement, ParentElement, Pixels, Stateful, Styled, div, rgb};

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

/// What lies between the last button and the window's top right corner.
#[derive(Clone, Copy, Debug)]
pub struct Corner {
    pub top: Pixels,
    pub right: Pixels,
    /// The bar's height, which the button fills.
    pub bar: Pixels,
}

/// One control's button (the caller gives it its click and its hit-test
/// area): `maximized` shows the restore glyph where maximize would be. A
/// tonal step under the pointer and a deeper one held, close in the red
/// accent. With a `corner` it answers up to that, its face where it was.
pub fn control(id: &'static str, p: &Palette, which: Control, maximized: bool, corner: Option<Corner>) -> Stateful<Div> {
    let c = |hex: u32| -> Hsla { rgb(hex).into() };
    let (back, held, lit) = if which == Control::Close {
        (c(gb::NEUTRAL_RED), c(gb::FADED_RED), p.sel_fg)
    } else {
        (p.raise, c(if p.dark { gb::DARK3 } else { gb::LIGHT3 }), p.text)
    };
    let look = Look::Control { which, maximized, fg: p.text_dim, lit, back, held };
    // The face lights wherever the button answers, not on itself alone.
    let reach = corner.map_or_else(Edges::default, |c| {
        let (side, above) = (u(WIDTH - FACE_W) / 2., (c.bar - u(FACE_H)) / 2.);
        Edges { top: above + c.top, right: side + c.right, bottom: above, left: side }
    });
    let button = div()
        .id(ElementId::Name(id.into()))
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(u(WIDTH))
        .h_full()
        .child(div().relative().w(u(FACE_W)).h(u(FACE_H)).child(drawn(look, u(R_WELL)).hover().reach(reach)));
    match corner {
        // Larger by what it reaches over, which its margins take back.
        Some(c) => button.w(u(WIDTH) + c.right).pr(c.right).mr(-c.right).h(c.bar + c.top).pt(c.top).mt(-c.top),
        None => button,
    }
}
