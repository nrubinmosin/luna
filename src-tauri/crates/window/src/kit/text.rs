//! Show invisible Unicode characters in labels for paths and settings values,
//! and a text's `**bold**` parts.

use gpui::{FontWeight, HighlightStyle, Hsla, StyledText};

/// `text` with what stands between `**` bold and in `strong`.
pub(crate) fn bold(text: &str, strong: Hsla) -> StyledText {
    let strong = HighlightStyle { color: Some(strong), font_weight: Some(FontWeight::BOLD), ..Default::default() };
    let (mut plain, mut marked) = (String::new(), Vec::new());
    for (i, part) in text.split("**").enumerate() {
        let from = plain.len();
        plain.push_str(part);
        if i % 2 == 1 {
            marked.push((from..plain.len(), strong));
        }
    }
    StyledText::new(plain).with_highlights(marked)
}

pub(crate) fn unsafe_text(c: char) -> bool {
    use regex_syntax::hir::{Class, ClassUnicode, HirKind};
    use std::{cmp::Ordering, sync::LazyLock};
    static UNSAFE: LazyLock<ClassUnicode> = LazyLock::new(|| {
        // A Rust char cannot hold a surrogate. The Unicode property tables
        // supply the remaining invisible classes, including variation selectors.
        let rule = r"[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Zs}\p{Co}\p{Cn}\p{Default_Ignorable_Code_Point}]";
        let hir = regex_syntax::Parser::new().parse(rule).expect("Unicode display classes");
        let HirKind::Class(Class::Unicode(ranges)) = hir.into_kind() else { unreachable!("Unicode class") };
        ranges
    });
    if c.is_ascii() {
        return c.is_ascii_control();
    }
    UNSAFE
        .ranges()
        .binary_search_by(|range| {
            if range.end() < c {
                Ordering::Less
            } else if range.start() > c {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        })
        .is_ok()
}

pub fn visible(text: &str) -> String {
    let mut result = String::new();
    for c in text.chars() {
        if unsafe_text(c) {
            result.extend(c.escape_unicode());
        } else {
            result.push(c);
        }
    }
    result
}

/// A run of spaces longer than this is counted instead of drawn: it could push
/// what follows out of sight, or to where a line of the dialog's own begins.
pub(crate) const SPACES: usize = 40;

/// `s` on one line as it is, but for line breaks and characters that show as
/// nothing or turn the text around, which are spelled out.
pub fn show(s: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || (c.is_whitespace() && c != ' ')
            || matches!(c,
                '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    let mut out = String::with_capacity(s.len());
    let mut spaces = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ' ' {
            spaces += 1;
            if chars.peek() == Some(&' ') {
                continue;
            }
            match spaces {
                n if n > SPACES => out.push_str(&format!("[{n} spaces]")),
                n => out.extend(std::iter::repeat_n(' ', n)),
            }
            spaces = 0;
        } else if matches!(c, '\n' | '\r' | '\t') {
            out.extend(c.escape_default());
        } else if hidden(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}
