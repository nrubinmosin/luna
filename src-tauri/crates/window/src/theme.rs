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

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Gruvbox's faded blue and its light fg0 (bg0 in the dark scheme): 5.8:1.
const SEL_BG: u32 = 0x076678;
const SEL_FG: u32 = 0xfbf1c7;

/// The colors every view paints with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Controls and bars.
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
    /// What the panes sit on.
    pub board: Hsla,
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
            surface: c(0xf2e5bc),  // bg0_s
            text: c(0x1d2021),     // dark bg0_h, 13:1 on surface
            text_dim: c(0x3c3836), // fg1, 9.3:1 on surface
            hi: c(0xf9f5d7),       // bg0_h
            lo: c(0x7c6f64),       // fg4
            frame: c(0x7c6f64),
            title_bg: c(0xf2e5bc), // bg0_s
            title_fg: c(0x1d2021),
            sel_bg: c(SEL_BG),
            sel_fg: c(SEL_FG),
            // A step darker than the panes and their terminals' bg0_h.
            board: c(0xebdbb2), // bg1
            well: c(0xf9f5d7),
            on_status: c(0x1d2021),
            ok: c(0xb8bb26),
            attention: c(0xfabd2f),
            info: c(0x8ec07c),
            error: c(0xfb4934),
        }
    }

    pub fn of(dark: bool) -> Palette {
        if dark { Palette::dark() } else { Palette::light() }
    }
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
        k.muted_foreground = p.text_dim;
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
        k.title_bar = p.title_bg;
        k.title_bar_border = p.frame;
        k.window_border = p.frame;
        k.overlay = p.frame.opacity(0.4);
        k.scrollbar = p.well;
        k.scrollbar_thumb = p.hi;
        k.scrollbar_thumb_hover = p.hi;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG's contrast ratio of two colors.
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let lum = |c: Hsla| {
            let c = c.to_rgb();
            let ch = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// Body text at 7:1 (WCAG AAA); the black on a status fill, bold and
    /// short, at 4.5:1 (AA) at least, which a red that still reads as red
    /// allows.
    #[test]
    fn text_is_legible_on_its_ground() {
        for p in [Palette::dark(), Palette::light()] {
            assert!(contrast(p.text, p.surface) >= 7.0, "{p:?}");
            assert!(contrast(p.text_dim, p.surface) >= 7.0, "{p:?}");
            assert!(contrast(p.title_fg, p.title_bg) >= 7.0, "{p:?}");
            // Bold and short, on a gel: AA.
            assert!(contrast(p.sel_fg, p.sel_bg) >= 4.5, "{p:?}");
            for fill in [p.ok, p.attention, p.info, p.error] {
                assert!(contrast(p.on_status, fill) >= 4.5, "{fill:?} in {p:?}");
            }
        }
    }

    fn hex(c: Hsla) -> u32 {
        let c = c.to_rgb();
        let ch = |v: f32| (v * 255.).round() as u32;
        (ch(c.r) << 16) | (ch(c.g) << 8) | ch(c.b)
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
