//! The kit's tokens: sizes, the radius ladder, the Aqua gel every lozenge
//! is drawn from, and the shadows. A component takes its look from here
//! alone, so one change here changes it everywhere.
//!
//! The gel is the recipe the mockups' kit.css calls "the Aqua lozenge": a
//! body that is deep at its top edge, steps to a deeper band at the half
//! and lightens toward the bottom; a white gloss over the top half; a soft
//! caustic pooling inside the bottom edge; a rim a shade darker than the
//! body; a tight drop shadow and one tinted with the gel's own color.
//! glow.rs paints it (and eases it under the pointer); this says what
//! colors it is made of.

use crate::scale::u;
use crate::theme::{Palette, gb};
use gpui::{
    Background, BoxShadow, Div, Hsla, ParentElement, Pixels, Styled, div, hsla, linear_color_stop, linear_gradient, point, px, rgb,
};

/// A control's height: a button, a field, a menu's line.
pub const H: f32 = 22.;
/// A small control's: a button in a row, a badge.
pub const H_SMALL: f32 = 16.;
/// A control's rounding, and a selection bar's.
pub const R: f32 = 5.;
/// A badge's.
pub const R_SMALL: f32 = 4.;
/// An inner well's, a row's, a header's: the step under a card's.
pub const R_WELL: f32 = 6.;
/// A menu's and a tooltip's.
pub const R_MENU: f32 = 8.;
/// A pane's and a card's.
pub const R_CARD: f32 = 10.;
/// A region's: a dialog, a panel, a sheet.
pub const R_FRAME: f32 = 14.;

/// `a` and `b` mixed in sRGB, `t` of the way to `b` (CSS's `color-mix`).
pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let l = |x: f32, y: f32| x + (y - x) * t;
    gpui::Rgba { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) }.into()
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn black() -> Hsla {
    hsla(0., 0., 0., 1.)
}

fn white() -> Hsla {
    hsla(0., 0., 1., 1.)
}

/// A vertical gradient from `top` at `t0` to `bottom` at `t1` (fractions of
/// the height); flat outside them.
pub fn vgrad(top: Hsla, t0: f32, bottom: Hsla, t1: f32) -> Background {
    linear_gradient(180., linear_color_stop(top, t0), linear_color_stop(bottom, t1))
}

/// The colors and gloss of one Aqua lozenge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gel {
    /// The body, top edge to bottom: deep at the edge, the body, a step to
    /// a deeper band at the half, the light bottom.
    pub c1: Hsla,
    pub c2: Hsla,
    pub c2s: Hsla,
    pub c3: Hsla,
    /// One shade darker than the body, opaque.
    pub rim: Hsla,
    pub text: Hsla,
    /// The gloss's white at its top, how much of that is left at its lower
    /// edge, and how much of the face's height it covers.
    pub sp: f32,
    pub gf: f32,
    pub gh: f32,
    /// The caustic pooled inside the bottom.
    pub gl: f32,
}

impl Gel {
    /// Bright bodies carry dark text and a tall gloss; deep bodies carry
    /// light text and a short, faint gloss that ends above the text.
    fn new(c1: Hsla, c2: Hsla, c2s: Option<Hsla>, c3: Hsla, rim: Hsla, text: Hsla, bright: bool) -> Gel {
        let (sp, gh, gf) = if bright { (0.8, 0.5, 0.3) } else { (0.36, 0.3, 0.1) };
        Gel { c1, c2, c2s: c2s.unwrap_or_else(|| mix(c2, black(), 0.12)), c3, rim, text, sp, gf, gh, gl: 0.45 }
    }

    /// The plain control: gray in Gruvbox's grays, lighter and darker by
    /// theme so it steps off the card and the region round it.
    pub fn neutral(p: &Palette) -> Gel {
        if p.dark {
            let mut g = Gel::new(c(gb::DARK3), c(gb::DARK2), None, c(gb::DARK4), c(gb::DARK3), p.text, false);
            g.sp = 0.34;
            g
        } else {
            let mut g = Gel::new(c(gb::LIGHT4), c(gb::LIGHT3), None, c(gb::LIGHT2), c(gb::DARK4), p.text, true);
            g.sp = 0.85;
            g
        }
    }

    /// Luna's own: the main action, what is on, selected. Blue is Luna's
    /// alone: no provider uses it.
    pub fn primary(p: &Palette) -> Gel {
        let blue = c(gb::FADED_BLUE);
        Gel::new(mix(blue, black(), 0.28), blue, None, c(gb::BRIGHT_BLUE), c(gb::DARK0_H), p.sel_fg, false)
    }

    /// What destroys.
    pub fn danger(p: &Palette) -> Gel {
        Gel::new(c(gb::FADED_RED), c(gb::NEUTRAL_RED), None, c(gb::BRIGHT_RED), c(gb::DARK0_H), p.sel_fg, false)
    }

    /// Bright fills: dark text, the body deep at the top, stepping to the
    /// body's own color at the half.
    fn bright(deep: u32, body: u32, rim: u32, text: Hsla) -> Gel {
        Gel::new(c(deep), c(body), Some(c(deep)), mix(c(body), white(), 0.28), c(rim), text, true)
    }

    pub fn ok(p: &Palette) -> Gel {
        Gel::bright(gb::NEUTRAL_GREEN, gb::BRIGHT_GREEN, gb::FADED_GREEN, p.on_status)
    }

    pub fn attention(p: &Palette) -> Gel {
        Gel::bright(gb::NEUTRAL_YELLOW, gb::BRIGHT_YELLOW, gb::FADED_YELLOW, p.on_status)
    }

    pub fn info(p: &Palette) -> Gel {
        Gel::bright(gb::NEUTRAL_AQUA, gb::BRIGHT_AQUA, gb::FADED_AQUA, p.on_status)
    }

    /// Failed: a deep body with light text, as the danger gel is.
    pub fn error(p: &Palette) -> Gel {
        Gel::new(c(gb::FADED_RED), c(gb::NEUTRAL_RED), None, c(gb::BRIGHT_RED), c(gb::FADED_RED), p.sel_fg, false)
    }

    /// Claude Code: the orange gel.
    #[cfg_attr(not(feature = "shots"), allow(dead_code))]
    pub fn claude(p: &Palette) -> Gel {
        let o = c(gb::BRIGHT_ORANGE);
        Gel::new(c(gb::NEUTRAL_ORANGE), o, Some(mix(o, black(), 0.14)), mix(o, white(), 0.28), c(gb::FADED_ORANGE), p.on_status, true)
    }

    /// Codex: a neutral gray gel, whatever the theme; blue is Luna's.
    #[cfg_attr(not(feature = "shots"), allow(dead_code))]
    pub fn codex(p: &Palette) -> Gel {
        Gel::new(c(gb::GRAY), c(gb::LIGHT3), Some(c(gb::LIGHT4)), c(gb::LIGHT2), c(gb::DARK4), p.on_status, true)
    }

    /// The signed-out pill's saturate(.35), mixed in sRGB as in the mockup.
    pub fn muted(mut self) -> Self {
        for color in [&mut self.c1, &mut self.c2, &mut self.c2s, &mut self.c3, &mut self.rim] {
            let rgb = color.to_rgb();
            let gray = 0.213 * rgb.r + 0.715 * rgb.g + 0.072 * rgb.b;
            *color = mix(*color, gpui::Rgba { r: gray, g: gray, b: gray, a: rgb.a }.into(), 0.65);
        }
        self
    }

    /// The gel of a fill `p` names, with its own text (the status colors
    /// and the red).
    pub fn of_fill(p: &Palette, fill: Hsla) -> Gel {
        let same = |a: Hsla, b: Hsla| a.to_rgb() == b.to_rgb();
        if same(fill, p.ok) {
            Gel::ok(p)
        } else if same(fill, p.attention) {
            Gel::attention(p)
        } else if same(fill, p.info) {
            Gel::info(p)
        } else if same(fill, p.error) {
            Gel::error(p)
        } else if same(fill, p.sel_bg) {
            Gel::primary(p)
        } else {
            Gel::neutral(p)
        }
    }
}

/// The list selection bar's two blues, top and bottom, or its grays while
/// the window is not the active one (Snow Leopard's source list).
pub fn selection(p: &Palette) -> (Hsla, Hsla, Hsla) {
    match (p.active, p.dark) {
        (true, _) => (c(gb::NEUTRAL_BLUE), c(gb::FADED_BLUE), p.sel_fg),
        (false, true) => (c(gb::DARK3), c(gb::DARK2), p.sel_fg),
        (false, false) => (c(gb::LIGHT3), c(gb::LIGHT4), c(gb::DARK0_H)),
    }
}

/// The text of what is chosen, lit or gray.
pub fn selected_text(p: &Palette) -> Hsla {
    selection(p).2
}

/// Text on a control that cannot be used now: grayed, in Gruvbox's grays.
pub fn disabled_text(p: &Palette) -> Hsla {
    c(if p.dark { gb::DARK4 } else { gb::GRAY })
}

/// A face lit from above: `c` a shade lighter at the top, `c` itself at the
/// bottom. A notice's ground.
pub fn bar(c: Hsla) -> Background {
    vgrad(mix(c, white(), 0.08), 0., c, 1.)
}

/// The selection bar's gradient as a ground: a pane's active bar.
pub fn selection_bg(p: &Palette) -> Background {
    let (top, bottom, _) = selection(p);
    vgrad(top, 0., bottom, 1.)
}

/// A head's ground: the title bar, a frame's or a pane's head, the status
/// bar, as the mockups' `--barg`: the card's tone fading to the ground's.
pub fn head(p: &Palette) -> Background {
    vgrad(p.surface, 0., if p.dark { p.ground } else { p.board }, 1.)
}

/// A menu's ground: bg1 in the dark theme, bg0 in the light.
pub fn menu_ground(p: &Palette) -> Hsla {
    if p.dark { c(gb::DARK1) } else { p.surface }
}

/// The menu's hover gradient stops and its text, including for destructive items.
pub fn menu_highlight(p: &Palette) -> (Hsla, Hsla, Hsla) {
    let bottom = c(gb::FADED_BLUE);
    let top = mix(bottom, c(gb::NEUTRAL_BLUE), 0.4);
    (top, bottom, p.sel_fg)
}

/// A red with enough contrast for text on the menu's ground.
pub fn menu_danger_text(p: &Palette) -> Hsla {
    if p.dark { mix(c(gb::BRIGHT_RED), c(gb::LIGHT0), 0.35) } else { c(gb::NEUTRAL_RED) }
}

/// What dims the window under a dialog.
pub fn scrim(p: &Palette) -> Hsla {
    if p.dark { c(gb::DARK0_H).opacity(0.62) } else { c(gb::DARK1).opacity(0.38) }
}

/// The shade and light the mockups' surfaces cast, by theme.
struct Light {
    /// Highlight along a card's top edge.
    hi: Hsla,
    /// A shadow close to a surface, and a deeper one.
    sh1: Hsla,
    sh2: Hsla,
    /// The soft ring round a well.
    wr: Hsla,
    /// A fade line's color.
    fade: Hsla,
}

fn light(p: &Palette) -> Light {
    if p.dark {
        Light {
            hi: c(gb::LIGHT0).opacity(0.17),
            sh1: black().opacity(0.30),
            sh2: black().opacity(0.52),
            wr: hsla(0., 0., 0., 0.),
            fade: c(gb::LIGHT0).opacity(0.17),
        }
    } else {
        Light {
            hi: white().opacity(0.85),
            sh1: c(gb::DARK1).opacity(0.22),
            sh2: c(gb::DARK1).opacity(0.42),
            wr: c(gb::DARK4).opacity(0.55),
            fade: c(gb::DARK1).opacity(0.28),
        }
    }
}

fn shadow(x: f32, y: f32, blur: f32, spread: f32, color: Hsla, inset: bool) -> BoxShadow {
    BoxShadow { color, offset: point(u(x), u(y)), blur_radius: u(blur), spread_radius: u(spread), inset }
}

/// A source list's surface, lifted further while it opens across the board.
pub fn source_list_shadow(p: &Palette, reveal: f32) -> Vec<BoxShadow> {
    let l = light(p);
    vec![
        shadow(0., 1., 0., 0., l.hi, true),
        shadow(0., 1. + reveal, 2. + 4. * reveal, 0., l.sh1, false),
        shadow(0., 14. * reveal, 30. * reveal, 0., l.sh2.opacity(reveal), false),
    ]
}

/// A card or a pane lifted off its region: a highlight along its top edge,
/// a close shadow and a long soft one.
pub fn card_shadow(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    if p.dark {
        vec![shadow(0., 1., 2., 0., l.sh1, false), shadow(0., 8., 18., -10., l.sh2, false), shadow(0., 1., 0., 0., l.hi, true)]
    } else {
        vec![shadow(0., 1., 3., 0., l.sh1, false), shadow(0., 10., 20., -8., l.sh2, false), shadow(0., 1., 0., 0., l.hi, true)]
    }
}

/// A sunken thing: a field, a track, a well, a checkbox off. An inset shadow
/// at its top, a highlight along its lower lip, and a thin soft ring (seen
/// in the light theme).
pub fn sunk(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    vec![shadow(0., 1., 3., 0., l.sh2, true), shadow(0., 1., 0., 0., l.hi, false), shadow(0., 0., 0., 1., l.wr, false)]
}

/// A larger sunken area: an editor, a list to scroll, the region a source
/// list sits in.
pub fn sunk_deep(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    vec![shadow(0., 2., 6., 0., l.sh2, true), shadow(0., 0., 0., 1., l.wr, false)]
}

/// A well under the pointer: its own glow.
pub fn hovered(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    let glow = hover_glow(p);
    vec![
        shadow(0., 1., 3., 0., l.sh2, true),
        shadow(0., 1., 0., 0., l.hi, false),
        shadow(0., 0., 0., 1., l.wr, false),
        shadow(0., 0., 8., 0., glow, false),
    ]
}

/// What lights up under the pointer round a well or a mark.
pub fn hover_glow(p: &Palette) -> Hsla {
    if p.dark { c(gb::BRIGHT_BLUE).opacity(0.38) } else { c(gb::FADED_BLUE).opacity(0.30) }
}

/// The shadow a window inside the window casts: a dialog, a panel, with a
/// highlight along its top.
pub fn cast(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    vec![shadow(0., 18., 44., 0., l.sh2, false), shadow(0., 2., 6., 0., l.sh1, false), shadow(0., 1., 0., 0., l.hi, true)]
}

/// A menu's, a tooltip's: a rounded window with a soft ring in the light
/// theme.
pub fn menu_shadow(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    let rim = if p.dark { hsla(0., 0., 0., 0.) } else { c(gb::DARK4).opacity(0.4) };
    vec![
        shadow(0., 0., 0., 1., rim, false),
        shadow(0., 12., 26., 0., l.sh2, false),
        shadow(0., 1., 3., 0., l.sh1, false),
        shadow(0., 1., 0., 0., l.hi, true),
    ]
}

/// The soft shadow under a bar: its title bar, a header, the status bar's
/// edge, in place of a rule.
pub fn under_bar(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    vec![shadow(0., 4., 10., -6., l.sh2, false), shadow(0., 1., 0., 0., l.hi, true)]
}

/// A hairline that fades out at both ends: the only line in the kit.
pub fn fade(p: &Palette) -> Div {
    let color = light(p).fade;
    let clear = color.opacity(0.);
    let half = |from: f32, to: f32, left: bool| {
        let (a, b) = if left { (clear, color) } else { (color, clear) };
        div().flex_1().h_full().bg(linear_gradient(90., linear_color_stop(a, from), linear_color_stop(b, to)))
    };
    div().flex().flex_none().h(px(1.)).mx(u(8.)).my(u(4.)).child(half(0., 0.4, true)).child(half(0.6, 1., false))
}

/// The rounding of a control, at the window's scale.
pub fn r() -> Pixels {
    u(R)
}
