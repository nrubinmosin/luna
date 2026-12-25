//! File references in the cells under the pointer. Hover parses the grid;
//! a deliberate click asks the host to check the file. Paths follow the rules
//! of the machine that holds the file, which is not always the one that runs
//! the window: an environment's are Linux paths on Windows too.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode};
use gpui::Modifiers;
use std::ops::Range;

const MAX_CELLS: usize = 4096;
const MAX_PATH: usize = 4096;
const MAX_LINE_BYTES: usize = 4 * MAX_CELLS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Link {
    pub cells: Range<usize>,
    pub path: String,
    pub line: Option<u32>,
}

impl Link {
    pub(super) fn preview_text(&self) -> String {
        format!("File: {}", self.display_target())
    }

    pub(super) fn display_target(&self) -> String {
        let mut shown = String::new();
        for ch in self.path.chars() {
            // An ASCII spelling keeps even strong right-to-left characters
            // from changing the order in which the destination is displayed.
            if ch.is_ascii() {
                shown.extend(ch.escape_debug());
            } else {
                shown.extend(ch.escape_unicode());
            }
        }
        if let Some(line) = self.line {
            use std::fmt::Write as _;
            let _ = write!(shown, ":{line}");
        }
        shown
    }
}

pub(super) fn modifier(mods: Modifiers) -> bool {
    if cfg!(target_os = "macos") { mods.platform } else { mods.control }
}

pub(super) fn at(
    term: &Term<impl EventListener>,
    col: usize,
    row: usize,
    folder: &str,
    history_truncated: bool,
    windows: bool,
) -> Option<Link> {
    if col >= term.columns() || row >= term.screen_lines() {
        return None;
    }
    let cols = term.columns();
    let grid = term.grid();
    let offset = grid.display_offset() as i32;
    let cell = |i: usize| &grid[Line((i / cols) as i32 - offset)][Column(i % cols)];
    let wraps = |r: usize| cell((r + 1) * cols - 1).flags.contains(Flags::WRAPLINE);
    let mut first = row;
    let mut last = row;
    while first > 0 && wraps(first - 1) {
        first -= 1;
        if (row - first + 1) * cols > MAX_CELLS {
            return None;
        }
    }
    while last + 1 < term.screen_lines() && wraps(last) {
        last += 1;
        if (last - first + 1) * cols > MAX_CELLS {
            return None;
        }
    }
    // Never turn a clipped suffix or prefix into a different valid path.
    let before = Line(first as i32 - offset - 1);
    let oldest = grid.topmost_line();
    let clipped_top = if before >= oldest {
        grid[before][Column(cols - 1)].flags.contains(Flags::WRAPLINE)
    } else {
        !term.mode().contains(TermMode::ALT_SCREEN) && (grid.history_size() >= super::parser::SCROLLBACK || history_truncated)
    };
    if clipped_top || wraps(last) {
        return None;
    }
    let start = first * cols;
    let end = (last + 1) * cols;
    if end - start > MAX_CELLS {
        return None;
    }
    let hit = row * cols + col;
    if cell(hit).flags.contains(Flags::HIDDEN) {
        return None;
    }
    if let Some(hyperlink) = cell(hit).hyperlink() {
        let path = file_uri(hyperlink.uri(), windows)?;
        let same = |i: usize| cell(i).hyperlink().is_some_and(|other| other.uri() == hyperlink.uri());
        let left = (start..hit).rev().take_while(|&i| same(i)).last().unwrap_or(hit);
        let right = (hit + 1..end).take_while(|&i| same(i)).last().unwrap_or(hit) + 1;
        return Some(Link { cells: left..right, path, line: None });
    }

    let mut text = String::new();
    let mut positions: Vec<(usize, usize)> = Vec::new();
    let mut hit_byte = None;
    for i in start..end {
        let c = cell(i);
        if c.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        if i == hit {
            hit_byte = Some(if c.flags.contains(Flags::WIDE_CHAR_SPACER) { positions.last()?.0 } else { text.len() });
        }
        if c.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        positions.push((text.len(), i));
        if c.flags.contains(Flags::HIDDEN) || c.hyperlink().is_some() {
            text.push(' ');
            continue;
        }
        text.push(c.c);
        if let Some(marks) = c.zerowidth() {
            for &mark in marks {
                if text.len() + mark.len_utf8() > MAX_LINE_BYTES {
                    return None;
                }
                text.push(mark);
            }
        }
    }
    let range = token_at(&text, hit_byte?)?;
    let (path, line) = target(&text[range.clone()], folder, windows)?;
    let column = |byte| positions.binary_search_by_key(&byte, |&(b, _)| b).ok().map_or(end, |i| positions[i].1);
    Some(Link { cells: column(range.start)..column(range.end), path, line })
}

/// Quoted paths can contain spaces. Paired quotes must start at a token
/// boundary so apostrophes inside ordinary names remain part of the name.
fn token_at(text: &str, hit: usize) -> Option<Range<usize>> {
    let delim = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '`' | '"' | '[' | ']' | '(' | ')' | '<' | '>' | '|');
    let mut at = 0;
    while at <= hit && at < text.len() {
        let tail = &text[at..];
        let ch = tail.chars().next()?;
        if matches!(ch, '`' | '"' | '\'')
            && let Some(stop) = tail[1..].find(ch)
        {
            let range = at + 1..at + 1 + stop;
            if range.contains(&hit) {
                return Some(range);
            }
            at = range.end + 1;
        } else if delim(ch) {
            at += ch.len_utf8();
        } else {
            // URI components can contain punctuation such as parentheses.
            let stop = if file_scheme(tail) {
                tail.find(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '`' | '"' | '<' | '>'))
            } else {
                tail.find(delim)
            }
            .unwrap_or(tail.len());
            let range = at..at + stop;
            if range.contains(&hit) {
                return Some(range);
            }
            at += stop;
        }
    }
    None
}

fn file_scheme(text: &str) -> bool {
    text.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("file://"))
}

fn target(text: &str, folder: &str, windows: bool) -> Option<(String, Option<u32>)> {
    if text.is_empty() || text.len() > MAX_PATH || text.chars().any(char::is_control) {
        return None;
    }
    if file_scheme(text) {
        return Some((file_uri(text, windows)?, None));
    }
    let (name, line) = location(text);
    if !looks_like_path(name) {
        return None;
    }
    Some((local_path(name, folder, windows)?, line))
}

fn looks_like_path(name: &str) -> bool {
    if name.chars().all(|ch| ch.is_ascii_punctuation() || ch.is_whitespace()) {
        return false;
    }
    if name.contains(['/', '\\']) {
        return true;
    }
    // A dotted token alone can also be an email address or a version number.
    !name.contains('@')
        && name.rsplit_once('.').is_some_and(|(_, suffix)| !suffix.is_empty())
        && !name.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.')
}

/// An absolute path taken apart by the rules of the machine that holds it.
/// `std::path` knows only those of the machine this was built for.
struct Place {
    root: String,
    names: Vec<String>,
    windows: bool,
}

impl Place {
    fn separator(windows: bool) -> impl Fn(char) -> bool {
        move |c| c == '/' || (windows && c == '\\')
    }

    /// The length of the root an absolute path starts with.
    fn root(path: &str, windows: bool) -> Option<usize> {
        match path.as_bytes() {
            _ if network_name(path) => None,
            [letter, b':', b'/' | b'\\', ..] if windows => letter.is_ascii_alphabetic().then_some(3),
            [b'/', ..] if !windows => Some(1),
            _ => None,
        }
    }

    fn of(path: &str, windows: bool) -> Option<Self> {
        let start = Self::root(path, windows)?;
        let root = if windows { format!("{}\\", &path[..2]) } else { "/".to_owned() };
        let mut place = Self { root, names: Vec::new(), windows };
        place.enter(&path[start..])?;
        Some(place)
    }

    /// Goes down a relative path, never up. None for a name that is none on
    /// that machine: a colon on Windows opens a drive or a stream.
    fn enter(&mut self, path: &str) -> Option<()> {
        for name in path.split(Self::separator(self.windows)).filter(|name| !matches!(*name, "" | ".")) {
            if name == ".." || (self.windows && name.contains(':')) {
                return None;
            }
            self.names.push(name.to_owned());
        }
        Some(())
    }

    /// The path of a file: None for the root itself.
    fn text(self) -> Option<String> {
        let separator = if self.windows { "\\" } else { "/" };
        (!self.names.is_empty()).then(|| self.root + &self.names.join(separator))
    }
}

fn local_path(name: &str, folder: &str, windows: bool) -> Option<String> {
    if name.contains("://") || network_name(name) || name.ends_with(Place::separator(windows)) {
        return None;
    }
    if Place::root(name, windows).is_some() {
        return Place::of(name, windows)?.text();
    }
    if name.starts_with(Place::separator(windows)) {
        return None;
    }
    let mut place = Place::of(folder, windows)?;
    place.enter(name)?;
    place.text()
}

/// Resolve URL escaping and dot segments before the host's held walk. A
/// fragment never forms part of the name passed to the reader.
pub(crate) fn markdown_target(destination: &str, current: &str, windows: bool) -> Result<String, &'static str> {
    let bad = "This link has an invalid local file path.";
    let (name, fragment) = destination.split_once('#').map_or((destination, None), |(name, tail)| (name, Some(tail)));
    if name.is_empty() && fragment.is_some() {
        return Ok(current.to_owned());
    }
    if name.is_empty() || name.len() > MAX_PATH || name.contains(['?', '\\']) || name.chars().any(char::is_control) {
        return Err(bad);
    }
    let uri = file_scheme(name);
    let name = if uri { name[7..].strip_prefix('/').ok_or("File links cannot name a network authority.")? } else { name };
    if network_name(name) || (uri && name.starts_with('/')) {
        return Err("File links cannot name a network authority.");
    }
    let (mut place, rest) = if windows && let Some(root) = Place::root(name, windows) {
        (Place::of(&name[..root], windows).ok_or(bad)?, &name[root..])
    } else if !windows && (uri || name.starts_with('/')) {
        (Place::of("/", windows).ok_or(bad)?, name.strip_prefix('/').unwrap_or(name))
    } else if uri || name.starts_with('/') || name.contains(':') {
        return Err("Only local file URIs and paths open in the viewer.");
    } else {
        let mut place = Place::of(current, windows).ok_or(bad)?;
        place.names.pop().ok_or(bad)?;
        (place, name)
    };
    for part in rest.split('/') {
        match decode_component(part, windows).ok_or(bad)?.as_str() {
            "." => {}
            ".." if place.names.pop().is_none() => return Err("This link goes above the filesystem root."),
            ".." => {}
            name => place.names.push(name.to_owned()),
        }
    }
    place.text().ok_or(bad)
}

fn network_name(path: &str) -> bool {
    matches!(path.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..])
}

/// Read the original URI spelling, before a URL parser can fold dot
/// segments, turn a backslash into a separator, or normalize an authority.
fn file_uri(uri: &str, windows: bool) -> Option<String> {
    if uri.len() > MAX_PATH || !uri.get(..8)?.eq_ignore_ascii_case("file:///") || uri.contains(['?', '#', '\\']) {
        return None;
    }
    // The slash before the path is a Linux path's own.
    let path = &uri[if windows { 8 } else { 7 }..];
    let root = Place::root(path, windows)?;
    let mut place = Place::of(&path[..root], windows)?;
    for part in path[root..].split('/') {
        place.names.push(uri_component(part, windows)?);
    }
    place.text()
}

fn uri_component(part: &str, windows: bool) -> Option<String> {
    let decoded = decode_component(part, windows)?;
    (!matches!(decoded.as_str(), "." | "..")).then_some(decoded)
}

fn decode_component(part: &str, windows: bool) -> Option<String> {
    let mut bytes = part.bytes();
    let mut decoded = Vec::with_capacity(part.len());
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            let byte = (hi * 16 + lo) as u8;
            if matches!(byte, b'/' | b'\\' | b':') {
                return None;
            }
            decoded.push(byte);
        } else {
            decoded.push(byte);
        }
    }
    let part = String::from_utf8(decoded).ok()?;
    if part.is_empty() || (windows && part.contains(':')) || part.chars().any(char::is_control) {
        return None;
    }
    Some(part)
}

fn location(text: &str) -> (&str, Option<u32>) {
    fn number(s: &str) -> Option<(&str, u32)> {
        let (head, end) = s.rsplit_once(':')?;
        let n = end.parse().ok()?;
        (n > 0 && !head.is_empty()).then_some((head, n))
    }
    match number(text) {
        Some((head, n)) => number(head).map_or((head, Some(n)), |(name, line)| (name, Some(line))),
        None => (text, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    const HERE: bool = cfg!(windows);

    fn target(text: &str, folder: &str) -> Option<(String, Option<u32>)> {
        super::target(text, folder, HERE)
    }

    fn file_uri(uri: &str) -> Option<String> {
        super::file_uri(uri, HERE)
    }

    fn at(term: &Term<impl EventListener>, col: usize, row: usize, folder: &str, truncated: bool) -> Option<Link> {
        super::at(term, col, row, folder, truncated, HERE)
    }

    /// Whatever machine the window runs on, an environment's paths are read
    /// as Linux reads them and This PC's as this PC does.
    #[test]
    fn terminal_file_links_follow_the_rules_of_the_machine_with_the_file() {
        let linux = |text| super::target(text, "/home/agent/projects/site", false);
        let site = |name: &str| Some((format!("/home/agent/projects/site/{name}"), None));
        assert_eq!(linux("src/main.rs:19:3"), Some(("/home/agent/projects/site/src/main.rs".into(), Some(19))));
        assert_eq!(linux("./src//./main.rs"), site("src/main.rs"));
        assert_eq!(linux("/etc/hosts"), Some(("/etc/hosts".into(), None)));
        assert_eq!(linux("file:///home/agent/a%20b.txt"), Some(("/home/agent/a b.txt".into(), None)));
        // Names on Linux, and never a drive of This PC.
        assert_eq!(linux(r"C:\Windows\win.ini"), site(r"C:\Windows\win.ini"));
        assert_eq!(linux("C:/Windows/win.ini"), site("C:/Windows/win.ini"));
        assert_eq!(linux("file:///C:/Windows/win.ini"), Some(("/C:/Windows/win.ini".into(), None)));
        for refused in [
            "../notes.txt",
            "/work/../etc/hosts",
            "//server/share/a.txt",
            r"\\server\share\a.txt",
            "file://server/a.txt",
            "src/",
            "/",
            "/.",
        ] {
            assert_eq!(linux(refused), None, "{refused}");
        }
        for folder in ["", "projects", r"C:\work", "//server/share", "/work/../etc"] {
            assert_eq!(super::target("notes.txt", folder, false), None, "{folder}");
        }

        let windows = |text| super::target(text, r"C:\work", true).map(|(path, _)| path);
        assert_eq!(windows("src/main.rs").as_deref(), Some(r"C:\work\src\main.rs"));
        assert_eq!(windows("D:/notes.txt").as_deref(), Some(r"D:\notes.txt"));
        assert_eq!(windows("file:///D:/notes.txt").as_deref(), Some(r"D:\notes.txt"));
        for refused in ["/etc/hosts", r"\notes.txt", "D:notes.txt", "a.txt:stream", "file:///etc/hosts", r"..\notes.txt"] {
            assert_eq!(windows(refused), None, "{refused}");
        }
    }

    #[test]
    fn markdown_links_stay_on_the_machine_with_the_file() {
        let linux = |link| markdown_target(link, "/home/agent/projects/site/README.md", false);
        assert_eq!(linux("docs/a.md#top").unwrap(), "/home/agent/projects/site/docs/a.md");
        assert_eq!(linux("../notes.txt").unwrap(), "/home/agent/projects/notes.txt");
        assert_eq!(linux("/etc/hosts").unwrap(), "/etc/hosts");
        assert_eq!(linux("file:///etc/hosts").unwrap(), "/etc/hosts");
        assert_eq!(linux("#top").unwrap(), "/home/agent/projects/site/README.md");
        assert_eq!(linux("file:///C:/Windows/win.ini").unwrap(), "/C:/Windows/win.ini");
        for refused in [
            "C:/Windows/win.ini",
            r"C:\Windows\win.ini",
            "//server/share/a.txt",
            "file://server/a.txt",
            "https://example.com/a.txt",
            "../../../../../a.txt",
            "/",
            "docs/",
            "a%2fb.txt",
            "",
        ] {
            assert!(linux(refused).is_err(), "{refused}");
        }
        let windows = |link| markdown_target(link, r"C:\work\README.md", true);
        assert_eq!(windows("docs/a.md").unwrap(), r"C:\work\docs\a.md");
        assert_eq!(windows("D:/a.md").unwrap(), r"D:\a.md");
        assert!(windows("/etc/hosts").is_err() && windows("file:///etc/hosts").is_err());
    }

    #[test]
    fn terminal_file_links_require_a_path_like_token() {
        let cwd = if cfg!(windows) { r"C:\work\repo" } else { "/work/repo" };
        for (token, name, line) in [
            ("price.py", "price.py", None),
            (".env", ".env", None),
            ("README.md", "README.md", None),
            ("src/Makefile", "src/Makefile", None),
            (r"src\Makefile", r"src\Makefile", None),
            ("~/Makefile", "~/Makefile", None),
            ("price.py:5", "price.py", Some(5)),
            ("src/Makefile:19:3", "src/Makefile", Some(19)),
        ] {
            let expected: PathBuf = Path::new(cwd).join(name).components().collect();
            assert_eq!(target(token, cwd), Some((expected.into_os_string().into_string().unwrap(), line)), "{token}");
        }
        let absolute = if cfg!(windows) { r"C:\work\Makefile" } else { "/work/Makefile" };
        assert_eq!(target(absolute, cwd), Some((absolute.into(), None)));
        for token in [
            "price",
            "Makefile",
            "price.",
            "price:12",
            "Makefile:12:3",
            "!",
            "...",
            ".!?",
            "./_",
            "1.2",
            "1.2.3",
            "1.2.3:12:3",
            "https://example.com/file.rs",
            "ftp://example.com/file.rs",
            "dev@example.com",
            "mailto:dev@example.com",
        ] {
            assert_eq!(target(token, cwd), None, "{token}");
        }
    }

    #[test]
    fn terminal_file_links_parse_location_quotes_and_file_urls() {
        let cwd = if cfg!(windows) { r"C:\work\repo" } else { "/work/repo" };
        let expected = Path::new(cwd).join("src").join("main.rs").to_str().unwrap().to_owned();
        assert_eq!(target("src/main.rs:19:3", cwd), Some((expected.clone(), Some(19))));
        let uri = if cfg!(windows) { "file:///C:/work/repo/src/main.rs" } else { "file:///work/repo/src/main.rs" };
        assert_eq!(target(uri, ""), Some((expected, None)));
        assert!(target("file://remote/share/file.rs", cwd).is_none());
        assert!(target("https://example.com/file.rs", cwd).is_none());
        let literal = if cfg!(windows) { "file:///C:/tmp/report(v2).txt" } else { "file:///tmp/report(v2).txt" };
        let text = format!("Edited {literal} today");
        for part in ["report", "(v2)", ".txt"] {
            let range = token_at(&text, text.find(part).unwrap()).unwrap();
            assert_eq!(&text[range.clone()], literal);
            let (path, line) = target(&text[range], cwd).unwrap();
            assert_eq!(Path::new(&path).file_name().unwrap(), "report(v2).txt");
            assert_eq!(line, None);
        }
        for token in ["src/main.rs:19:3", "`a path/main.rs:2`", "\"a path/main.rs:2\"", "(src/main.rs:19:3),"] {
            let text = format!("Edited {token} and more");
            let hit = text.find("main.rs").unwrap();
            let range = token_at(&text, hit).unwrap();
            assert!(text[range].ends_with(if token.contains("path") { "main.rs:2" } else { "main.rs:19:3" }));
        }
    }

    #[test]
    fn terminal_file_links_refuse_ambiguous_uri_and_network_bases() {
        let prefix = if cfg!(windows) { "file:///C:" } else { "file://" };
        for suffix in ["/x/%", "/x/%ax", "/x/%ff", "/x/%00", "/x/%2F", "/x/%5c", "/x/%3a", "/x/../a", "/x/./a", "/x/%2e%2e/a", "/x//a"] {
            assert!(file_uri(&format!("{prefix}{suffix}")).is_none(), "{suffix}");
        }
        for uri in ["file:////host/share", "file://host/share", "file://localhost/share", "https://example.com/a"] {
            assert!(file_uri(uri).is_none(), "{uri}");
        }
        if cfg!(windows) {
            assert!(file_uri("file:///C:/name:12").is_none());
        } else {
            assert_eq!(target("file:///tmp/name:12", ""), Some(("/tmp/name:12".into(), None)));
        }
        let literal = format!("{prefix}/notes.txt.");
        assert_eq!(token_at(&literal, literal.len() - 1), Some(0..literal.len()));
        let cwd = if cfg!(windows) { r"C:\work\repo" } else { "/work/repo" };
        assert!(target("link/../notes.txt", cwd).is_none());
        if cfg!(windows) {
            assert!(target(r"C:\work\D:\notes.txt", cwd).is_none());
            assert!(target(r"work\D:notes.txt", cwd).is_none());
        }
        for path in [r"\\server\share\notes.txt", "//server/share/notes.txt"] {
            assert!(target(path, cwd).is_none());
        }
        for base in [r"\\server\share", "//server/share", r"/\server/share"] {
            assert!(target("notes.txt", base).is_none());
        }
    }

    #[test]
    fn terminal_file_links_show_the_uri_target_as_safe_ascii() {
        let prefix = if cfg!(windows) { "file:///C:" } else { "file://" };
        let raw = format!("\x1b]8;;{prefix}/actual%20target%E2%80%AE%E2%80%8B.txt\x07harmless.txt\x1b]8;;\x07");
        let term = super::super::bench::replay(raw.as_bytes(), &[]);
        let link = at(&term, 1, 0, "", false).unwrap();
        assert!(link.path.contains("actual target\u{202e}\u{200b}.txt"));
        let shown = link.display_target();
        assert!(shown.is_ascii());
        assert!(shown.ends_with(r"actual target\u{202e}\u{200b}.txt"));
        assert!(!shown.contains("harmless"));
    }

    #[test]
    fn terminal_file_links_decline_lines_cut_at_either_viewport_edge() {
        // The second row's token looks like a path only because its prefix
        // scrolled off the top. While scrolled up, the same span is cut below.
        use alacritty_terminal::grid::Scroll;
        let raw = if cfg!(windows) { b"C:/abcderel.txt \r\n" } else { b"/abcdefg/x.txt  \r\n" };
        let folder = if cfg!(windows) { r"C:\work" } else { "/work" };
        let mut term = super::super::bench::replay(raw, &[(0, 8, 2)]);
        assert!(term.grid().history_size() > 0);
        assert!(at(&term, 2, 0, folder, false).is_none());
        let mut term_bottom = super::super::bench::replay(raw, &[(0, 8, 1)]);
        term_bottom.scroll_display(Scroll::Top);
        assert!(at(&term_bottom, 2, 0, folder, false).is_none());
        term.scroll_display(Scroll::Top);
        assert!(at(&term, 2, 0, folder, false).is_some());
    }

    #[test]
    fn terminal_file_links_decline_a_wrapped_suffix_after_history_eviction() {
        use super::super::parser::{Parser, SCROLLBACK};
        use alacritty_terminal::grid::Scroll;
        use alacritty_terminal::term::test::TermSize;
        use std::sync::atomic::Ordering;

        let (parser, _replies) = Parser::start(8, 2);
        parser.feed(format!("01234567keep.txt\r\n{}", "\r\n".repeat(SCROLLBACK)).as_bytes());
        parser.settle();
        let mut term = parser.term.lock();
        let folder = if cfg!(windows) { r"C:\work" } else { "/work" };
        term.scroll_display(Scroll::Top);
        assert_eq!(term.history_size(), SCROLLBACK);
        assert_eq!(term.grid()[term.topmost_line()][Column(0)].c, 'k');
        assert!(at(&term, 2, 0, folder, false).is_none());
        term.resize(TermSize::new(8, 3));
        term.scroll_display(Scroll::Top);
        assert!(term.history_size() < SCROLLBACK);
        assert!(at(&term, 2, 0, folder, false).is_some());
        assert!(parser.history_truncated.load(Ordering::Relaxed));
        assert!(at(&term, 2, 0, folder, true).is_none());
    }
}
