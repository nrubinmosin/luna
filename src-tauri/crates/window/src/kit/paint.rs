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
    Background, BoxShadow, Div, Hsla, InteractiveElement, ParentElement, Pixels, Styled, div, hsla, linear_color_stop, linear_gradient,
    point, px, rgb,
};

/// A control's height: a button, a field, a menu's line.
pub const H: f32 = 22.;
/// A small button's: one in a row of text.
pub const H_SMALL: f32 = 20.;
/// A capsule's.
pub const H_PILL: f32 = 19.;
/// A badge's.
pub const H_BADGE: f32 = 16.;
/// A control's rounding, a badge's and a selection bar's.
pub const R: f32 = 5.;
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
    /// The caustic pooled inside the bottom, at rest and under the pointer.
    pub gl: f32,
    pub gl_lit: f32,
    /// Whether the body brightens under the pointer: not a red one, which is as
    /// light as the words on it can have it.
    pub brightens: bool,
    /// A mark's or a toggle's: a shallower caustic with no pool under it, and
    /// a gloss inset further from the sides.
    pub mark: bool,
}

impl Gel {
    /// Bright bodies carry dark text, a tall gloss and a caustic that lights
    /// up under the pointer; deep bodies carry light text, a short, faint
    /// gloss that ends above the text, and a caustic that stays as it is.
    fn new(c1: Hsla, c2: Hsla, c2s: Option<Hsla>, c3: Hsla, rim: Hsla, text: Hsla, bright: bool) -> Gel {
        let (sp, gh, gf, gl_lit) = if bright { (0.8, 0.5, 0.3, 0.8) } else { (0.36, 0.3, 0.1, 0.45) };
        let c2s = c2s.unwrap_or_else(|| mix(c2, black(), 0.12));
        Gel { c1, c2, c2s, c3, rim, text, sp, gf, gh, gl: 0.45, gl_lit, brightens: true, mark: false }
    }

    /// The plain control: gray in Gruvbox's grays, lighter and darker by
    /// theme so it steps off the card and the region round it. In the dark
    /// one its bottom is no lighter than its top, for the light text over it.
    pub fn neutral(p: &Palette) -> Gel {
        if p.dark {
            let mut g = Gel::new(c(gb::DARK3), c(gb::DARK2), None, c(gb::DARK3), c(gb::DARK3), p.text, false);
            g.sp = 0.2;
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

    /// The chosen one of a row of choices: the same blue with less light at its
    /// bottom and top, under the pointer too. A segment is lower than a button,
    /// so both ends reach its words.
    pub fn segment(p: &Palette) -> Gel {
        let blue = Gel::primary(p);
        Gel { c3: mix(blue.c2, blue.c3, 0.55), sp: 0.24, gl_lit: 0.4, ..blue }
    }

    /// The same blue on a face too small for a button's gloss: a box, a
    /// radio or a toggle that is on.
    pub fn mark(p: &Palette) -> Gel {
        Gel { sp: 0.5, gf: 0.28, gh: 0.42, gl: 0.6, gl_lit: 0.8, mark: true, ..Gel::primary(p) }
    }

    /// What destroys.
    pub fn danger(p: &Palette) -> Gel {
        Gel { rim: c(gb::DARK0_H), ..Gel::error(p) }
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
        let red = Gel::new(c(gb::FADED_RED), c(gb::NEUTRAL_RED), None, c(gb::BRIGHT_RED), c(gb::FADED_RED), p.sel_fg, false);
        Gel { brightens: false, ..red }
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

    /// The body and the rim `by` times as bright (CSS's `brightness`), for a
    /// face under the pointer or held.
    pub fn lit(mut self, by: f32) -> Self {
        for color in [&mut self.c1, &mut self.c2, &mut self.c2s, &mut self.c3, &mut self.rim] {
            let c = color.to_rgb();
            let ch = |v: f32| (v * by).min(1.);
            *color = gpui::Rgba { r: ch(c.r), g: ch(c.g), b: ch(c.b), a: c.a }.into();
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
/// the window is not the active one (Snow Leopard's source list). The top is
/// part of the way to the lighter blue, which its text would not carry.
pub fn selection(p: &Palette) -> (Hsla, Hsla, Hsla) {
    let blue = c(gb::FADED_BLUE);
    match (p.active, p.dark) {
        (true, _) => (mix(blue, c(gb::NEUTRAL_BLUE), 0.4), blue, p.sel_fg),
        (false, true) => (c(gb::DARK3), c(gb::DARK2), p.sel_fg),
        (false, false) => (c(gb::LIGHT3), c(gb::LIGHT4), c(gb::DARK0_H)),
    }
}

/// The text of what is chosen, lit or gray.
pub fn selected_text(p: &Palette) -> Hsla {
    selection(p).2
}

/// A reading's text on the plain gel: between `text` and `text_dim`, which
/// falls short of 4.5:1 there.
pub fn soft_text(p: &Palette) -> Hsla {
    mix(p.text_dim, p.text, 0.5)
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

/// A head's ground: the title bar, a frame's or a pane's head, the status
/// bar, as the mockups' `--barg`: the card's tone fading to the ground's.
pub fn head(p: &Palette) -> Background {
    vgrad(p.surface, 0., if p.dark { p.ground } else { p.board }, 1.)
}

/// A menu's ground: bg1 in the dark theme, bg0 in the light.
pub fn menu_ground(p: &Palette) -> Hsla {
    if p.dark { c(gb::DARK1) } else { p.surface }
}

/// A menu's lit line, a destructive one's too: the selection bar's two blues
/// and its text, whether or not the window is the active one.
pub fn menu_highlight(p: &Palette) -> (Hsla, Hsla, Hsla) {
    selection(&Palette { active: true, ..*p })
}

/// A red with enough contrast for text on the menu's ground.
pub fn menu_danger_text(p: &Palette) -> Hsla {
    if p.dark { mix(c(gb::BRIGHT_RED), c(gb::LIGHT0), 0.35) } else { c(gb::NEUTRAL_RED) }
}

/// What dims the window under a dialog.
pub fn scrim(p: &Palette) -> Hsla {
    if p.dark { c(gb::DARK0_H).opacity(0.62) } else { c(gb::DARK1).opacity(0.38) }
}

/// A quiet tag's ground: a hair of the text's color over whatever it is on,
/// so thin in the dark theme that `text_dim` keeps its 7:1 there.
pub fn tint(p: &Palette) -> Hsla {
    if p.dark { c(gb::LIGHT0).opacity(0.03) } else { c(gb::DARK1).opacity(0.07) }
}

/// What a link darkens its ground by under the pointer: a step on a card, a
/// region and a lit row alike, over which `text` keeps its 7:1.
pub fn link_shade(p: &Palette) -> Hsla {
    if p.dark { black().opacity(0.45) } else { c(gb::DARK1).opacity(0.12) }
}

/// A meter's fill for the status color `fill`: the color itself in the dark
/// theme, a deeper shade of it in the light one, where the bright hues do not
/// step off the track.
pub fn meter_fill(p: &Palette, fill: Hsla) -> Hsla {
    let same = |a: Hsla| a.to_rgb() == fill.to_rgb();
    match () {
        () if p.dark => fill,
        () if same(p.ok) => c(gb::FADED_GREEN),
        () if same(p.attention) => c(gb::FADED_YELLOW),
        () if same(p.error) => c(gb::NEUTRAL_RED),
        () => fill,
    }
}

/// A dot's color for `fill`, a status's or a provider's: the color itself in
/// the dark theme, a deeper shade of it in the light one, where the bright
/// hues are lost on the cream. 3:1 on every ground, a lit row's too.
pub fn dot_fill(p: &Palette, fill: Hsla) -> Hsla {
    let same = |a: Hsla| a.to_rgb() == fill.to_rgb();
    match () {
        () if p.dark => fill,
        () if same(p.ok) => mix(c(gb::FADED_GREEN), c(gb::DARK1), 0.12),
        // Toward orange as it deepens, or it would be taken for the green.
        () if same(p.attention) => mix(mix(c(gb::FADED_YELLOW), c(gb::FADED_ORANGE), 0.3), black(), 0.12),
        () if same(p.info) => mix(c(gb::FADED_AQUA), c(gb::DARK1), 0.12),
        () if same(p.error) => c(gb::NEUTRAL_RED),
        () if same(Gel::claude(p).c2) => c(gb::FADED_ORANGE),
        () if same(Gel::codex(p).c2) => c(gb::DARK3),
        () => fill,
    }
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

/// A shadow in CSS's terms. gpui takes a blur radius for the standard
/// deviation of the blur, which in CSS is half the radius: a shadow handed
/// over as the mockups write it would come out twice as soft.
pub(crate) fn shadow(x: f32, y: f32, blur: f32, spread: f32, color: Hsla, inset: bool) -> BoxShadow {
    BoxShadow { color, offset: point(u(x), u(y)), blur_radius: u(blur / 2.), spread_radius: u(spread), inset }
}

/// Shadows listed as CSS lists them, the topmost first, in the order gpui
/// paints them, the topmost last.
fn stack<const N: usize>(mut listed: [BoxShadow; N]) -> Vec<BoxShadow> {
    listed.reverse();
    listed.into()
}

/// A source list's surface, lifted further while it opens across the board.
pub fn source_list_shadow(p: &Palette, reveal: f32) -> Vec<BoxShadow> {
    let l = light(p);
    stack([
        shadow(0., 1., 0., 0., l.hi, true),
        shadow(0., 1. + reveal, 2. + 4. * reveal, 0., l.sh1, false),
        shadow(0., 14. * reveal, 30. * reveal, 0., l.sh2.opacity(reveal), false),
    ])
}

/// A card or a pane lifted off its region: a highlight along its top edge,
/// a close shadow and a long soft one.
pub fn card_shadow(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    let (near, far) = if p.dark {
        (shadow(0., 1., 2., 0., l.sh1, false), shadow(0., 8., 18., -10., l.sh2, false))
    } else {
        (shadow(0., 1., 3., 0., l.sh1, false), shadow(0., 10., 20., -8., l.sh2, false))
    };
    stack([shadow(0., 1., 0., 0., l.hi, true), near, far])
}

/// The line round what is ticked, switched, typed in or opened, so that it is
/// seen while it is empty: 3:1 on whatever it stands on.
pub fn edge(p: &Palette) -> Hsla {
    c(if p.dark { gb::GRAY } else { gb::DARK4 })
}

/// A sunken control a click or a key changes: a box or a toggle that is off,
/// a field, a drop-down's face. An inset shadow at its top and a line round it.
pub fn sunk_edged(p: &Palette) -> Vec<BoxShadow> {
    stack([shadow(0., 1., 3., 0., light(p).sh2, true), shadow(0., 0., 0., 1., edge(p), false)])
}

/// A sunken thing: a reading, a list, a row of choices. An inset shadow
/// at its top, a highlight along its lower lip, and a thin soft ring (seen
/// in the light theme).
pub fn sunk(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    stack([shadow(0., 1., 3., 0., l.sh2, true), shadow(0., 1., 0., 0., l.hi, false), shadow(0., 0., 0., 1., l.wr, false)])
}

/// A meter's track, deeper for its height.
pub fn sunk_track(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    stack([shadow(0., 2., 3., 0., l.sh2, true), shadow(0., 1., 0., 0., l.hi, false), shadow(0., 0., 0., 1., l.wr, false)])
}

/// A larger sunken area: an editor, a list to scroll, the region a source
/// list sits in.
pub fn sunk_deep(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    stack([shadow(0., 2., 6., 0., l.sh2, true), shadow(0., 0., 0., 1., l.wr, false)])
}

/// A tag's: a hint of a well.
pub fn sunk_tag(p: &Palette) -> Vec<BoxShadow> {
    vec![shadow(0., 1., 2., 0., light(p).sh1, true)]
}

/// The edge of a meter's fill: a lit line along its top and a soft shade
/// round it.
pub fn fill_edge(p: &Palette) -> Vec<BoxShadow> {
    stack([shadow(0., 1., 0., 0., white().opacity(0.45), true), shadow(0., 0., 2., 0., light(p).sh2, false)])
}

/// An alert's: a lit line along its top, a soft shadow under it.
pub fn alert_shadow(p: &Palette) -> Vec<BoxShadow> {
    stack([shadow(0., 1., 0., 0., white().opacity(0.5), true), shadow(0., 2., 6., 0., light(p).sh1, false)])
}

/// The lit top line and shaded bottom of a selection bar, `active` or gray.
pub fn bar_edges(active: bool) -> Vec<BoxShadow> {
    let (top, bottom, inner) = if active { (0.4, 0.28, 0.1) } else { (0.3, 0.2, 0.) };
    stack([
        shadow(0., 1., 0., 0., white().opacity(top), true),
        shadow(0., -1., 2., 0., black().opacity(bottom), true),
        shadow(0., 2., 5., 0., black().opacity(inner), true),
    ])
}

/// The keyboard's focus: a ring in Gruvbox's blue and its glow.
pub fn ring(p: &Palette) -> (Hsla, Hsla) {
    let blue = c(if p.dark { gb::BRIGHT_BLUE } else { gb::FADED_BLUE });
    (blue, blue.opacity(if p.dark { 0.55 } else { 0.42 }))
}

/// How far the focus ring stands out of a face.
const RING: f32 = 3.;

/// What the keyboard is on, ringed. gpui paints a shadow under the whole
/// element, so a face that covers its element has the ring round it, and one
/// that lets its ground through has it inside its edge.
pub trait Ringed: InteractiveElement + Styled + Sized {
    /// Round an opaque face of rounding `radius`.
    fn ring_round(self, p: &Palette, radius: f32) -> Self {
        let (ring, glow) = ring(p);
        // gpui gives a spread shadow the element's own rounding.
        ringed(self, radius + RING, stack([shadow(0., 0., 0., RING, ring, false), shadow(0., 0., 10., 4., glow, false)]))
    }

    /// Inside the edge of one with no face at rest.
    fn ring_inside(self, p: &Palette, radius: f32) -> Self {
        let (ring, glow) = ring(p);
        ringed(self, radius, stack([shadow(0., 0., 0., 1.5, ring, true), shadow(0., 0., 4., 1.5, glow, true)]))
    }
}

fn ringed<E: InteractiveElement + Styled>(e: E, radius: f32, ring: Vec<BoxShadow>) -> E {
    #[cfg(feature = "shots")]
    if crate::glow::pose() == Some(crate::glow::Pose::Focus) {
        return e.rounded(u(radius)).shadow(ring);
    }
    e.focus_visible(move |s| s.rounded(u(radius)).shadow(ring))
}

impl<E: InteractiveElement + Styled> Ringed for E {}

/// What lights up under the pointer round a well or a mark.
pub fn hover_glow(p: &Palette) -> Hsla {
    if p.dark { c(gb::BRIGHT_BLUE).opacity(0.38) } else { c(gb::FADED_BLUE).opacity(0.30) }
}

/// The shadow a window inside the window casts: a dialog, a panel, with a
/// highlight along its top.
pub fn cast(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    stack([shadow(0., 1., 0., 0., l.hi, true), shadow(0., 2., 6., 0., l.sh1, false), shadow(0., 18., 44., 0., l.sh2, false)])
}

/// A menu's, a tooltip's: a rounded window with a soft ring in the light
/// theme.
pub fn menu_shadow(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    let rim = if p.dark { hsla(0., 0., 0., 0.) } else { c(gb::DARK4).opacity(0.4) };
    stack([
        shadow(0., 1., 0., 0., l.hi, true),
        shadow(0., 0., 0., 1., rim, false),
        shadow(0., 1., 3., 0., l.sh1, false),
        shadow(0., 12., 26., 0., l.sh2, false),
    ])
}

/// The soft shadow under a bar: its title bar, a header, the status bar's
/// edge, in place of a rule.
pub fn under_bar(p: &Palette) -> Vec<BoxShadow> {
    let l = light(p);
    stack([shadow(0., 1., 0., 0., l.hi, true), shadow(0., 4., 10., -6., l.sh2, false)])
}

/// The soft shadow of the board's panes on a bar below it, over the bar's
/// ground, from `left` on, where the board starts. The bar is painted after
/// the panes and covers what they cast on it themselves.
pub fn board_shade(p: &Palette, left: f32) -> Div {
    // The panes end this far inside the board.
    const IN: f32 = 4.;
    const TALL: f32 = 100.;
    let cast = div().absolute().left(u(left + IN)).right(u(IN)).top(u(-IN - TALL)).h(u(TALL)).rounded(u(R_CARD)).shadow(card_shadow(p));
    div().absolute().inset_0().overflow_hidden().child(cast)
}

/// A hairline that fades out at both ends, the only line in the kit, with
/// the space it takes between two things.
pub fn fade(p: &Palette) -> Div {
    fade_line(p).mx(u(8.)).my(u(4.))
}

/// The line alone.
pub fn fade_line(p: &Palette) -> Div {
    let color = light(p).fade;
    let clear = color.opacity(0.);
    let half = |from: f32, to: f32, left: bool| {
        let (a, b) = if left { (clear, color) } else { (color, clear) };
        div().flex_1().h_full().bg(linear_gradient(90., linear_color_stop(a, from), linear_color_stop(b, to)))
    };
    div().flex().flex_none().h(px(1.)).child(half(0., 0.4, true)).child(half(0.6, 1., false))
}

/// The rounding of a control, at the window's scale.
pub fn r() -> Pixels {
    u(R)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mockups' shadows are CSS's, whose blur is twice the deviation gpui
    /// takes and whose first one lies on top, where gpui paints its last.
    #[test]
    fn shadows_are_handed_to_gpui_in_its_own_terms() {
        assert_eq!(shadow(0., 2., 6., 1., black(), false).blur_radius, u(3.));
        for p in [Palette::dark(), Palette::light()] {
            let well = sunk(&p);
            assert_eq!(well.first().unwrap().spread_radius, u(1.), "the soft ring lies under the lit lip");
            assert!(well.last().unwrap().inset, "the shade inside the well lies on top");
        }
    }

    /// An empty box, a toggle that is off, a field and a drop-down's face are
    /// told by the line round them: 3:1 on their own well and on whatever they
    /// stand on. On a lit row, the well inside the line is what it is seen by.
    #[test]
    fn what_a_click_changes_has_a_line_round_it() {
        use crate::theme::contrast;
        for p in [Palette::dark(), Palette::light()] {
            let line = sunk_edged(&p).remove(0);
            assert!(!line.inset && line.spread_radius == u(1.) && line.color == edge(&p));
            for ground in [p.well, p.surface, p.board, p.ground, menu_ground(&p), p.title_bg] {
                let ratio = contrast(line.color, ground);
                assert!(ratio >= 3., "on {ground:?}, dark={}: {ratio:.2}:1", p.dark);
            }
        }
    }

    /// What is chosen in a list is read from the bar's top to its bottom, as a
    /// menu's lit line is, lit or gray.
    #[test]
    fn a_chosen_row_is_read_at_every_height() {
        use crate::theme::contrast;
        for p in [Palette::dark(), Palette::light()] {
            for active in [true, false] {
                let (top, bottom, text) = selection(&Palette { active, ..p });
                for step in 0..=20 {
                    let ratio = contrast(text, mix(top, bottom, step as f32 / 20.));
                    assert!(ratio >= 4.5, "at step {step}, active={active}, dark={}: {ratio:.2}:1", p.dark);
                }
            }
        }
    }

    #[test]
    fn a_meters_fill_steps_off_its_track() {
        use crate::theme::contrast;
        for p in [Palette::dark(), Palette::light()] {
            let track = if p.dark { p.well } else { p.raise };
            for fill in [p.ok, p.attention, p.error] {
                let ratio = contrast(meter_fill(&p, fill), track);
                assert!(ratio >= 2., "{ratio:.2}:1, dark={}", p.dark);
            }
        }
    }
}
