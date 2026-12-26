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

/// Whether `c` draws nothing, cannot be told from another character or turns
/// the text around it: the one rule for what a text shown for a decision, a
/// name or a path spells out (`show` and `visible` here, Review's `escaped`).
/// A plain space passes; a long run of them is the caller's to count.
pub fn unsafe_text(c: char) -> bool {
    use regex_syntax::hir::{Class, ClassUnicode, HirKind};
    use std::{cmp::Ordering, sync::LazyLock};
    static UNSAFE: LazyLock<ClassUnicode> = LazyLock::new(|| {
        // A Rust char cannot hold a surrogate. The Unicode property tables
        // supply the remaining invisible classes, including variation selectors.
        // U+2800 is a sign to them, the Braille pattern with no dots.
        let rule = r"[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Zs}\p{Co}\p{Cn}\p{Default_Ignorable_Code_Point}\x{2800}]";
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

/// Whether `c` belongs to a script written from right to left, by the blocks
/// Unicode keeps for them.
fn right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefe}' | '\u{10800}'..='\u{10fff}'
        | '\u{1e800}'..='\u{1efff}')
}

/// Whether `rest` opens with what `show` writes for something else: a character
/// by its number, or a gap by its count.
fn reads_as_spelled(rest: &str) -> bool {
    let counted = |rest: &str, what: &str| -> Option<usize> {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        (digits > 0 && rest[digits..].starts_with(what)).then_some(digits + what.len())
    };
    if rest.starts_with("\\u{") {
        return true;
    }
    let Some(gap) = rest.strip_prefix('[') else { return false };
    counted(gap, " spaces]").is_some()
        || counted(gap, " tabs]").is_some()
        || counted(gap, " tabs and ").is_some_and(|at| counted(&gap[at..], " spaces]").is_some())
}

/// `s` on one line as it is, but for line breaks, what `unsafe_text` names and
/// right-to-left letters, which are spelled out: for a command or a path a
/// person allows, which is read in the text's own order. On the screen that of
/// such letters is the system's, and not the same on each.
///
/// No two texts are shown alike. All is spelled by number, a line break too
/// (`\u{a}`): a `\n` is part of many a Windows path, which stays as it is. A
/// text that spells such a thing itself has the first character of it spelled
/// out (`\u{5c}u{a}`).
pub fn show(s: &str) -> String {
    show_to(s, s.len())
}

/// `show` for the first `end` bytes of `s`, read with what follows them.
pub(crate) fn show_to(s: &str, end: usize) -> String {
    let mut out = String::with_capacity(end);
    let mut spaces = 0;
    let mut chars = s[..end].char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == ' ' {
            spaces += 1;
            if chars.peek().is_some_and(|(_, next)| *next == ' ') {
                continue;
            }
            match spaces {
                n if n > SPACES => out.push_str(&format!("[{n} spaces]")),
                n => out.extend(std::iter::repeat_n(' ', n)),
            }
            spaces = 0;
        } else if unsafe_text(c) || right_to_left(c) || matches!(c, '\\' | '[') && reads_as_spelled(&s[at..]) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_draws_nothing_is_spelled_out_wherever_a_text_is_shown() {
        // Blanks that are letters or signs, shorthand and musical format
        // controls, a joiner, a selector, an override, spaces of other widths.
        for c in
            "\u{115f}\u{1160}\u{2800}\u{3164}\u{ffa0}\u{1bca0}\u{1bca3}\u{1d173}\u{1d17a}\u{200d}\u{fe0f}\u{202e}\u{a0}\u{3000}".chars()
        {
            assert!(unsafe_text(c), "{c:?}");
            let spelled = format!("a{}b", c.escape_unicode());
            assert_eq!((show(&format!("a{c}b")), visible(&format!("a{c}b"))), (spelled.clone(), spelled));
        }
        for text in ["a b", "Fólder", "\u{434}\u{430}", "\u{30c7}\u{30fc}", "✓ 🎉"] {
            assert_eq!((show(text), visible(text)), (text.into(), text.into()));
        }
        // Letters whose order on the screen is not theirs in the text: in what
        // is allowed, not in every label.
        let path = "/srv/\u{5d0}\u{5d1}/\u{627}/build";
        assert_eq!((show(path), visible(path)), (r"/srv/\u{5d0}\u{5d1}/\u{627}/build".into(), path.into()));
    }

    #[test]
    fn a_character_spelled_out_is_not_shown_as_a_text_that_spells_it() {
        let wide = " ".repeat(SPACES + 1);
        for (hidden, typed) in [
            ("rm a\u{202e}b".to_string(), r"rm a\u{202e}b".to_string()),
            ("a\nb".into(), r"a\nb".into()),
            ("a\nb".into(), r"a\u{a}b".into()),
            ("a\tb\r".into(), r"a\tb\r".into()),
            ("a\\\nb".into(), r"a\\u{a}b".into()),
            ("a\\\nb".into(), r"a\\nb".into()),
            ("/\u{5d0}/x".into(), r"/\u{5d0}/x".into()),
            (format!("a{wide}b"), format!("a[{} spaces]b", SPACES + 1)),
            // What `show` makes of the text, typed.
            (r"a\u{a}".into(), show(r"a\u{a}")),
            (format!("a[{} spaces]", SPACES + 1), show(&format!("a[{} spaces]", SPACES + 1))),
        ] {
            assert_ne!(show(&hidden), show(&typed), "{typed}");
        }
        assert_eq!(show("a\nb"), r"a\u{a}b");
        assert_eq!(show(r"a\u{a}b"), r"a\u{5c}u{a}b");
        assert_eq!(show("a[90 spaces]"), r"a\u{5b}90 spaces]");
        // What only looks a little like it stays: paths, patterns, code.
        for text in
            [r"C:\new\tools\release\user", r"\\files\team\u", r"printf 'a\n\tb' | grep '[0-9 ]\{2\}'", "[2 files]", "a[9]", r"\u00e9"]
        {
            assert_eq!(show(text), text);
        }
        // Read with what follows it, where a line is shown in parts.
        assert_eq!((show_to("[90 tabs]", 3), show_to("[90 cats]", 3)), (r"\u{5b}90".into(), "[90".into()));
    }
}
