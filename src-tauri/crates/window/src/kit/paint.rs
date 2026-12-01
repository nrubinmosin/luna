//! The kit's tokens: sizes, rounding, the gloss and glass every face is
//! drawn with, and the shadows. A component takes its look from here alone,
//! so one change here changes it everywhere.

use crate::scale::u;
use crate::theme::Palette;
use gpui::{Background, BoxShadow, Div, Hsla, Pixels, Styled, div, hsla, linear_color_stop, linear_gradient, point, px, relative, rgb};

/// A control's height: a button, a segment, a field, a menu's line.
pub const H: f32 = 20.;
/// A small control's: a button in a row, a badge.
pub const H_SMALL: f32 = 16.;
/// A control's rounding.
pub const R: f32 = 5.;
/// A badge's.
pub const R_SMALL: f32 = 3.;
/// A window's inside the window: a panel, a dialog, a menu, a pane.
pub const R_FRAME: f32 = 7.;

/// `c` lighter (`dl` > 0) or darker by `dl` of lightness.
pub fn shade(c: Hsla, dl: f32) -> Hsla {
    hsla(c.h, c.s, (c.l + dl).clamp(0., 1.), c.a)
}

/// A face lit from above: `c` a shade lighter at the top, a shade darker at
/// the bottom. `glass` lays the shine over it.
pub fn gloss(c: Hsla) -> Background {
    linear_gradient(180., linear_color_stop(shade(c, 0.04), 0.), linear_color_stop(shade(c, -0.08), 1.))
}

/// A bar's ground (the title bar, a pane's, a frame's head, a selected
/// row): `c` lit from above, as gloss is, less steeply.
pub fn bar(c: Hsla) -> Background {
    linear_gradient(180., linear_color_stop(shade(c, 0.05), 0.), linear_color_stop(c, 1.))
}

/// How much shine a face's glass has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shine {
    /// A colored face: the gel, a status, the red.
    Strong,
    /// A plain one.
    Soft,
}

/// The outline a face has, which its glass follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Rounded by this much at each corner, or only on the left or right
    /// of a joined row.
    Rounded { radius: Pixels, left: bool, right: bool },
    /// Round ends: a capsule or a dot, of this height.
    Capsule(Pixels),
}

impl Shape {
    pub fn rounded(radius: Pixels) -> Shape {
        Shape::Rounded { radius, left: true, right: true }
    }
}

/// The glass on a glossy face: its upper half washed with white, fading
/// down to where the face's own color shows, as an Aqua button's is. It
/// keeps inside the face's outline: a capsule's glass is a capsule of its
/// own, inset from the round ends, so nothing of it shows past them. Put it
/// in first, before the label; the face must be `relative`.
pub fn glass(p: &Palette, shine: Shine, shape: Shape) -> Div {
    let (top, bottom) = match (shine, p.dark) {
        (Shine::Strong, _) => (0.55, 0.12),
        (Shine::Soft, false) => (0.75, 0.2),
        (Shine::Soft, true) => (0.16, 0.03),
    };
    let wash = linear_gradient(180., linear_color_stop(hsla(0., 0., 1., top), 0.), linear_color_stop(hsla(0., 0., 1., bottom), 1.));
    let d = div().absolute().top(px(1.)).h(relative(0.48)).bg(wash);
    match shape {
        Shape::Capsule(h) => {
            let inset = (h * 0.25).max(px(2.));
            d.left(inset).right(inset).rounded_full()
        }
        Shape::Rounded { radius, left, right } => {
            let r = (radius - px(1.)).max(px(0.));
            let d = d.left(px(1.)).right(px(1.)).rounded_b(px(1.));
            let d = if left { d.rounded_tl(r) } else { d };
            if right { d.rounded_tr(r) } else { d }
        }
    }
}

/// Text on a control that cannot be used now: grayed, in Gruvbox's grays.
pub fn disabled_text(p: &Palette) -> Hsla {
    rgb(if p.dark { 0x7c6f64 } else { 0x928374 }).into()
}

/// The small shadow a raised control casts.
pub fn lifted() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.3),
        offset: point(px(0.), px(1.)),
        blur_radius: px(1.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// The shadow a window inside the window casts: a dialog, a panel, a menu.
pub fn cast() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.45),
        offset: point(px(0.), px(6.)),
        blur_radius: px(18.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// The shade a control pressed in, or a well, holds inside its edge.
pub fn sunk() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.35),
        offset: point(px(0.), px(1.)),
        blur_radius: px(2.),
        spread_radius: px(0.),
        inset: true,
    }]
}

/// The rounding of a control, at the window's scale.
pub fn r() -> Pixels {
    u(R)
}
