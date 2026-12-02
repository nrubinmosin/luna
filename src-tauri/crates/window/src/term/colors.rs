//! A cell's colors: the pane's 16-color ramps and defaults, one per theme in
//! the window's Gruvbox look, the xterm 256-color cube and gray
//! ramp, truecolor, a foreground contrast floor, and OSC 4/10/11 overrides.

use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use std::sync::LazyLock;

/// 0xRRGGBB.
pub type Rgb24 = u32;

/// The colors a pane paints with when the program sets none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TermPalette {
    pub ansi: [Rgb24; 16],
    pub fg: Rgb24,
    pub bg: Rgb24,
    pub cursor: Rgb24,
    /// A selected cell's colors, both: Gruvbox's light bg0 on its dark bg2,
    /// in either theme.
    pub selection_fg: Rgb24,
    pub selection_bg: Rgb24,
}

/// Gruvbox's hard contrast (ADR-0036), every entry exact: its own terminal
/// scheme (colors/gruvbox.vim in morhetz/gruvbox, `g:terminal_color_0..15`),
/// which takes slots 0 and 7 from its bg0 and fg4, 1-6 from the neutral
/// colors, 8 from gray, 9-14 from `s:red`..`s:aqua` (the bright colors in the
/// dark scheme, the faded ones in the light) and 15 from fg1. Dark follows it
/// whole. Light follows it for 7, 8 and 9-15; for 1-6 it takes the faded
/// colors, as 9-14 do, because the neutral green, yellow and aqua read at
/// under 3:1 on the light ground, so light 1-6 equal 9-14; and slot 0 is
/// dark0 (#282828) where the scheme has the light ground, which would make
/// black text vanish.
pub const DARK: TermPalette = TermPalette {
    ansi: [
        0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984, //
        0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
    ],
    fg: 0xebdbb2,
    bg: 0x1d2021,
    cursor: 0xfabd2f,
    selection_fg: 0xfbf1c7,
    selection_bg: 0x504945,
};

pub const LIGHT: TermPalette = TermPalette {
    ansi: [
        0x282828, 0x9d0006, 0x79740e, 0xb57614, 0x076678, 0x8f3f71, 0x427b58, 0x7c6f64, //
        0x928374, 0x9d0006, 0x79740e, 0xb57614, 0x076678, 0x8f3f71, 0x427b58, 0x3c3836,
    ],
    fg: 0x282828,
    bg: 0xfbf1c7,
    cursor: 0x3c3836,
    selection_fg: 0xfbf1c7,
    selection_bg: 0x504945,
};

impl TermPalette {
    pub fn of(dark: bool) -> &'static TermPalette {
        if dark { &DARK } else { &LIGHT }
    }

    /// Entry `i` of the xterm 256-color table.
    pub fn indexed(&self, i: u8) -> Rgb24 {
        match i {
            0..=15 => self.ansi[i as usize],
            16..=231 => {
                let i = i as u32 - 16;
                let step = |n: u32| if n == 0 { 0 } else { 55 + n * 40 };
                (step(i / 36) << 16) | (step((i / 6) % 6) << 8) | step(i % 6)
            }
            232..=255 => {
                let g = 8 + (i as u32 - 232) * 10;
                (g << 16) | (g << 8) | g
            }
        }
    }

    pub fn resolve(&self, color: Color, overrides: &Colors) -> Rgb24 {
        match color {
            Color::Spec(c) => pack(c),
            Color::Indexed(i) => overrides[i as usize].map(pack).unwrap_or_else(|| self.indexed(i)),
            Color::Named(n) => {
                if let Some(c) = overrides[n] {
                    return pack(c);
                }
                let i = n as usize;
                if i < 16 {
                    return self.ansi[i];
                }
                match n {
                    NamedColor::Foreground | NamedColor::BrightForeground => self.fg,
                    NamedColor::Background => self.bg,
                    NamedColor::Cursor => self.cursor,
                    NamedColor::DimForeground => dim(self.fg, self.bg),
                    NamedColor::DimBlack => dim(self.ansi[0], self.bg),
                    NamedColor::DimRed => dim(self.ansi[1], self.bg),
                    NamedColor::DimGreen => dim(self.ansi[2], self.bg),
                    NamedColor::DimYellow => dim(self.ansi[3], self.bg),
                    NamedColor::DimBlue => dim(self.ansi[4], self.bg),
                    NamedColor::DimMagenta => dim(self.ansi[5], self.bg),
                    NamedColor::DimCyan => dim(self.ansi[6], self.bg),
                    NamedColor::DimWhite => dim(self.ansi[7], self.bg),
                    _ => self.fg,
                }
            }
        }
    }

    /// What OSC 4/10/11/12 queries are answered with: index 256 the
    /// foreground, 257 the background, 258 the cursor.
    pub fn answer(&self, index: usize, overrides: &Colors) -> Rgb {
        let c = match index {
            256 => self.resolve(Color::Named(NamedColor::Foreground), overrides),
            257 => self.resolve(Color::Named(NamedColor::Background), overrides),
            258 => self.resolve(Color::Named(NamedColor::Cursor), overrides),
            i => self.resolve(Color::Indexed(i.min(255) as u8), overrides),
        };
        Rgb { r: (c >> 16) as u8, g: (c >> 8) as u8, b: c as u8 }
    }
}

fn pack(c: Rgb) -> Rgb24 {
    ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32
}

/// SGR 2 (dim): two thirds of the way from the ground to the color, so dim
/// text fades toward the background in either theme.
pub fn dim(c: Rgb24, ground: Rgb24) -> Rgb24 {
    let mix = |s: u32| {
        let (a, b) = (((c >> s) & 0xff) as i32, ((ground >> s) & 0xff) as i32);
        (b + (a - b) * 2 / 3) as u32
    };
    (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

/// WCAG's AAA for normal text, as the chrome's (ADR-0036), and its AA for
/// dim text. Black or white meets 4.5:1 on any ground; 7:1 they meet on all
/// but mid grays, where the floor gets as close as the pole allows.
const MIN_TEXT_CONTRAST: f32 = 7.0;
const MIN_DIM_CONTRAST: f32 = 4.5;
/// An almost invisible color on the theme's ground reads like ordinary text:
/// black on Gruvbox's dark ground (#1d2021) is 1.25:1.
const THEME_FALLBACK_CONTRAST: f32 = 1.3;

static LINEAR_SRGB: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let v = i as f32 / 255.;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    })
});

fn luminance(c: Rgb24) -> f32 {
    let table = &*LINEAR_SRGB;
    let ch = |s: u32| table[((c >> s) & 0xff) as usize];
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
}

fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable_foreground(fg: Rgb24, ground: f32, minimum: f32) -> Rgb24 {
    if contrast(luminance(fg), ground) >= minimum {
        return fg;
    }

    // Blend toward the pole with more room for contrast. Search the quantized
    // blend for the first color that meets the floor, retaining the hue.
    let pole = if contrast(0., ground) >= contrast(1., ground) { 0 } else { 255 };
    let blend = |step: i32| {
        let ch = |s: u32| {
            let value = ((fg >> s) & 0xff) as i32;
            (value + (pole - value) * step / 255) as u32
        };
        (ch(16) << 16) | (ch(8) << 8) | ch(0)
    };
    let (mut lo, mut hi) = (1, 255);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if contrast(luminance(blend(mid)), ground) >= minimum {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    blend(lo)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ContrastInput {
    fg: Rgb24,
    bg: Rgb24,
    undimmed_fg: Rgb24,
    dimmed: bool,
}

/// The last eligible colors in this snapshot, reused across runs of text.
pub(super) struct ForegroundContrast<'a> {
    palette: &'a TermPalette,
    last: Option<(ContrastInput, Rgb24)>,
}

impl<'a> ForegroundContrast<'a> {
    pub fn new(palette: &'a TermPalette) -> Self {
        Self { palette, last: None }
    }

    /// All three colors are in their painted roles, including in reverse video.
    #[inline]
    pub fn apply(&mut self, cell: &Cell, fg: Rgb24, bg: Rgb24, undimmed_fg: Rgb24) -> Rgb24 {
        let extended = |color| matches!(color, Color::Spec(_) | Color::Indexed(16..=255));
        if !(extended(cell.fg) || (cell.flags.contains(Flags::INVERSE) && extended(cell.bg))) {
            return fg;
        }
        // Equal, explicitly supplied colors can be used to paint solid blocks.
        if fg == bg && cell.fg != Color::Named(NamedColor::Foreground) && cell.bg != Color::Named(NamedColor::Background) {
            return fg;
        }
        let dimmed = cell.flags.contains(Flags::DIM);
        let key = ContrastInput { fg, bg, undimmed_fg, dimmed };
        if let Some((last, adjusted)) = self.last
            && last == key
        {
            return adjusted;
        }
        let ground = luminance(bg);
        // Use the unfaded color for this decision so dimming a near miss
        // cannot switch it to the stronger theme fallback.
        let adjusted = if bg == self.palette.bg && contrast(luminance(undimmed_fg), ground) <= THEME_FALLBACK_CONTRAST {
            if dimmed { dim(self.palette.fg, bg) } else { self.palette.fg }
        } else {
            readable_foreground(fg, ground, if dimmed { MIN_DIM_CONTRAST } else { MIN_TEXT_CONTRAST })
        };
        self.last = Some((key, adjusted));
        adjusted
    }
}

pub fn hsla(c: Rgb24) -> gpui::Hsla {
    gpui::rgb(c).into()
}

#[cfg(test)]
pub(super) fn contrast_ratio(a: Rgb24, b: Rgb24) -> f32 {
    contrast(luminance(a), luminance(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_256_color_table() {
        assert_eq!(DARK.indexed(16), 0x000000);
        assert_eq!(DARK.indexed(21), 0x0000ff);
        assert_eq!(DARK.indexed(196), 0xff0000);
        assert_eq!(DARK.indexed(231), 0xffffff);
        assert_eq!(LIGHT.indexed(232), 0x080808);
        assert_eq!(LIGHT.indexed(255), 0xeeeeee);
        assert_eq!(LIGHT.indexed(1), LIGHT.ansi[1]);
    }

    #[test]
    fn truecolor_and_overrides() {
        let mut o = Colors::default();
        assert_eq!(DARK.resolve(Color::Spec(Rgb { r: 1, g: 2, b: 3 }), &o), 0x010203);
        o[1] = Some(Rgb { r: 0xaa, g: 0, b: 0 });
        assert_eq!(DARK.resolve(Color::Indexed(1), &o), 0xaa0000);
        assert_eq!(DARK.resolve(Color::Named(NamedColor::Red), &o), 0xaa0000);
        assert_eq!(DARK.resolve(Color::Named(NamedColor::Background), &o), DARK.bg);
        // OSC 11 sets the background, and a query answers with it.
        o[NamedColor::Background] = Some(Rgb { r: 0x10, g: 0x20, b: 0x30 });
        assert_eq!(LIGHT.resolve(Color::Named(NamedColor::Background), &o), 0x102030);
        assert_eq!(LIGHT.answer(257, &o), Rgb { r: 0x10, g: 0x20, b: 0x30 });
        assert_eq!(LIGHT.answer(256, &o), Rgb { r: 0x28, g: 0x28, b: 0x28 });
    }

    #[test]
    fn dim_fades_toward_the_ground() {
        assert_eq!(dim(0xffffff, 0x000000), 0xaaaaaa);
        assert_eq!(dim(0x000000, 0xffffff), 0x555555);
    }

    /// The default text reads on the pane's ground at 7:1 or better, each
    /// colored entry at 3:1 (WCAG's floor for large text and graphics: exact
    /// Gruvbox cannot give more, its neutral red is 2.996:1 on the dark
    /// ground; a program's own colors still get 7:1, `ForegroundContrast`);
    /// the selection and the cursor stand out.
    #[test]
    fn colors_are_legible_on_their_ground() {
        for p in [&DARK, &LIGHT] {
            assert!(contrast_ratio(p.fg, p.bg) >= 7.0, "{p:?}");
            for i in (1..7).chain(9..15) {
                assert!(contrast_ratio(p.ansi[i], p.bg) >= 2.99, "{i} in {p:?}");
            }
            assert!(contrast_ratio(p.selection_fg, p.selection_bg) >= 7.0, "{p:?}");
            assert!(contrast_ratio(p.cursor, p.bg) >= 7.0, "{p:?}");
        }
    }
}
