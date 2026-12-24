//! What a selection made in the pane's own grid copies.
//!
//! On the alternate screen the CLI places every row itself, and nothing in
//! its output tells a line it wrapped from a line that ended: after a line
//! exactly as wide as the pane the bytes are the same. ConPTY goes further
//! and, repainting after a resize, runs any full row into the next one, which
//! the grid then marks as wrapped (docs/cli-compatibility.md). So there each
//! row is a line of its own: a command split in two fails, one glued from two
//! could run. The CLIs know their own wraps, and a drag they take themselves
//! copies a line whole.

use crate::Provider;
use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;

/// The selection's text: its rows as drawn on the alternate screen, else its
/// lines, a wrapped one whole.
pub(super) fn text(term: &Term<impl EventListener>) -> Option<String> {
    if !term.mode().contains(TermMode::ALT_SCREEN) {
        return term.selection_to_string();
    }
    let selection = term.selection.as_ref()?;
    let range = selection.to_range(term)?;
    let last = term.last_column();
    let rows = (range.start.line.0..=range.end.line.0).map(Line).map(|line| {
        let start = if line == range.start.line { range.start.column } else { Column(0) };
        let end = if line == range.end.line { range.end.column } else { last };
        // The spacer before a wide character wrapped to the next row: with
        // it, alacritty adds a character that is not on this one.
        let spacer = end == last && term.grid()[line][last].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
        match (spacer, start == last) {
            (true, true) => String::new(),
            (true, false) => term.bounds_to_string(Point::new(line, start), Point::new(line, last - 1)),
            (false, _) => term.bounds_to_string(Point::new(line, start), Point::new(line, end)),
        }
    });
    let mut text = rows.collect::<Vec<_>>().join("\n");
    // A triple-click takes the line end with it, as off this screen.
    if selection.ty == SelectionType::Lines {
        text.push('\n');
    }
    Some(text)
}

/// The rows of `text`, copied from a screen whose CLI takes the mouse, where
/// a drag without Shift copies better; None where there is only one.
pub(super) fn rows(text: &str, mode: TermMode) -> Option<usize> {
    let rows = text.lines().count();
    (rows > 1 && mode.contains(TermMode::ALT_SCREEN) && super::mouse::reporting(mode)).then_some(rows)
}

/// Whether the CLI in the pane copies as it selects, None where that is not
/// known. It is what the chat was started with. Claude Code takes it from
/// its account's file, which the start of another chat rewrites once the
/// setting has changed, and whether a running one reads it again is not
/// known: there the setting of `today` has to agree.
pub(super) fn copies_on_select(provider: Provider, started: Option<bool>, today: Option<&str>) -> Option<bool> {
    let today = match today {
        Some("on") => Some(true),
        Some("off") => Some(false),
        _ => None,
    };
    started.filter(|_| provider == Provider::Codex || started == today)
}

/// What the pane says of them. With copy on select off a drag alone copies
/// nothing; with it on the key is left out, as once the CLI has copied it may
/// be ^C to it; not known, the words hold either way. The CLIs are named, for
/// an editor opened from one looks the same to the pane and has ways of its
/// own.
pub(super) fn notice(rows: usize, copies_on_select: Option<bool>) -> String {
    let key = match copies_on_select {
        Some(true) => "",
        Some(false) => ", then Ctrl+C,",
        None => ", then Ctrl+C if nothing was copied,",
    };
    format!("Copied {rows} rows as drawn. In Claude Code and Codex, drag without Shift{key} to copy a wrapped line whole.")
}

#[cfg(test)]
mod tests {
    use super::super::bench::replay;
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::Side;
    use alacritty_terminal::selection::Selection;

    /// What each CLI printed as its pane went from 100 columns to 60, straight
    /// from a Linux PTY and through ConPTY on Windows 11 24H2. Only the
    /// folder, the time and a link's id are made up.
    const CLAUDE_LINUX: &[u8] = include_bytes!("../../../../fixtures/terminal/claude-2.1.358-resized-60-linux.ansi");
    const CLAUDE_CONPTY: &[u8] = include_bytes!("../../../../fixtures/terminal/claude-2.1.358-resized-60-conpty.ansi");
    const CODEX_LINUX: &[u8] = include_bytes!("../../../../fixtures/terminal/codex-0.180.0-resized-60-linux.ansi");
    const CODEX_CONPTY: &[u8] = include_bytes!("../../../../fixtures/terminal/codex-0.180.0-resized-60-conpty.ansi");

    fn select_all(term: &mut Term<VoidListener>) {
        let end = Point::new(term.bottommost_line(), term.last_column());
        let mut all = Selection::new(SelectionType::Simple, Point::new(Line(0), Column(0)), Side::Left);
        all.update(end, Side::Right);
        term.selection = Some(all);
    }

    fn drawn(bytes: &[u8]) -> Term<VoidListener> {
        let mut term = replay(&[b"\x1b[?1049h", bytes].concat(), &[(0, 60, 52)]);
        select_all(&mut term);
        term
    }

    #[test]
    fn rows_a_cli_drew_are_copied_one_by_one() {
        for (name, bytes) in
            [("claude linux", CLAUDE_LINUX), ("claude conpty", CLAUDE_CONPTY), ("codex linux", CODEX_LINUX), ("codex conpty", CODEX_CONPTY)]
        {
            let term = drawn(bytes);
            let copied = text(&term).unwrap();
            let lines: Vec<&str> = copied.split('\n').collect();
            assert_eq!(lines.len(), 52, "{name}: a line for each row\n{copied}");
            for (row, line) in lines.iter().enumerate() {
                let cells: String = (0..60).map(|c| &term.grid()[Line(row as i32)][Column(c)]).map(|cell| cell.c).collect();
                assert_eq!(line.trim_end(), cells.trim_end(), "{name}: row {row}");
            }
            // A line exactly as wide as the pane allows, then one a cell longer.
            let wide = "abcdefghijklmnopqrstuvwxyz".repeat(2);
            let expected = format!("\n  R058_{wide}#\n  next58\n  R059_{wide}a\n  #\n  next59\n");
            assert!(copied.contains(&expected), "{name}:\n{copied}");
            assert!(copied.contains("\n  for f in one two; do\n      echo \"$f\"\n  done\n"), "{name}: an indented block\n{copied}");
            assert!(copied.contains("Item one: docker run"), "{name}: a list\n{copied}");
            assert!(copied.contains("beta"), "{name}: a table\n{copied}");
        }
    }

    /// Why the grid's own marks are not gone by: through ConPTY a real line
    /// end after a full row reads as a wrap. A CLI's own bytes mark none.
    #[test]
    fn conpty_marks_a_real_line_end_as_a_wrap() {
        for bytes in [CLAUDE_CONPTY, CODEX_CONPTY] {
            let joined = drawn(bytes).selection_to_string().unwrap();
            assert!(joined.contains("z#  next58"), "{joined}");
        }
        for bytes in [CLAUDE_LINUX, CODEX_LINUX] {
            let joined = drawn(bytes).selection_to_string().unwrap();
            assert!(joined.contains("z#\n  next58"), "{joined}");
        }
    }

    #[test]
    fn a_line_the_terminal_wrapped_is_copied_whole_off_the_alternate_screen() {
        let mut term = replay(b"one long line\r\nnext", &[(0, 8, 4)]);
        select_all(&mut term);
        assert_eq!(text(&term).unwrap().trim_end(), "one long line\nnext");
        let mut term = replay(b"\x1b[?1049hone long line\r\nnext", &[(0, 8, 4)]);
        select_all(&mut term);
        assert_eq!(text(&term).unwrap().trim_end(), "one long\n line\nnext");
    }

    #[test]
    fn a_wide_character_wrapped_at_the_edge_is_copied_once() {
        let mut term = replay("\x1b[?1049habc\u{4f60}d".as_bytes(), &[(0, 4, 2)]);
        select_all(&mut term);
        assert_eq!(text(&term).unwrap(), "abc\n\u{4f60}d");
        // From the last column on, where the first row has only the spacer.
        let mut rest = Selection::new(SelectionType::Simple, Point::new(Line(0), Column(3)), Side::Left);
        rest.update(Point::new(Line(1), Column(2)), Side::Right);
        term.selection = Some(rest);
        assert_eq!(text(&term).unwrap(), "\n\u{4f60}d");
    }

    #[test]
    fn copy_on_select_is_known_only_where_nothing_can_have_changed_it() {
        for started in [Some(true), Some(false), None] {
            for today in [Some("on"), Some("off"), Some("account"), None] {
                assert_eq!(copies_on_select(Provider::Codex, started, today), started, "a Codex chat keeps its own");
            }
        }
        let claude = |started, today| copies_on_select(Provider::Claude, started, today);
        assert_eq!(claude(Some(true), Some("on")), Some(true));
        assert_eq!(claude(Some(false), Some("off")), Some(false));
        for (started, today) in [(true, Some("off")), (false, Some("on")), (false, Some("account")), (true, None)] {
            assert_eq!(claude(Some(started), today), None, "{started} {today:?}");
        }
        assert_eq!(claude(None, Some("on")), None);
    }

    #[test]
    fn only_rows_of_a_screen_whose_cli_takes_the_mouse_are_remarked_on() {
        let cli = TermMode::ALT_SCREEN | TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(rows("one\ntwo", cli), Some(2));
        assert!(rows("one\n", cli).is_none());
        assert!(rows("one\ntwo", TermMode::ALT_SCREEN).is_none());
        assert!(rows("one\ntwo", TermMode::MOUSE_REPORT_CLICK).is_none());
    }
}
