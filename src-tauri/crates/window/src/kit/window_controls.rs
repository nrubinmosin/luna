//! The window's own controls, and the one place that decides which a
//! platform gets. macOS draws native traffic lights to the left. Windows
//! and Linux get minimize, maximize (restore, once maximized) and close
//! at the right, with a rounded tonal step under the pointer.

use super::paint::{Gel, r};
use crate::glow::wash;
use crate::scale::u;
use crate::theme::Palette;
use gpui::{Div, ElementId, FontWeight, Hsla, InteractiveElement, ParentElement, SharedString, Stateful, Styled, div};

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

/// A button's width, with room round its soft face for a hit target that
/// reaches the bar's top and bottom edges.
const WIDTH: f32 = 34.;
/// The soft face's size.
const FACE_W: f32 = 28.;
const FACE_H: f32 = 22.;
/// The glyph's box.
const GLYPH: f32 = 12.;

/// One control's button (the caller gives it its click and its hit-test
/// area): `maximized` shows the restore glyph where maximize would be.
pub fn control(id: &'static str, p: &Palette, which: Control, maximized: bool) -> Stateful<Div> {
    let group: SharedString = format!("window-control-{id}").into();
    let danger = which == Control::Close;
    let (back, hover_fg): (Hsla, Hsla) = if danger {
        let g = Gel::danger(p);
        (g.c2, g.text)
    } else {
        (p.raise, p.text)
    };
    let fg = p.title_fg;
    let glyph = glyph(which, maximized, fg, hover_fg, group.clone());
    div().id(ElementId::Name(id.into())).relative().flex_none().flex().items_center().justify_center().w(u(WIDTH)).h_full().child(
        div()
            .group(group)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w(u(FACE_W))
            .h(u(FACE_H))
            .rounded(r())
            .child(wash(back, r()))
            .child(glyph),
    )
}

/// The glyph, `fg` at rest and `hover` while the pointer is over `group`.
fn glyph(which: Control, maximized: bool, fg: Hsla, hover: Hsla, group: SharedString) -> Div {
    let line = u(1.75);
    let size = u(GLYPH);
    let area = div().relative().flex_none().w(size).h(size);
    match (which, maximized) {
        (Control::Minimize, _) => div().relative().w(size).h(line).bg(fg).group_hover(group, move |s| s.bg(hover)),
        (Control::Maximize, false) => area.border(line).border_color(fg).rounded(u(1.5)).group_hover(group, move |s| s.border_color(hover)),
        (Control::Maximize, true) => {
            let inner = u(GLYPH - 3.);
            let back = div()
                .absolute()
                .top_0()
                .right_0()
                .w(inner)
                .h(inner)
                .border_t(line)
                .border_r(line)
                .border_color(fg)
                .rounded_tr(u(1.5))
                .group_hover(group.clone(), move |s| s.border_color(hover));
            let front = div()
                .absolute()
                .bottom_0()
                .left_0()
                .w(inner)
                .h(inner)
                .border(line)
                .border_color(fg)
                .rounded(u(1.5))
                .group_hover(group, move |s| s.border_color(hover));
            area.child(back).child(front)
        }
        (Control::Close, _) => area
            .flex()
            .items_center()
            .justify_center()
            .text_size(u(19.))
            .line_height(u(14.))
            .font_weight(FontWeight::NORMAL)
            .text_color(fg)
            .group_hover(group, move |s| s.text_color(hover))
            .child("×"),
    }
}
