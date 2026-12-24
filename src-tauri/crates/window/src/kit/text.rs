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
