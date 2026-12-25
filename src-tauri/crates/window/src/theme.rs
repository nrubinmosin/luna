//! The look: two palettes from Gruvbox's hard contrast (morhetz/gruvbox,
//! MIT), dark and light, under ADR-0036. Status fills are Gruvbox's bright
//! accents in either theme, with its darkest ground as text on them. Body
//! text is at 7:1 or better against the ground it sits on. What moves is
//! motion.rs's; gpui-component's motion is off and its caret steady.

use crate::font::FAMILY;
use gpui::{App, Hsla, Pixels, px, rgb};
use gpui_component::input::CursorBlink;
use gpui_component::{Theme, ThemeMode};
use std::time::Duration;

/// The one text size of the window's chrome, at 100% (scale.rs `text`).
pub const TEXT_SIZE: Pixels = px(12.);
/// GPUI resolves this proportional family to the platform UI font and its fallbacks.
pub(crate) const UI_FONT_FAMILY: &str = ".SystemUIFont";

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Gruvbox's faded blue and its light fg0 (bg0 in the dark scheme): 5.8:1.
const SEL_BG: u32 = 0x076678;
const SEL_FG: u32 = 0xfbf1c7;

/// Gruvbox's named colors (morhetz/gruvbox, hard contrast), the only ones
/// anything of the kit's paints with; `ALL` is checked against the palette.
/// A face's lighter and darker shades are derived from these in paint.rs.
pub mod gb {
    pub const DARK0_H: u32 = 0x1d2021;
    pub const DARK0_S: u32 = 0x32302f;
    pub const DARK1: u32 = 0x3c3836;
    pub const DARK2: u32 = 0x504945;
    pub const DARK3: u32 = 0x665c54;
    pub const DARK4: u32 = 0x7c6f64;
    pub const GRAY: u32 = 0x928374;
    pub const LIGHT4: u32 = 0xa89984;
    pub const LIGHT3: u32 = 0xbdae93;
    pub const LIGHT2: u32 = 0xd5c4a1;
    pub const LIGHT0: u32 = 0xfbf1c7;
    pub const BRIGHT_RED: u32 = 0xfb4934;
    pub const BRIGHT_GREEN: u32 = 0xb8bb26;
    pub const BRIGHT_YELLOW: u32 = 0xfabd2f;
    pub const BRIGHT_BLUE: u32 = 0x83a598;
    pub const BRIGHT_AQUA: u32 = 0x8ec07c;
    #[cfg_attr(not(feature = "shots"), allow(dead_code))]
    pub const BRIGHT_ORANGE: u32 = 0xfe8019;
    pub const NEUTRAL_RED: u32 = 0xcc241d;
    pub const NEUTRAL_GREEN: u32 = 0x98971a;
    pub const NEUTRAL_YELLOW: u32 = 0xd79921;
    pub const NEUTRAL_BLUE: u32 = 0x458588;
    pub const NEUTRAL_AQUA: u32 = 0x689d6a;
    #[cfg_attr(not(feature = "shots"), allow(dead_code))]
    pub const NEUTRAL_ORANGE: u32 = 0xd65d0e;
    pub const FADED_RED: u32 = 0x9d0006;
    pub const FADED_GREEN: u32 = 0x79740e;
    pub const FADED_YELLOW: u32 = 0xb57614;
    pub const FADED_BLUE: u32 = 0x076678;
    pub const FADED_AQUA: u32 = 0x427b58;
    #[cfg_attr(not(feature = "shots"), allow(dead_code))]
    pub const FADED_ORANGE: u32 = 0xaf3a03;

    #[cfg(test)]
    pub(crate) const ALL: [u32; 29] = [
        DARK0_H,
        DARK0_S,
        DARK1,
        DARK2,
        DARK3,
        DARK4,
        GRAY,
        LIGHT4,
        LIGHT3,
        LIGHT2,
        LIGHT0,
        BRIGHT_RED,
        BRIGHT_GREEN,
        BRIGHT_YELLOW,
        BRIGHT_BLUE,
        BRIGHT_AQUA,
        BRIGHT_ORANGE,
        NEUTRAL_RED,
        NEUTRAL_GREEN,
        NEUTRAL_YELLOW,
        NEUTRAL_BLUE,
        NEUTRAL_AQUA,
        NEUTRAL_ORANGE,
        FADED_RED,
        FADED_GREEN,
        FADED_YELLOW,
        FADED_BLUE,
        FADED_AQUA,
        FADED_ORANGE,
    ];
}

/// The colors every view paints with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// The window is the active one: what is chosen is lit in the gel, and
    /// in gray when it is not (a list's bar, as Snow Leopard's was).
    pub active: bool,
    /// What a card, a pane and a terminal are: the top of the tone ladder
    /// (ground, region, card), a step off the region round it.
    pub surface: Hsla,
    pub text: Hsla,
    pub text_dim: Hsla,
    /// A bevel's lit and shaded edges.
    pub hi: Hsla,
    pub lo: Hsla,
    /// Every frame: the window's, a pane's, a badge's.
    pub frame: Hsla,
    pub title_bg: Hsla,
    pub title_fg: Hsla,
    /// What is chosen: the active pane's bar, the active chat's row, a
    /// button that is on. Gruvbox's faded blue as a gel, in either theme.
    pub sel_bg: Hsla,
    pub sel_fg: Hsla,
    /// The region the panes and cards sit on.
    pub board: Hsla,
    /// The window's own ground, under its regions.
    pub ground: Hsla,
    /// A row, a list item or a menu line under the pointer: bg2, a plain
    /// tonal step.
    pub raise: Hsla,
    /// A sunken field: an input, a meter's track.
    pub well: Hsla,
    /// Text on a status fill, whatever the theme.
    pub on_status: Hsla,
    /// Status fills: working or up, waiting for a person, waiting on Luna
    /// itself, and failed.
    pub ok: Hsla,
    pub attention: Hsla,
    pub info: Hsla,
    pub error: Hsla,
}

impl Palette {
    pub fn dark() -> Palette {
        Palette {
            dark: true,
            active: true,
            surface: c(0x32302f),  // bg0_s
            text: c(0xfbf1c7),     // fg0, 11.6:1 on surface
            text_dim: c(0xd5c4a1), // fg2, 7.7:1 on surface
            hi: c(0x504945),       // bg2
            lo: c(0x1d2021),       // bg0_h
            frame: c(0x1d2021),    // bg0_h
            title_bg: c(0x32302f), // bg0_s; fg0 on it is 11.6:1
            title_fg: c(0xfbf1c7),
            sel_bg: c(SEL_BG),
            sel_fg: c(SEL_FG),
            // A step lighter than the panes and their terminals' bg0_h, so
            // each pane reads as a dark card on it, as in the mockup.
            board: c(0x282828), // bg0
            ground: c(0x1d2021),
            raise: c(0x504945), // bg2
            well: c(0x1d2021),
            on_status: c(0x1d2021),
            ok: c(0xb8bb26),
            attention: c(0xfabd2f),
            info: c(0x8ec07c),
            error: c(0xfb4934),
        }
    }

    pub fn light() -> Palette {
        Palette {
            dark: false,
            active: true,
            surface: c(0xfbf1c7),  // bg0, warm: cards, panes and the terminal
            text: c(0x1d2021),     // dark bg0_h, 14:1 on surface
            text_dim: c(0x3c3836), // fg1, 10:1 on surface
            hi: c(0xf9f5d7),       // bg0_h
            lo: c(0x7c6f64),       // fg4
            frame: c(0x7c6f64),
            title_bg: c(0xf2e5bc), // bg0_s
            title_fg: c(0x1d2021),
            sel_bg: c(SEL_BG),
            sel_fg: c(SEL_FG),
            // A step darker than the panes and the terminals on it, a step
            // off the ground (bg0_h) the window itself is.
            board: c(0xebdbb2), // bg1
            ground: c(0xf9f5d7),
            raise: c(0xd5c4a1), // bg2
            well: c(0xebdbb2),
            on_status: c(0x1d2021),
            ok: c(0xb8bb26),
            attention: c(0xfabd2f),
            info: c(0x8ec07c),
            error: c(0xfb4934),
        }
    }

    /// The mockups' muted text: Settings' descriptions and group labels, a
    /// resting dot. Below body text's 7:1, so
    /// what has to be read at a glance takes `text_dim`.
    pub(crate) fn muted(&self) -> Hsla {
        c(if self.dark { gb::LIGHT4 } else { gb::DARK3 })
    }

    pub fn of(dark: bool) -> Palette {
        if dark { Palette::dark() } else { Palette::light() }
    }

    /// The line under a link, and a link in a document.
    pub(crate) fn accent(&self) -> Hsla {
        c(if self.dark { gb::BRIGHT_BLUE } else { gb::FADED_BLUE })
    }

    pub(crate) fn markdown_heading(&self) -> Hsla {
        c(if self.dark { gb::BRIGHT_YELLOW } else { gb::FADED_ORANGE })
    }

    /// Words and marks that say all is well. `ok` is a fill, too bright to
    /// read on a light card.
    pub(crate) fn good(&self) -> Hsla {
        if self.dark { self.ok } else { crate::kit::mix(c(gb::FADED_GREEN), self.text, 0.25) }
    }
}

/// As gpui-component's highlight styles read a color, which have no other way
/// to be made.
fn color(c: Hsla) -> String {
    let c = gpui::Rgba::from(c);
    let [r, g, b] = [c.r, c.g, c.b].map(|v| (v * 255.).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// gpui-component's theme to match: the editor and whatever else of its
/// widgets the window hosts later paint in the same colors, rounded as the
/// window's buttons are, still, in the one font.
pub fn apply_to_components(p: &Palette, cx: &mut App) {
    // The mode first, in an edit of its own: switching it loads that mode's
    // registered theme over whatever colors the same edit set (Theme::update).
    Theme::change(if p.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |t| {
        t.font_family = FAMILY.into();
        t.mono_font_family = FAMILY.into();
        t.font_size = crate::scale::text();
        t.mono_font_size = crate::scale::text();
        t.radius = px(4.);
        t.radius_lg = px(6.);
        t.window_radius = px(0.);
        t.shadow = false;
        t.focus_ring = false;
        t.cursor_blink = CursorBlink::steady();
        let editor = &mut std::sync::Arc::make_mut(&mut t.highlight_theme).style;
        editor.editor_gutter_background = Some(crate::kit::mix(p.well, p.text, 0.045));
        editor.editor_active_line = Some(crate::kit::mix(p.well, p.sel_bg, 0.12));
        // A heading in the source reads as one, not in the registered
        // theme's blue, which the well does not carry.
        editor.syntax.title = serde_json::from_value(serde_json::json!({ "color": color(p.markdown_heading()), "font_weight": 700 })).ok();
        let m = &mut t.motion;
        for d in [&mut m.duration_instant, &mut m.duration_fast, &mut m.duration_normal, &mut m.duration_slow] {
            *d = Duration::ZERO;
        }

        let (sel_bg, sel_fg) = (p.sel_bg, p.sel_fg);
        let k = &mut t.colors;
        k.background = p.surface;
        k.foreground = p.text;
        k.border = p.frame;
        k.input = p.frame;
        k.ring = p.frame;
        k.caret = p.text;
        k.selection = sel_bg.opacity(0.35);
        k.accent = sel_bg;
        k.accent_foreground = sel_fg;
        k.muted = p.surface;
        // An example in an empty field, as the kit has it: no value to be read.
        k.muted_foreground = p.muted();
        k.popover = p.surface;
        k.popover_foreground = p.text;
        k.primary = p.title_bg;
        k.primary_hover = p.title_bg;
        k.primary_active = p.title_bg;
        k.primary_foreground = p.title_fg;
        k.secondary = p.surface;
        k.secondary_hover = p.surface;
        k.secondary_active = p.hi;
        k.secondary_foreground = p.text;
        k.button = p.surface;
        k.button_hover = p.surface;
        k.button_active = p.hi;
        k.button_foreground = p.text;
        k.list = p.well;
        k.list_even = p.well;
        k.list_hover = p.surface;
        k.list_active = sel_bg;
        k.list_active_border = p.frame;
        k.link = p.accent();
        // A Markdown preview's front matter, then its tables.
        k.description_list_label = p.surface;
        k.description_list_label_foreground = p.text_dim;
        k.table = p.well;
        k.table_even = p.well;
        k.table_hover = p.surface;
        k.table_active = sel_bg;
        k.table_active_border = p.frame;
        k.table_head = p.surface;
        k.table_head_foreground = p.text;
        k.table_foot = p.surface;
        k.table_foot_foreground = p.text;
        k.table_row_border = p.frame;
        k.title_bar = p.title_bg;
        k.title_bar_border = p.frame;
        k.window_border = p.frame;
        k.overlay = p.frame.opacity(0.4);
        // The scrollbars of its own widgets (the editor's, a field's): a
        // well's track and a gray thumb, as kit/scroll.rs draws the
        // window's.
        k.scrollbar = p.well.opacity(0.5);
        k.scrollbar_thumb = p.raise;
        k.scrollbar_thumb_hover = p.raise;
        k.success = p.ok;
        k.success_foreground = p.on_status;
        k.warning = p.attention;
        k.warning_foreground = p.on_status;
        k.info = p.info;
        k.info_foreground = p.on_status;
        k.danger = p.error;
        k.danger_foreground = p.on_status;
    });
}

/// gpui-component's text at `size`: the window's scale changed (scale.rs).
pub fn set_component_text(size: Pixels, cx: &mut App) {
    Theme::update(cx, |t| {
        t.font_size = size;
        t.mono_font_size = size;
    });
}

/// Every color of Gruvbox's palette (morhetz/gruvbox). The window paints
/// with these alone, but for opacity and gradients derived from them.
#[cfg(test)]
pub(crate) const GRUVBOX: [u32; 36] = [
    // Dark bg0_h, bg0, bg0_s, bg1-bg4, gray, fg4-fg1; light's bg0-bg4 and
    // fg0-fg4 are the same colors turned round, but for the two below.
    0x1d2021, 0x282828, 0x32302f, 0x3c3836, 0x504945, 0x665c54, 0x7c6f64, 0x928374, 0xa89984, 0xbdae93, 0xd5c4a1, 0xebdbb2, //
    0xfbf1c7, 0xf9f5d7, 0xf2e5bc, // dark fg0, light bg0_h and bg0_s
    // Bright, neutral and faded: red, green, yellow, blue, purple, aqua, orange.
    0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xfe8019, //
    0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xd65d0e, //
    0x9d0006, 0x79740e, 0xb57614, 0x076678, 0x8f3f71, 0x427b58, 0xaf3a03,
];

/// WCAG's contrast ratio of two colors.
#[cfg(test)]
pub(crate) fn contrast(a: Hsla, b: Hsla) -> f32 {
    let lum = |c: Hsla| {
        let c = c.to_rgb();
        let ch = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Body text at 7:1 (WCAG AAA); the black on a status fill, bold and
    /// short, at 4.5:1 (AA) at least, which a red that still reads as red
    /// allows.
    #[test]
    fn text_is_legible_on_its_ground() {
        for p in [Palette::dark(), Palette::light()] {
            assert!(contrast(p.text, p.surface) >= 7.0, "{p:?}");
            assert!(contrast(p.text_dim, p.surface) >= 7.0, "{p:?}");
            assert!(contrast(p.good(), p.surface) >= 4.5, "{p:?}");
            assert!(contrast(p.title_fg, p.title_bg) >= 7.0, "{p:?}");
            // Bold and short, on a gel: AA.
            assert!(contrast(p.sel_fg, p.sel_bg) >= 4.5, "{p:?}");
            for fill in [p.ok, p.attention, p.info, p.error] {
                assert!(contrast(p.on_status, fill) >= 4.5, "{fill:?} in {p:?}");
            }
        }
    }

    #[test]
    fn quiet_text_meets_aa_where_it_stands() {
        for p in [Palette::dark(), Palette::light()] {
            // A muted description takes `text_dim` while its row is lit.
            for (what, text, fill) in [
                ("muted text on a card", p.muted(), p.surface),
                ("muted text on the ground", p.muted(), p.ground),
                ("an example in an empty field", p.muted(), p.well),
                ("a lit row's description", p.text_dim, p.raise),
            ] {
                let ratio = contrast(text, fill);
                assert!(ratio >= 4.5, "{what}, dark={}: {ratio:.2}:1", p.dark);
            }
        }
    }

    /// An example in an empty field must not read as a value typed there.
    #[gpui::test]
    fn an_example_in_a_field_is_quieter_than_a_value(cx: &mut gpui::TestAppContext) {
        for p in [Palette::dark(), Palette::light()] {
            cx.update(|cx| {
                gpui_component::init(cx);
                apply_to_components(&p, cx);
                let kit = Theme::global(cx);
                assert_eq!(kit.muted_foreground, p.muted(), "dark={}", p.dark);
            });
            assert!(contrast(p.muted(), p.well) + 2. <= contrast(p.text, p.well), "dark={}", p.dark);
        }
    }

    /// A link's words, and those of what went wrong, are body text on every
    /// ground they are put on, a lit row's too; the line under the one is no
    /// text, and needs 3:1, as the dot before the other does (kit/badge.rs).
    #[test]
    fn links_and_trouble_are_read_wherever_they_stand() {
        use crate::kit::paint::{link_shade, mix};

        for p in [Palette::dark(), Palette::light()] {
            let shade = link_shade(&p);
            for (ground, fill) in [("a card", p.surface), ("a region", p.board), ("the ground", p.ground), ("a lit row", p.raise)] {
                let at = format!("on {ground}, dark={}", p.dark);
                let lit = mix(fill, shade.opacity(1. / shade.a), shade.a);
                for (what, ratio) in [("words", contrast(p.text, fill)), ("a link under the pointer", contrast(p.text, lit))] {
                    assert!(ratio >= 7., "{what} {at}: {ratio:.2}:1");
                }
                let ratio = contrast(p.accent(), fill);
                assert!(ratio >= 3., "a link's line {at}: {ratio:.2}:1");
                assert!(contrast(fill, lit) >= 1.13, "the pointer's step {at}: {:.2}:1", contrast(fill, lit));
            }
        }
    }

    #[test]
    fn menu_text_meets_aa_on_both_themes() {
        use crate::kit::paint::{menu_danger_text, menu_ground, menu_highlight, mix};

        for p in [Palette::dark(), Palette::light()] {
            let (top, bottom, text) = menu_highlight(&p);
            for step in 0..=20 {
                let ratio = contrast(text, mix(top, bottom, step as f32 / 20.));
                assert!(ratio >= 4.5, "menu highlight at step {step}, dark={}: {ratio:.2}:1", p.dark);
            }
            let ratio = contrast(menu_danger_text(&p), menu_ground(&p));
            assert!(ratio >= 4.5, "destructive menu text, dark={}: {ratio:.2}:1", p.dark);
        }
    }

    fn hex(c: Hsla) -> u32 {
        let c = c.to_rgb();
        let ch = |v: f32| (v * 255.).round() as u32;
        (ch(c.r) << 16) | (ch(c.g) << 8) | ch(c.b)
    }

    /// The kit's named colors are Gruvbox's.
    #[test]
    fn named_colors_are_gruvbox() {
        for v in gb::ALL {
            assert!(GRUVBOX.contains(&v), "{v:#08x} is not in Gruvbox's palette");
        }
    }

    /// Every color of either palette, and every entry of both terminal
    /// tables, is exactly one of Gruvbox's.
    #[test]
    fn every_color_is_gruvbox() {
        let off = |what: &str, v: u32| assert!(GRUVBOX.contains(&v), "{what} {v:#08x} is not in Gruvbox's palette");
        for p in [Palette::dark(), Palette::light()] {
            let name = if p.dark { "dark" } else { "light" };
            let Palette {
                dark: _,
                active: _,
                surface,
                text,
                text_dim,
                hi,
                lo,
                frame,
                title_bg,
                title_fg,
                sel_bg,
                sel_fg,
                board,
                ground,
                raise,
                well,
                on_status,
                ok,
                attention,
                info,
                error,
            } = p;
            for (field, color) in [
                ("surface", surface),
                ("text", text),
                ("text_dim", text_dim),
                ("hi", hi),
                ("lo", lo),
                ("frame", frame),
                ("title_bg", title_bg),
                ("title_fg", title_fg),
                ("sel_bg", sel_bg),
                ("sel_fg", sel_fg),
                ("board", board),
                ("ground", ground),
                ("raise", raise),
                ("well", well),
                ("on_status", on_status),
                ("ok", ok),
                ("attention", attention),
                ("info", info),
                ("error", error),
            ] {
                off(&format!("{name} {field}"), hex(color));
            }
        }
        for (name, t) in [("dark", &crate::term::colors::DARK), ("light", &crate::term::colors::LIGHT)] {
            for (i, v) in t.ansi.iter().enumerate() {
                off(&format!("{name} ansi {i}"), *v);
            }
            for (field, v) in
                [("fg", t.fg), ("bg", t.bg), ("cursor", t.cursor), ("selection_fg", t.selection_fg), ("selection_bg", t.selection_bg)]
            {
                off(&format!("{name} terminal {field}"), v);
            }
        }
    }
}
