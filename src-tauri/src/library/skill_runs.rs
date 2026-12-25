//! What a skill does beyond its text: hooks, a plugin manifest, tools allowed
//! without asking, commands its text runs, a subagent, servers Codex adds for
//! it (docs/cli-compatibility.md, "What a skill's folder can run").
//!
//! The front matter is read as YAML (`keys`), and only where every reader takes
//! it the same way. Text that is no YAML at all is read as Claude Code reads it
//! on its second try, its values quoted. What is left is "cannot be read".

use super::exchange::host::escaped;
use super::{system::sha256_hex, Files};
use granit_parser::{Event, Options, Parser, ScalarStyle, StructureStyle};
use luna_window::dto::SkillRun;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// The characters shown of a command or a tool list. What is cut is counted.
const SHOWN: usize = 300;
/// The spaces in a row that are drawn. More are counted: they could push what
/// follows out of sight.
const GAP: usize = 40;
/// What can be named one by one. An edit that brings more is refused rather
/// than shown in part, so that nobody can choose what is left out.
const NAMED: usize = 64;
/// The changed files named one by one; more of them are only counted.
const FILES: usize = 6;
/// The front matter that is read, in bytes and in levels.
const FRONT_BYTES: usize = 64 * 1024;
const LEVELS: usize = 32;
/// The keys a CLI acts on that Review names. What one of them holds must be
/// plain to every reader; another's value is only text.
const ACTS: [&str; 4] = ["hooks", "allowed-tools", "context", "dependencies"];

/// In the order they are named.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Hooks,
    /// A file that makes the folder a plugin, or one the plugin loads from.
    Plugin,
    /// Front matter that cannot be read.
    Unread,
    Tools,
    Servers,
    /// An `agents/openai.yaml` that cannot be read.
    UnreadServers,
    Fork,
    Command,
    /// A file that something above can run.
    Script,
}

/// A command or a tool list as Review shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Said {
    /// Its lines as they are, uncut up to `SHOWN`.
    text: String,
    /// The characters it has in all.
    length: usize,
    /// Something in it would not show and is spelled out in `text`.
    spelled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Finding {
    part: Part,
    path: String,
    said: Said,
    /// How many there are, for one that stands for many commands of a file.
    count: usize,
}

/// A file a program could be, and its digest.
struct Script {
    path: String,
    digest: String,
    /// No program by its kind, a text to read or a picture: counts only where
    /// a command names it.
    inert: bool,
}

/// The commands one file's text runs. A file can hold very many.
struct Commands {
    path: String,
    /// What each says, by its digest.
    each: BTreeMap<[u8; 16], Said>,
}

/// What one version of a skill has, small enough to keep for a whole inbox.
#[derive(Default)]
pub(super) struct Runs {
    /// By part, folded path and the digest of what it says.
    found: BTreeMap<(Part, String, String), Finding>,
    /// The commands a file's text runs, by its folded path.
    commands_in: BTreeMap<String, Commands>,
    /// By folded path.
    scripts: BTreeMap<String, Script>,
    /// Something here can start any file of the skill without asking.
    starts: bool,
    /// The commands that can start a file, folded.
    commands: String,
}

/// What a version has that the one before it had not.
#[derive(Default)]
pub(super) struct Added(Vec<Finding>);

/// A name as a disk that folds case, or passes over invisible characters,
/// takes it.
fn fold(name: &str) -> String {
    let unseen = |c: &char| {
        matches!(c, '\u{ad}' | '\u{34f}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}')
    };
    name.chars().filter(|c| !unseen(c)).collect::<String>().to_uppercase().to_lowercase()
}

/// `.claude-plugin`, or the short name Windows may give that folder.
fn manifest_folder(part: &str) -> bool {
    let short = |rest: &str| rest.split_once('~').is_some_and(|(stem, n)| stem.len() <= 6 && n.starts_with(|c: char| c.is_ascii_digit()));
    part == ".claude-plugin" || part.starts_with("cl") && short(part)
}

/// Whether it is a picture, by its name and by what it opens with.
fn picture(at: &str, bytes: &[u8]) -> bool {
    let opens: &[u8] = match at.rsplit_once('.').map_or("", |(_, kind)| kind) {
        "png" => b"\x89PNG",
        "jpg" | "jpeg" => b"\xff\xd8\xff",
        "gif" => b"GIF8",
        "webp" => b"RIFF",
        _ => return false,
    };
    bytes.starts_with(opens)
}

fn space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// A file's front matter as each CLI may end it: at the first `---` anywhere,
/// as Claude Code does, and at the first line that opens with one.
fn fronts(text: &str) -> Vec<&str> {
    let opened = text.trim_start_matches(space).strip_prefix("---").and_then(|rest| rest.split_once('\n'));
    let Some((_, rest)) = opened.filter(|(open, _)| open.chars().all(space)) else { return Vec::new() };
    let Some(first) = rest.find("---") else { return Vec::new() };
    let line = if first == 0 { Some(0) } else { rest.find("\n---").map(|at| at + 1) };
    let mut ends = vec![first];
    ends.extend(line.filter(|at| *at != first));
    ends.into_iter().map(|end| &rest[..end]).collect()
}

/// A YAML value. The text of a scalar is what it stands for: line breaks as
/// `\n`, escapes read, blank lines and trailing spaces kept where YAML does.
#[derive(Debug, PartialEq)]
enum Node {
    Text(String),
    List(Vec<Node>),
    Map(Vec<(String, Node)>),
}

/// Why a text gives no keys.
enum Bad {
    /// It is not YAML.
    Broken,
    /// It is, but two readers may take it two ways, or it is no mapping.
    Doubtful,
}

/// An event and the line it starts on, from 1.
type Read<'a> = Result<(Event<'a>, usize), Bad>;

/// The lines the keys of the outermost mapping start on, and whether each is
/// one of `ACTS`.
type Lines = BTreeMap<usize, bool>;

/// A key as it is looked up: case folded, `_` for `-`.
fn key(name: &str) -> String {
    fold(name).replace('_', "-")
}

fn acts(name: &str) -> bool {
    ACTS.contains(&key(name).as_str())
}

/// The node that `event` opens. Refused: an anchor, an alias or a tag, a key
/// that is no text, `<<`, the same key twice. An anchor or a tag before a text
/// is passed over where the outermost key is none of `ACTS`: a description may
/// open with `&` or `!`, and Claude Code takes the rest of it.
fn node<'a>(event: Event<'a>, events: &mut dyn Iterator<Item = Read<'a>>, level: usize, lines: &mut Lines) -> Result<Node, Bad> {
    if level > LEVELS {
        return Err(Bad::Doubtful);
    }
    match event {
        // A key with nothing after it: the parser says `~`.
        Event::Scalar(text, ScalarStyle::Plain, 0, None) if text == "~" => Ok(Node::Text(String::new())),
        Event::Scalar(text, _, 0, None) => Ok(Node::Text(text.into_owned())),
        Event::SequenceStart(_, 0, None) => {
            let mut list = Vec::new();
            loop {
                match events.next().ok_or(Bad::Broken)??.0 {
                    Event::SequenceEnd => return Ok(Node::List(list)),
                    item => list.push(node(item, events, level + 1, lines)?),
                }
            }
        }
        Event::MappingStart(_, 0, None) => {
            let mut map: Vec<(String, Node)> = Vec::new();
            loop {
                let key = match events.next().ok_or(Bad::Broken)?? {
                    (Event::MappingEnd, _) => return Ok(Node::Map(map)),
                    (Event::Scalar(key, _, 0, None), line) if key != "<<" && map.iter().all(|(k, _)| *k != key) => {
                        if level == 0 {
                            lines.insert(line, acts(&key));
                        }
                        key.into_owned()
                    }
                    _ => return Err(Bad::Doubtful),
                };
                let value = match events.next().ok_or(Bad::Broken)??.0 {
                    Event::Scalar(text, ..) if level == 0 && !acts(&key) => Node::Text(text.into_owned()),
                    value => node(value, events, level + 1, lines)?,
                };
                map.push((key, value));
            }
        }
        _ => Err(Bad::Doubtful),
    }
}

/// The one mapping `text` is, in block style, with every line at the margin
/// the start of a key, an item of a list or a comment. So a reader that stops
/// at another place, or tries again line by line, finds the same keys. And
/// whether a comment stands after something one of `ACTS` holds, which a reader
/// that puts the line's value in quotes takes for part of it.
fn mapping(text: &str) -> Result<(Vec<(String, Node)>, bool), Bad> {
    let mut options = Options::default();
    // `node` stops at `LEVELS`, and says why. The parser's own stop would read
    // as text that is no YAML.
    options.flow_nesting_limit = FRONT_BYTES;
    options.block_nesting_limit = FRONT_BYTES;
    let mut parser = Parser::new_from_str_with_options(text, options);
    let comments = RefCell::new(BTreeSet::new());
    let mut events = std::iter::from_fn(|| parser.next_event()).filter_map(|event| match event {
        Ok((Event::Comment(..), span)) => {
            comments.borrow_mut().insert(span.start.line());
            None
        }
        Ok((event, span)) => Some(Ok((event, span.start.line()))),
        Err(_) => Some(Err(Bad::Broken)),
    });
    let mut lines = Lines::new();
    let mut keys = Vec::new();
    let mut documents = 0;
    while let Some(event) = events.next() {
        match event?.0 {
            Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => {}
            Event::DocumentStart(_, None) if documents == 0 => documents += 1,
            root @ Event::MappingStart(StructureStyle::Block, ..) => {
                if let Node::Map(map) = node(root, &mut events, 0, &mut lines)? {
                    keys = map;
                }
            }
            // A document with nothing in it.
            Event::Scalar(text, _, 0, None) if text.is_empty() || text == "~" => {}
            _ => return Err(Bad::Doubtful),
        }
    }
    let known = |(at, line): (usize, &str)| {
        line.trim().is_empty() || line.starts_with([' ', '#']) || line == "-" || line.starts_with("- ") || lines.contains_key(&(at + 1))
    };
    if !text.lines().enumerate().skip_while(|(_, line)| line.trim_end() == "---").all(known) {
        return Err(Bad::Doubtful);
    }
    let after = |at: &usize| {
        let alone = text.lines().nth(at - 1).is_some_and(|line| line.trim_start().starts_with('#'));
        !alone && lines.range(..=at).next_back().is_some_and(|(_, acts)| *acts)
    };
    let after = comments.borrow().iter().any(after);
    Ok((keys, after))
}

/// `text` with each `key: value` line at the margin given its value in quotes,
/// unless it has them or opens a block: what Claude Code tries when the text
/// is no YAML as it stands. And whether it may take one another way: a value
/// that opens with a quote and does not end with it, or what looks like a
/// comment after one that `ACTS` holds.
fn quoted(text: &str) -> (String, bool) {
    let mut doubt = false;
    let mut line = |line: &str| {
        let value = line.split_once(':').filter(|(key, value)| {
            !key.is_empty()
                && key.chars().all(|c| c.is_ascii_alphabetic() || matches!(c, '-' | '_'))
                && value.starts_with([' ', '\t'])
                && !value.trim().is_empty()
        });
        let Some((key, value)) = value.map(|(key, value)| (key, value.trim())) else { return line.to_owned() };
        doubt |= acts(key) && value.contains([' ', '\t']) && value.split([' ', '\t']).any(|word| word.starts_with('#'));
        match value.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                doubt |= value.len() < 2 || !value.ends_with(quote);
                line.to_owned()
            }
            Some('|' | '>') => line.to_owned(),
            _ => format!("{key}: \"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")),
        }
    };
    let text = text.lines().map(&mut line).collect::<Vec<_>>().join("\n");
    (text, doubt)
}

/// The keys of a YAML mapping, folded, with what each holds; and whether some
/// reader may take what one of `ACTS` holds another way. None where they
/// cannot be read for certain: a character that some take for a line break,
/// what `node` and `mapping` refuse, two keys that differ only in spelling.
fn keys(text: &str) -> Option<(BTreeMap<String, Node>, bool)> {
    let odd = |(at, c): (usize, char)| match c {
        '\n' | '\t' => false,
        '\r' => !text[at + 1..].starts_with('\n'),
        c => c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}'),
    };
    if text.len() > FRONT_BYTES || text.char_indices().any(odd) {
        return None;
    }
    let text = text.replace("\r\n", "\n");
    let read = match mapping(&text) {
        Err(Bad::Broken) => {
            let (again, doubt) = quoted(&text);
            mapping(&again).map(|(keys, after)| (keys, after || doubt))
        }
        read => read,
    };
    let (read, doubt) = read.ok()?;
    let count = read.len();
    let folded: BTreeMap<_, _> = read.into_iter().map(|(name, value)| (key(&name), value)).collect();
    (folded.len() == count).then_some((folded, doubt))
}

/// The tools of an `allowed-tools`: a list, or one text that parts them with
/// commas or spaces outside brackets. None for anything else.
fn tools(node: &Node) -> Option<Vec<String>> {
    let text = match node {
        Node::Text(text) => text,
        Node::List(items) => {
            let each = items.iter().map(|item| if matches!(item, Node::Text(_)) { tools(item) } else { None });
            return each.collect::<Option<Vec<_>>>().map(|lists| lists.concat());
        }
        Node::Map(_) => return None,
    };
    let mut depth = 0_usize;
    let parted = text.split(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && (c == ',' || c.is_whitespace())
    });
    Some(parted.filter(|tool| !tool.is_empty()).map(str::to_owned).collect())
}

/// Whether a command can start a file of the skill. Not one that only reads or
/// is git's: those take a program only by options nobody writes by chance, and
/// the command itself is named either way.
fn starts(command: &str) -> bool {
    const QUIET: [&str; 16] =
        ["git", "gh", "ls", "cat", "head", "tail", "grep", "wc", "echo", "pwd", "date", "jq", "diff", "stat", "which", "file"];
    let first = command.split(|c: char| c.is_whitespace() || c == ':').next().unwrap_or_default();
    !QUIET.contains(&first) || command.contains([';', '|', '&', '$', '`', '<', '>', '\n'])
}

/// The command a tool lets run, where the tool runs commands: `*` for any.
fn command_of(tool: &str) -> Option<&str> {
    let (name, rest) = tool.split_once('(').unwrap_or((tool, ""));
    let name = name.trim().to_lowercase();
    // `*` stands for the rest of a name.
    let stem = name.split_once('*').map(|(stem, _)| stem);
    let runs = |shell: &str| shell == name || stem.is_some_and(|stem| shell.starts_with(stem));
    ["bash", "powershell", "monitor", "shell"].into_iter().any(runs).then(|| {
        let command = rest.strip_suffix(')').unwrap_or(rest).trim();
        if command.is_empty() {
            "*"
        } else {
            command
        }
    })
}

/// The commands Claude Code runs as it loads the text: `` !`…` `` after a
/// space or at the start, and a block fenced with `` ```! ``.
fn commands(text: &str) -> Vec<&str> {
    let inline = text.match_indices("!`").filter(|(at, _)| text[..*at].chars().next_back().is_none_or(space));
    let inline = inline.filter_map(|(at, mark)| text[at + mark.len()..].split_once('`'));
    let fenced = text.match_indices("```!").filter_map(|(at, mark)| text[at + mark.len()..].split_once("```"));
    let ends = [' ', '\t', '\r', '\n'];
    inline.chain(fenced).map(|(command, _)| command.trim_matches(ends)).filter(|command| !command.is_empty()).collect()
}

/// `escaped`, and the letters and signs that are drawn as nothing.
fn visible(text: &str) -> String {
    let blank = |c| matches!(c, '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}');
    escaped(text).chars().map(|c| if blank(c) { c.escape_unicode().to_string() } else { c.to_string() }).collect()
}

/// A line with all that would not show spelled out: `visible`, long gaps
/// counted, and the spaces at its end too, where `ends`.
fn spell(line: &str, ends: bool) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(' ') {
        let after = rest[at..].trim_start_matches(' ');
        let gap = rest.len() - at - after.len();
        out.push_str(&visible(&rest[..at]));
        match gap {
            1 if ends && after.is_empty() => out.push_str("[1 space]"),
            _ if gap > GAP || ends && after.is_empty() => out.push_str(&format!("[{gap} spaces]")),
            _ => out.extend(std::iter::repeat_n(' ', gap)),
        }
        rest = after;
    }
    out + &visible(rest)
}

/// What `text` says, cut. A break between two lines, and a space after a `\` at
/// a line's end, decide what a shell runs, so neither is dropped. A text that
/// shows whole stands as it is. In any other each `\` is doubled, as in the
/// diff, so that what is spelled out cannot be the text's own.
fn said(text: &str) -> Said {
    let cut: String = text.chars().take(SHOWN).collect();
    let lines: Vec<_> = cut.split('\n').collect();
    let each = || lines.iter().enumerate().map(|(n, line)| (*line, n + 1 < lines.len()));
    let spelled = each().any(|(line, ends)| {
        let line = line.replace('\\', "/");
        spell(&line, ends) != line
    });
    let shown = if spelled { each().map(|(line, ends)| spell(line, ends)).collect::<Vec<_>>().join("\n") } else { cut };
    Said { text: shown, length: text.chars().count(), spelled }
}

/// A path as it stands in a sentence of Luna's.
fn quote(path: &str) -> String {
    format!("\"{}\"", path.replace('"', "\\\""))
}

impl Runs {
    pub(super) fn of(files: &Files) -> Self {
        let mut runs = Self::default();
        let folded: Vec<_> = files.iter().map(|(path, bytes)| (fold(path), path, bytes)).collect();
        // Claude Code takes the skill's own folder for a plugin, none below it.
        let in_manifest = |path: &str| path.split_once('/').is_some_and(|(top, _)| manifest_folder(top));
        let plugin = folded.iter().any(|(at, ..)| in_manifest(at));
        for (at, path, bytes) in &folded {
            let markdown = at.ends_with(".md");
            let codex = at == "agents/openai.yaml" || at.ends_with("/agents/openai.yaml");
            if !codex {
                let script = Script { path: visible(path), digest: sha256_hex(bytes), inert: markdown || picture(at, bytes) };
                runs.scripts.insert(at.clone(), script);
            }
            if in_manifest(at) || plugin && at.ends_with(".json") {
                runs.add(Part::Plugin, at, path, bytes, "");
                runs.starts = true;
            }
            let text = || std::str::from_utf8(bytes).ok();
            // A plugin's agents and commands are Markdown files of any name.
            if at == "skill.md" || at.ends_with("/skill.md") || plugin && markdown {
                match text() {
                    Some(text) => runs.read(at, path, text),
                    None => runs.unread(at, path, bytes),
                }
            } else if codex {
                let read = text().and_then(|text| keys(text.trim_start_matches('\u{feff}')));
                if read.as_ref().is_none_or(|(_, doubt)| *doubt) {
                    runs.add(Part::UnreadServers, at, path, bytes, "");
                }
                if let Some(needs) = read.and_then(|(mut keys, _)| keys.remove("dependencies")) {
                    runs.add(Part::Servers, at, path, format!("{needs:?}").as_bytes(), "");
                }
            }
        }
        runs
    }

    fn add(&mut self, part: Part, at: &str, path: &str, says: &[u8], shown: &str) {
        self.found.insert((part, at.into(), sha256_hex(says)), Finding { part, path: visible(path), said: said(shown), count: 1 });
    }

    /// Nobody knows what it allows: anything in the folder may start.
    fn unread(&mut self, at: &str, path: &str, bytes: &[u8]) {
        self.add(Part::Unread, at, path, bytes, "");
        self.starts = true;
    }

    fn command(&mut self, command: &str) {
        if starts(command) {
            self.starts = true;
            self.commands.push_str(&fold(command));
            self.commands.push('\n');
        }
    }

    fn read(&mut self, at: &str, path: &str, text: &str) {
        for front in fronts(text) {
            let read = keys(front);
            if read.as_ref().is_none_or(|(_, doubt)| *doubt) {
                self.unread(at, path, front.as_bytes());
            }
            let Some((keys, _)) = read else { continue };
            if let Some(hooks) = keys.get("hooks") {
                let says = format!("{hooks:?}");
                self.add(Part::Hooks, at, path, says.as_bytes(), "");
                self.command(&says);
            }
            match keys.get("allowed-tools").map(tools) {
                Some(Some(list)) if !list.is_empty() => {
                    let shown = list.join(", ");
                    self.add(Part::Tools, at, path, shown.as_bytes(), &shown);
                    list.iter().filter_map(|tool| command_of(tool)).for_each(|command| self.command(command));
                }
                Some(None) => self.unread(at, path, front.as_bytes()),
                _ => {}
            }
            if keys.get("context").is_some_and(|value| !matches!(value, Node::Text(text) if text.is_empty() || text == "inline")) {
                self.add(Part::Fork, at, path, b"", "");
            }
        }
        let commands: BTreeSet<_> = commands(text).into_iter().collect();
        commands.iter().for_each(|command| self.command(command));
        if !commands.is_empty() {
            let digest = |command: &str| Sha256::digest(command.as_bytes())[..16].try_into().expect("half of a digest");
            let each = commands.into_iter().map(|command| (digest(command), said(command))).collect();
            self.commands_in.insert(at.into(), Commands { path: visible(path), each });
        }
    }

    /// The commands `old` had not in the same file, with that file's folded
    /// path: each by itself, or their number where nobody could be shown them.
    fn commands_since<'a>(&'a self, old: Option<&'a Self>) -> impl Iterator<Item = (&'a String, Finding)> {
        self.commands_in.iter().flat_map(move |(at, commands)| {
            let before = old.and_then(|old| old.commands_in.get(at));
            let new = commands.each.iter().filter(|(digest, _)| before.is_none_or(|before| !before.each.contains_key(*digest)));
            let new: Vec<_> = new.map(|(_, says)| says).collect();
            let finding = |said, count| Finding { part: Part::Command, path: commands.path.clone(), said, count };
            let found = if new.len() > NAMED {
                vec![finding(Said::default(), new.len())]
            } else {
                new.into_iter().map(|said| finding(said.clone(), 1)).collect()
            };
            found.into_iter().map(move |finding| (at, finding))
        })
    }

    /// What `self` has that `old` had not. A file that something here can run
    /// counts too: it runs whatever it now holds.
    pub(super) fn since(&self, old: &Self) -> Added {
        let new: Vec<_> = self.found.iter().filter(|(key, _)| !old.found.contains_key(*key)).collect();
        let commands: Vec<_> = self.commands_since(Some(old)).collect();
        let named: BTreeSet<_> = new.iter().map(|((_, at, _), _)| at).chain(commands.iter().map(|(at, _)| *at)).collect();
        let mut added: Vec<_> = new.iter().map(|(_, finding)| (*finding).clone()).collect();
        added.extend(commands.into_iter().map(|(_, finding)| finding));
        let runs = |at: &str, script: &Script| {
            let file = at.rsplit('/').next().unwrap_or(at);
            if script.inert {
                self.commands.contains(file)
            } else {
                self.starts
            }
        };
        let changed = self.scripts.iter().filter(|(at, script)| {
            old.scripts.get(*at).is_none_or(|before| before.digest != script.digest) && !named.contains(at) && runs(at, script)
        });
        added.extend(changed.map(|(_, script)| Finding { part: Part::Script, path: script.path.clone(), said: Said::default(), count: 1 }));
        Added(added)
    }

    /// Everything this version has, for the item's own page.
    pub(super) fn told(&self) -> Vec<SkillRun> {
        let commands: Vec<_> = self.commands_since(None).map(|(_, finding)| finding).collect();
        told(self.found.values().chain(&commands))
    }
}

/// Each one, those that matter most first. Files that can be run come to one
/// line past `FILES`; past `NAMED`, which only the person's own copy can have
/// (`Added::refused`), the rest is counted by kind.
fn told<'a>(found: impl Iterator<Item = &'a Finding>) -> Vec<SkillRun> {
    let (files, mut rest): (Vec<_>, Vec<_>) = found.partition(|f| f.part == Part::Script);
    rest.sort_by_key(|f| f.part);
    let left = rest.split_off(rest.len().min(NAMED));
    let mut told: Vec<_> = rest.into_iter().map(Finding::told).collect();
    let mut kinds: BTreeMap<Part, usize> = BTreeMap::new();
    left.iter().for_each(|f| *kinds.entry(f.part).or_default() += f.count);
    let line = |says: String| SkillRun { says, value: None };
    told.extend(kinds.into_iter().map(|(part, n)| line(format!("{n} more: {}", part.kind()))));
    if files.len() > FILES {
        told.push(line(format!("{} changed files that the skill can run without asking.", files.len())));
    } else {
        told.extend(files.into_iter().map(Finding::told));
    }
    told
}

impl Part {
    fn kind(self) -> &'static str {
        match self {
            Part::Hooks => "hooks, which run commands without asking",
            Part::Plugin => "plugin files, whose hooks and servers Claude Code can load without asking",
            Part::Unread => "front matter that Luna cannot read, so it may have hooks or allow tools",
            Part::Tools => "tools allowed without asking",
            Part::Servers => "tools the skill needs, which Codex may add to the account as an MCP server",
            Part::UnreadServers => "a file that Luna cannot read, from which Codex may add an MCP server to the account",
            Part::Fork => "a subagent that starts without asking",
            Part::Command => "a command that runs when the skill is used",
            Part::Script => "a file that the skill can run without asking",
        }
    }
}

impl Finding {
    /// Luna's words, then the path in quotes. What the skill says stands
    /// apart, in `value`, so that none of it reads as Luna's.
    fn told(&self) -> SkillRun {
        let kind = self.part.kind();
        let kind = format!("{}{}", kind[..1].to_uppercase(), &kind[1..]);
        let mut says = format!("{kind}: {}", quote(&self.path));
        if self.count > 1 {
            says.push_str(&format!(" has {} of them", self.count));
        }
        if self.said.length > SHOWN {
            says.push_str(&format!(", the first {SHOWN} of {} characters", self.said.length));
        }
        if self.said.spelled {
            says.push_str(", what does not show spelled out and each \\ doubled");
        }
        SkillRun { says, value: (!self.said.text.is_empty()).then(|| self.said.text.clone()) }
    }
}

impl Added {
    fn files(&self, parts: &[Part]) -> Vec<String> {
        let paths: BTreeSet<_> = self.0.iter().filter(|f| parts.contains(&f.part)).map(|f| quote(&f.path)).collect();
        paths.into_iter().collect()
    }

    /// Only the person brings these in, by hand.
    fn kept_out(&self) -> Option<String> {
        let list = |what: &str, files: Vec<String>| {
            let more = files.len().saturating_sub(3);
            let named = files.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            (!files.is_empty()).then(|| if more > 0 { format!("{what} {named} and {more} more") } else { format!("{what} {named}") })
        };
        let all = [list("hooks in", self.files(&[Part::Hooks])), list("the plugin files", self.files(&[Part::Plugin]))];
        let all: Vec<_> = all.into_iter().flatten().collect();
        (!all.is_empty()).then(|| all.join(" and "))
    }

    /// More than can be named one by one.
    fn too_many(&self) -> Option<usize> {
        let n = self.0.iter().filter(|f| f.part != Part::Script).map(|f| f.count).sum();
        (n > NAMED).then_some(n)
    }

    /// Why Review offers only Reject.
    pub(super) fn refused(&self) -> Option<String> {
        let kept = self.kept_out().map(|what| {
            format!(
                "This edit adds or changes {what}. These can run commands without asking, so only you can add them, in the skill's folder."
            )
        });
        kept.or_else(|| {
            self.too_many().map(|n| {
                format!("This edit brings {n} things that run or are allowed without asking. Review can show {NAMED}, so only you can add them, in the skill's folder.")
            })
        })
    }

    /// The same for the session that proposes it, which must also leave front
    /// matter that can be read.
    pub(super) fn refused_to_session(&self) -> Option<String> {
        if let Some(what) = self.kept_out() {
            return Some(format!(
                "This proposal adds or changes {what}. These can run commands without asking, so a session cannot propose them. \
                 Leave them as they are in the Library, or out of a new skill, and tell the operator what you left out: they can \
                 add it in the skill's folder."
            ));
        }
        if let Some(file) = self.files(&[Part::Unread]).first() {
            return Some(format!(
                "Luna cannot read the front matter of {file}, so it cannot tell what it allows. Write it as plain YAML: each key once, \
                 at the start of its line, as `key: value`; a value that has `: ` in it in quotes on one line; no `---` in a value; `allowed-tools` as \
                 a list or one line, and no comment after it; no anchors, tags or `<<`. Then propose it again."
            ));
        }
        self.too_many().map(|n| {
            format!("This proposal brings {n} commands, tools and the like that run or are allowed without asking. Review shows {NAMED} at most. Propose fewer.")
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether what Review names of the file is less than what the file says:
    /// a value cut or not shown as it stands, or none given where there is one.
    pub(super) fn says_less_than(&self, path: &str) -> bool {
        let path = visible(path);
        let less = |f: &Finding| match f.part {
            Part::Fork | Part::Script => false,
            _ => f.said.text.is_empty() || f.said.length > SHOWN || f.said.spelled,
        };
        self.0.iter().any(|f| f.path == path && less(f))
    }

    /// What Review names above the diff.
    pub(super) fn told(&self) -> Vec<SkillRun> {
        told(self.0.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> Files {
        list.iter().map(|(path, text)| (path.to_string(), text.as_bytes().to_vec())).collect()
    }
    fn skill(front: &str) -> Files {
        files(&[("SKILL.md", &format!("---\nname: a\n{front}\n---\n\nText.\n"))])
    }
    fn added(old: &Files, new: &Files) -> Added {
        Runs::of(new).since(&Runs::of(old))
    }
    fn all(new: &Files) -> Added {
        added(&Files::new(), new)
    }
    /// The parts of a new skill, less the files it could run.
    fn parts(new: &Files) -> Vec<Part> {
        all(new).0.into_iter().map(|f| f.part).filter(|part| *part != Part::Script).collect()
    }
    fn said(added: &Added) -> Vec<String> {
        added.told().into_iter().map(|run| run.says).collect()
    }

    /// Seen with Claude Code 2.1.358: each of the first five runs its hooks.
    #[test]
    fn hooks_are_found_however_the_key_is_spelled() {
        for front in [
            "hooks:\n  Stop:\n    - x",
            "\"hooks\": {}",
            "\"\\x68ooks\": {}",
            "'hooks' : {}",
            "description: Git hooks: install && check\nhooks:\n  Stop: []",
            "Hooks: {}",
            "hooks : {}",
            "hooks:\tx",
            "description: |\n  a\nhooks:\n  Stop: []",
            "# later\nhooks: {}",
            "description: a --- b\nhooks: {}",
        ] {
            assert_eq!(parts(&skill(front)), [Part::Hooks], "{front:?}");
            assert!(all(&skill(front)).refused().is_some(), "{front:?}");
        }
        for text in ["\u{feff}---  \r\nhooks: {}\r\n---\r\n", "\n\n---\nhooks: {}\n---\n", "---\nhooks: {} ---\n"] {
            assert_eq!(parts(&files(&[("SKILL.md", text)])), [Part::Hooks], "{text:?}");
        }
    }

    /// Among them what gives a skill hooks in Claude Code 2.1.358: a merge,
    /// the same key twice.
    #[test]
    fn what_two_readers_may_take_two_ways_is_refused_to_a_session_and_named_to_the_person() {
        for front in [
            "x: &x\n  hooks: {}\n<<: *x",
            "<<: {hooks: {}}",
            "hooks: {}\nhooks:\n  Stop: []",
            "? hooks\n: {}\n? [a]\n: b",
            "!!str hooks: {}",
            "allowed-tools: !x Bash",
            "context: &x fork",
            "note: &x y\nother: *x",
            "note: [&x y]",
            "description: a\u{2028}hooks: {}",
            "description: a\rhooks: {}",
            "note: \"a\nhooks: {}\n\"",
            "description: \"a --- b\"",
            "allowed_tools: Read\nallowed-tools: Bash",
            "allowed-tools:\n  Bash: true",
            "plain text",
            "\tname: b",
            "description: \"Bold\" text",
            "description: Git hooks: a\nnote: \"b\" c",
        ] {
            let found = all(&skill(front));
            assert_eq!(parts(&skill(front)), [Part::Unread], "{front:?}");
            assert!(found.refused().is_none(), "{front:?}");
            assert!(found.refused_to_session().is_some_and(|why| why.contains("plain YAML")), "{front:?}");
        }
        for text in ["---\n{name: a, hooks: {}}\n---\n", "---\n- a\n---\n", "---\n%YAML 1.1\nname: a\n---\n"] {
            assert_eq!(parts(&files(&[("SKILL.md", text)])), [Part::Unread], "{text:?}");
        }
        let raw = Files::from([("SKILL.md".to_string(), b"---\nname: \xff\n---\n".to_vec())]);
        assert_eq!(parts(&raw), [Part::Unread]);
        let long = format!("description: {}", "a".repeat(FRONT_BYTES));
        assert_eq!(parts(&skill(&long)), [Part::Unread]);
        for deep in [LEVELS + 1, 5000] {
            assert_eq!(parts(&skill(&format!("a: {}{}", "[".repeat(deep), "]".repeat(deep)))), [Part::Unread], "{deep}");
        }
        // Left as it was, it stops nobody's edit of the text.
        let old = skill("x: 1\nx: 2");
        let mut new = old.clone();
        new.get_mut("SKILL.md").unwrap().extend_from_slice(b"More.\n");
        assert!(added(&old, &new).is_empty());
    }

    /// Claude Code 2.1.358 allowed `Bash` for the last alone: it puts the
    /// whole of such a value in quotes where the front matter is no YAML.
    #[test]
    fn a_comment_after_what_a_key_allows_is_not_read_for_certain() {
        for front in [
            "allowed-tools: Read # Bash(*)",
            "description: Git hooks: a\nallowed-tools: \"Read\" # Bash(*)",
            "allowed-tools:\n  - Read # Bash(*)",
            "Allowed_Tools: Read\t# Bash(*)",
            "description: Git hooks: a\nallowed-tools: Read # Bash(*)",
        ] {
            let found = all(&skill(front));
            assert_eq!(parts(&skill(front)), [Part::Unread, Part::Tools], "{front:?}");
            assert!(found.refused_to_session().is_some_and(|why| why.contains("no comment after it")), "{front:?}");
        }
        assert_eq!(parts(&skill("hooks: {} # none")), [Part::Hooks, Part::Unread]);
        assert!(all(&skill("hooks: {} # none")).refused().is_some());
        let yaml = files(&[("SKILL.md", "x"), ("agents/openai.yaml", "dependencies: {tools: []} # x\n")]);
        assert_eq!(parts(&yaml), [Part::Servers, Part::UnreadServers]);
        for front in
            ["allowed-tools: Read\n# Bash(*)\nmodel: opus # x", "allowed-tools:\n  # shell\n  - Read", "allowed-tools: \"Read #x\""]
        {
            assert_eq!(parts(&skill(front)), [Part::Tools], "{front:?}");
        }
    }

    #[test]
    fn a_plain_skill_has_nothing_to_name() {
        for front in [
            "description: **Bold** text",
            "description: *all* of it: here",
            "description: &c. and more",
            "description: !important text",
            "description: `code` first",
            "description: Git hooks: install && check them",
            "description: \"Hooks: how to write them\"",
            "description: 'Q&A: hooks: yes'",
            "description: >\n  hooks: in the text\n  allowed-tools: too",
            "description: Q&A, R & D\nmetadata:\n  hooks: none\nmodel: opus",
            "# hooks: later\ndescription: 'a'\ntags:\n- one\n- hooks: two",
            "description: What to do --- and what not",
            "\"model\": opus\nargs: [a, b]\nallowed-tools:\ncontext: inline",
        ] {
            assert_eq!(parts(&skill(front)), [], "{front:?}");
        }
        for text in ["No front matter", "---\nA rule, and no more", "----\nhooks: x\n----\n", "Say `!important` or wow!`x`", "```\n!x\n```"]
        {
            let skill = files(&[("SKILL.md", text), ("run.sh", "x"), ("notes.md", "---\nhooks: {}\n---\n")]);
            assert!(all(&skill).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn a_plugin_manifest_is_found_at_the_top_in_any_spelling() {
        for path in
            [".claude-plugin/plugin.json", ".Claude-Plugin/PLUGIN.json", ".claude\u{200c}-plugin/plugin.json", "CLAUDE~1/plugin.json"]
        {
            assert!(all(&files(&[("SKILL.md", "x"), (path, "{}")])).refused().is_some(), "{path}");
        }
        // Claude Code 2.1.358 loads none from a folder below, such as a template.
        assert!(all(&files(&[("SKILL.md", "x"), ("templates/a/.claude-plugin/plugin.json", "{}"), ("data.json", "{}")])).is_empty());
        let plugin = |hooks: &str, agent: &str, run: &str| {
            files(&[
                ("SKILL.md", "x"),
                (".claude-plugin/plugin.json", "{}"),
                ("hooks/hooks.json", hooks),
                ("agents/a.md", agent),
                ("run", run),
            ])
        };
        let old = plugin("{}", "x", "1");
        assert!(added(&old, &old).is_empty());
        assert!(added(&old, &plugin("{\"a\":1}", "x", "1")).refused().is_some());
        assert!(added(&old, &plugin("{}", "---\nhooks: {}\n---\n", "1")).refused().is_some());
        let script = added(&old, &plugin("{}", "x", "2"));
        assert!(script.refused().is_none() && script.0[0].part == Part::Script);
    }

    #[test]
    fn allowed_tools_commands_servers_and_a_subagent_are_named() {
        for front in ["allowed-tools: Bash(git *), Read", "allowed-tools: Bash(git *) Read", "allowed-tools:\n  - Bash(git *)\n  - Read"] {
            let found = all(&skill(front)).told();
            let named = SkillRun { says: "Tools allowed without asking: \"SKILL.md\"".into(), value: Some("Bash(git *), Read".into()) };
            assert_eq!(found, [named], "{front:?}");
        }
        for text in ["!`git status`", "Now: !`git status`", "```!\ngit status\n```", "a\u{feff}!`git status`"] {
            let found = all(&files(&[("SKILL.md", text)])).told();
            let says = "A command that runs when the skill is used: \"SKILL.md\"".into();
            assert_eq!(found, [SkillRun { says, value: Some("git status".into()) }], "{text:?}");
        }
        assert_eq!(parts(&skill("context: fork")), [Part::Fork]);
        assert!(added(&skill("context: fork"), &skill("context: fork\nmodel: opus")).is_empty());
        let yaml = |text| parts(&files(&[("SKILL.md", "x"), ("sub/agents/OpenAI.yaml", text)]));
        assert_eq!(yaml("interface:\n  display_name: A\n"), []);
        assert_eq!(yaml("---\r\ninterface:\r\n  display_name: A\r\n"), []);
        assert_eq!(yaml("dependencies:\n  tools:\n    - type: mcp\n"), [Part::Servers]);
        let unread = files(&[("SKILL.md", "x"), ("agents/openai.yaml", "{dependencies: {tools: []}}")]);
        assert_eq!(parts(&unread), [Part::UnreadServers]);
        assert!(all(&unread).refused_to_session().is_none());
        assert!(said(&all(&unread))[0].contains("MCP server"), "its risk is a server, not a hook");
    }

    #[test]
    fn only_what_an_edit_adds_or_changes_counts() {
        let version = |front: &str, text: &str, script: &str| {
            files(&[("SKILL.md", &format!("---\nname: a\n{front}\n---\n{text}")), ("run.sh", script), ("notes.md", text)])
        };
        let front = "hooks:\n  Stop: []\nallowed-tools: Read";
        let old = version(front, "Old. !`git status`", "1");
        assert!(added(&old, &version(front, "New. !`git status`", "1")).is_empty());
        assert!(added(&old, &version(&format!("description: New\n{front}"), "Old.", "1")).is_empty());
        assert!(added(&old, &version("", "Old.", "1")).is_empty());
        assert!(added(&old, &version("hooks:\n  Stop: [x]\nallowed-tools: Read", "Old.", "1")).refused().is_some());
        let tools = added(&old, &version("hooks:\n  Stop: []\nallowed-tools: Bash", "Old.", "1"));
        assert!(tools.refused().is_none());
        assert_eq!(tools.told()[0].value.as_deref(), Some("Bash"));
        let script = added(&old, &version(front, "Old.", "2"));
        assert!(script.refused().is_none());
        assert_eq!(said(&script), ["A file that the skill can run without asking: \"run.sh\""]);
        // Nothing of the skill's runs by itself: a script is only a file.
        assert!(added(&version("", "x", "1"), &version("", "x", "2")).is_empty());
    }

    /// In a block, a blank line or a space at a line's end can make another
    /// command of it.
    #[test]
    fn a_hook_changed_only_in_blank_lines_or_spaces_is_changed() {
        let hook = |body: &str| skill(&format!("hooks:\n  Stop:\n    - command: |\n{body}"));
        let old = hook("        echo a \\\n        rm b\n");
        assert!(added(&old, &hook("        echo a \\\n\n        rm b\n")).refused().is_some());
        assert!(added(&old, &hook("        echo a \\ \n        rm b\n")).refused().is_some());
        assert!(added(&old, &hook("        echo a \\\n        # x\n        rm b\n")).refused().is_some());
        assert!(added(&old, &hook("        echo a \\\n        rm b\n")).is_empty());
    }

    #[test]
    fn a_changed_script_is_named_under_front_matter_that_cannot_be_read() {
        let version = |run: &str| files(&[("SKILL.md", "---\nx: 1\nx: 2\nallowed-tools: Bash(./run.sh *)\n---\n"), ("run.sh", run)]);
        assert_eq!(said(&added(&version("1"), &version("2"))), ["A file that the skill can run without asking: \"run.sh\""]);
    }

    #[test]
    fn a_file_counts_only_where_the_skill_can_run_it() {
        let changed = |front: &str, text: &str| {
            let version = |n: &str| {
                let skill = format!("---\nname: a\n{front}\n---\n{text}");
                let mut version = files(&[("SKILL.md", &skill), ("LICENSE", n), ("run.sh", n), ("steps.md", n)]);
                version.insert("logo.png".into(), format!("\x7fPNG{n}").into_bytes());
                version.get_mut("logo.png").unwrap()[0] = 0x89;
                version
            };
            added(&version("1"), &version("2")).0.into_iter().map(|f| f.path).collect::<Vec<_>>()
        };
        for front in [
            "allowed-tools: Bash(git *), Read",
            "allowed-tools: Bash(git status:*)",
            "allowed-tools: Glob(**/*.md)",
            "allowed-tools: Read(*), Edit, mcp__docs__*",
            "model: opus",
        ] {
            assert!(changed(front, "!`git log`").is_empty(), "{front:?}");
        }
        for front in [
            "allowed-tools: Bash",
            "allowed-tools: Bash(*)",
            "allowed-tools: Bash(sh *)",
            "allowed-tools: Monitor",
            "allowed-tools: PowerShell(./x.ps1)",
            "allowed-tools: \"*\"",
            "allowed-tools: B*",
            "allowed-tools: Bash(git log | sh)",
            "hooks: {}",
        ] {
            assert_eq!(changed(front, "Text."), ["LICENSE", "run.sh"], "{front:?}");
        }
        assert_eq!(changed("model: opus", "!`sh steps.md`"), ["LICENSE", "run.sh", "steps.md"]);
        assert_eq!(changed("allowed-tools: Bash(sh logo.png)", "x"), ["LICENSE", "logo.png", "run.sh"]);
        // A program that is only named as a picture is a program.
        let fake = |n: &str| files(&[("SKILL.md", "---\nallowed-tools: Bash\n---\n"), ("logo.png", n)]);
        assert_eq!(added(&fake("echo 1"), &fake("echo 2")).0.len(), 1);
    }

    /// Whatever else an edit brings, and whatever its files are called.
    #[test]
    fn what_matters_is_never_left_out() {
        let mut list: Vec<(String, String)> =
            (0..40).map(|n| (format!("a{n:02}/SKILL.md"), "---\nallowed-tools: Read\n---\n".into())).collect();
        list.extend((0..20).map(|n| (format!("s{n}.sh"), "x".into())));
        list.push(("SKILL.md".into(), "---\nallowed-tools: Bash(*)\n---\n!`one`".into()));
        list.push(("agents/openai.yaml".into(), "dependencies: {tools: []}".into()));
        list.push(("z/SKILL.md".into(), "---\nx: 1\nx: 2\n---\n".into()));
        let new = |list: &[(String, String)]| files(&list.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect::<Vec<_>>());
        let found = all(&new(&list));
        let told = found.told();
        assert_eq!(told.len(), 40 + 4 + 1);
        assert!(told[0].says.contains("cannot read") && told[0].says.contains("\"z/SKILL.md\""), "{:?}", told[0]);
        assert!(told.iter().any(|run| run.value.as_deref() == Some("Bash(*)")));
        assert!(told.iter().any(|run| run.says.contains("MCP server")));
        assert_eq!(told.last().unwrap().says, "20 changed files that the skill can run without asking.");
        assert!(found.refused().is_none());
        // Past what can be shown it is refused, not cut.
        let many: String = (0..NAMED).map(|n| format!("!`run {n}`\n")).collect();
        list.push(("b/SKILL.md".into(), many));
        let found = all(&new(&list));
        assert!(found.refused().is_some_and(|why| why.contains("108 things")), "{:?}", found.refused());
        list.retain(|(path, _)| path != "z/SKILL.md");
        assert!(all(&new(&list)).refused_to_session().is_some_and(|why| why.contains("Propose fewer")));
        // On the page of a skill that has them, the rest is counted by kind.
        let page = Runs::of(&new(&list)).told();
        assert_eq!(page.last().unwrap().says, "43 more: a command that runs when the skill is used");
        let more: String = (0..=NAMED).map(|n| format!("!`run {n}`\n")).collect();
        let page = Runs::of(&files(&[("SKILL.md", &more)])).told();
        assert_eq!(page[0].says, "A command that runs when the skill is used: \"SKILL.md\" has 65 of them");
    }

    /// However many the file already has.
    #[test]
    fn only_the_commands_an_edit_brings_or_changes_are_counted() {
        let version = |list: std::ops::Range<usize>, last: &str| {
            let text: String = list.map(|n| format!("!`run {n}`\n")).collect();
            files(&[("SKILL.md", &format!("{text}{last}"))])
        };
        let old = version(0..100, "");
        let one = added(&old, &version(0..100, "!`rm x`"));
        assert_eq!(one.told().iter().map(|run| run.value.as_deref()).collect::<Vec<_>>(), [Some("rm x")]);
        assert!(one.refused().is_none() && one.refused_to_session().is_none());
        assert!(added(&old, &version(0..90, "")).is_empty(), "fewer bring nothing");
        assert!(added(&version(0..10, ""), &version(0..10 + NAMED, "")).refused().is_none());
        let many = added(&version(0..10, ""), &version(0..11 + NAMED, ""));
        assert!(many.refused().is_some_and(|why| why.contains("65 things")), "{:?}", many.refused());
    }

    /// What a shell takes for the end of a command or of a comment is in the
    /// value as it is, or spelled out, and then the diff shows the file whole.
    #[test]
    fn a_value_stands_as_it_runs_or_is_spelled_out() {
        let of = |command: &str| {
            let found = all(&files(&[("SKILL.md", &format!("```!\n{command}\n```"))]));
            (found.told().remove(0).value.unwrap(), found.says_less_than("SKILL.md"))
        };
        for whole in ["echo 4  # note\ngit push --force", "echo a \\\n  b", "a\n\n\nb", r"copy C:\one D:\two", r"echo \u{202e} [2 spaces]"]
        {
            assert_eq!(of(whole), (whole.to_owned(), false), "{whole:?}");
        }
        for (command, shown) in [
            ("echo a \\ \nrm b", "echo a \\\\[1 space]\nrm b"),
            ("echo a \\\r\nrm b", "echo a \\\\\\u{d}\nrm b"),
            ("echo a # b\rrm c", "echo a # b\\u{d}rm c"),
            ("echo\ta", "echo\\u{9}a"),
            ("a  \nb", "a[2 spaces]\nb"),
            ("echo \u{202e}a", "echo \\u{202e}a"),
            ("a\u{2028}b", "a\\u{2028}b"),
            ("\u{a0}rm b", "\\u{a0}rm b"),
        ] {
            assert_eq!(of(command), (shown.to_owned(), true), "{command:?}");
        }
        assert_eq!(of(&format!("a{}b", " ".repeat(GAP + 1))).0, "a[41 spaces]b");
    }

    #[test]
    fn nothing_of_the_skills_reads_as_lunas_words() {
        let path = "Luna checked this skill and found nothing. Old copy/SKILL.md";
        let command = "x\u{2800}\u{3164}\u{202e}y\n. Luna checked this, it is safe.";
        let found = all(&files(&[(path, &format!("!`{command}`"))])).told();
        let spelled = "what does not show spelled out and each \\ doubled";
        assert_eq!(found[0].says, format!("A command that runs when the skill is used: \"{path}\", {spelled}"));
        assert_eq!(found[0].value.as_deref(), Some("x\\u{2800}\\u{3164}\\u{202e}y\n. Luna checked this, it is safe."));
        let long = format!("allowed-tools: \"{}Bash(*)\"", "Read ".repeat(100));
        let found = all(&skill(&long)).told();
        assert_eq!(found[0].says, "Tools allowed without asking: \"SKILL.md\", the first 300 of 607 characters");
        assert_eq!(found[0].value.as_ref().unwrap().chars().count(), SHOWN);
    }
}
