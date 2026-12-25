//! Hooks in the text of a settings file, read with where each part stands, so
//! that a change replaces those bytes and leaves the rest of the file: its
//! key order, comments, line endings, and whatever Luna does not know.
//!
//! Every change is read back and compared with what was asked for. A layout
//! this module cannot change safely is refused with nothing written.

use luna_window::account_hooks::{Change, Draft, Place};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

pub(super) const LAYOUT: &str = "Luna cannot change this hook without touching the rest of the file. Edit the file itself.";
/// Only TOML has comments, and its file is the one Edit settings opens.
pub(super) const COMMENT: &str = "This would lose a comment in config.toml. Use Edit settings for it.";
pub(super) const MOVED: &str = "The hook is no longer there. Close this and open it again.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Syntax {
    Json,
    Toml,
}

/// How a table is written: between brackets, under a `[header]` of its own,
/// or as the lines of dotted keys, implied tables and the root.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Inline,
    Header,
    Lines,
}

pub(super) struct Node {
    /// An inline value with its brackets or quotes, or a header alone.
    span: Range<usize>,
    form: Form,
    pub kind: Kind,
}

pub(super) enum Kind {
    Table(Vec<Member>),
    List(Vec<Node>),
    Text(String),
    Other,
}

pub(super) struct Member {
    pub key: String,
    at: Range<usize>,
    pub value: Node,
}

impl Node {
    pub fn members(&self) -> &[Member] {
        if let Kind::Table(members) = &self.kind {
            members
        } else {
            &[]
        }
    }

    fn member(&self, key: &str) -> Option<&Member> {
        // Of a key JSON repeats, both CLIs take the last.
        self.members().iter().rfind(|m| m.key == key)
    }

    pub fn get(&self, key: &str) -> Option<&Node> {
        self.member(key).map(|m| &m.value)
    }

    pub fn list(&self) -> Option<&[Node]> {
        if let Kind::List(items) = &self.kind {
            Some(items)
        } else {
            None
        }
    }

    pub fn text(&self) -> Option<&str> {
        if let Kind::Text(text) = &self.kind {
            Some(text)
        } else {
            None
        }
    }

    pub fn is_table(&self) -> bool {
        matches!(self.kind, Kind::Table(_))
    }

    fn repeats_a_key(&self) -> bool {
        let mut seen = HashSet::new();
        !self.members().iter().all(|m| seen.insert(m.key.as_str()))
    }
}

/// The field a command hook runs. Codex takes `commandWindows`, by either
/// name, in the place of `command` on Windows.
pub(super) fn run_key(handler: &Node, windows: bool) -> &'static str {
    let own = ["commandWindows", "command_windows"].into_iter().find(|key| handler.get(key).and_then(Node::text).is_some());
    own.filter(|_| windows).unwrap_or("command")
}

pub(super) struct Doc<'a> {
    pub text: &'a str,
    /// Past a byte order mark, which stays the file's first bytes.
    start: usize,
    syntax: Syntax,
    pub root: Node,
}

/// The file's parts, or None where it does not parse: the caller says why.
pub(super) fn read(syntax: Syntax, text: &str) -> Option<Doc<'_>> {
    let root = match syntax {
        Syntax::Json => {
            serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text).ok()?;
            Json { text, at: 0 }.value()?
        }
        Syntax::Toml => toml_table(toml_edit::Document::parse(text).ok()?.as_table(), Form::Lines),
    };
    let start = if text.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 };
    Some(Doc { text, start, syntax, root })
}

/// Reads JSON that serde_json has already taken, nesting limit included.
struct Json<'a> {
    text: &'a str,
    at: usize,
}

impl Json<'_> {
    fn peek(&mut self) -> Option<u8> {
        let bytes = self.text.as_bytes();
        while bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
        bytes.get(self.at).copied()
    }

    fn string(&mut self) -> Option<(Range<usize>, String)> {
        let start = self.at;
        let bytes = self.text.as_bytes();
        self.at += 1;
        while *bytes.get(self.at)? != b'"' {
            self.at += if bytes[self.at] == b'\\' { 2 } else { 1 };
        }
        self.at += 1;
        let span = start..self.at;
        Some((span.clone(), serde_json::from_str(self.text.get(span)?).ok()?))
    }

    fn value(&mut self) -> Option<Node> {
        let first = self.peek()?;
        let start = self.at;
        let kind = match first {
            b'"' => Kind::Text(self.string()?.1),
            b'{' | b'[' => {
                self.at += 1;
                let (mut members, mut items) = (Vec::new(), Vec::new());
                loop {
                    match self.peek()? {
                        b'}' | b']' => break,
                        b',' => self.at += 1,
                        _ if first == b'{' => {
                            let (at, key) = self.string()?;
                            if self.peek()? != b':' {
                                return None;
                            }
                            self.at += 1;
                            members.push(Member { key, at, value: self.value()? });
                        }
                        _ => items.push(self.value()?),
                    }
                }
                self.at += 1;
                if first == b'{' {
                    Kind::Table(members)
                } else {
                    Kind::List(items)
                }
            }
            _ => {
                let rest = &self.text[start..];
                self.at += rest.find(|c: char| c.is_ascii_whitespace() || ",]}".contains(c)).unwrap_or(rest.len());
                Kind::Other
            }
        };
        Some(Node { span: start..self.at, form: Form::Inline, kind })
    }
}

fn toml_table(table: &toml_edit::Table, form: Form) -> Node {
    let members = table
        .iter()
        .filter_map(|(name, item)| {
            let value = match item {
                toml_edit::Item::None => return None,
                toml_edit::Item::Value(value) => toml_value(value),
                toml_edit::Item::Table(table) => toml_child(table),
                toml_edit::Item::ArrayOfTables(tables) => {
                    Node { span: 0..0, form: Form::Header, kind: Kind::List(tables.iter().map(toml_child).collect()) }
                }
            };
            Some(Member { key: name.into(), at: table.key(name)?.span().unwrap_or_default(), value })
        })
        .collect();
    Node { span: table.span().unwrap_or_default(), form, kind: Kind::Table(members) }
}

fn toml_child(table: &toml_edit::Table) -> Node {
    toml_table(table, if table.is_dotted() || table.is_implicit() { Form::Lines } else { Form::Header })
}

fn toml_value(value: &toml_edit::Value) -> Node {
    let mut form = Form::Inline;
    let kind = match value {
        toml_edit::Value::String(text) => Kind::Text(text.value().clone()),
        toml_edit::Value::Array(items) => Kind::List(items.iter().map(toml_value).collect()),
        toml_edit::Value::InlineTable(table) => {
            if table.is_dotted() {
                form = Form::Lines;
            }
            let member = |(name, value): (&str, &toml_edit::Value)| {
                Some(Member { key: name.into(), at: table.key(name)?.span()?, value: toml_value(value) })
            };
            Kind::Table(table.iter().filter_map(member).collect())
        }
        _ => Kind::Other,
    };
    Node { span: value.span().unwrap_or_default(), form, kind }
}

/// A digest of `members`, the same for equal values whatever their order,
/// layout and syntax.
pub(super) fn digest<'n>(doc: &Doc<'_>, members: impl Iterator<Item = &'n Member>) -> String {
    let mut hash = Sha256::new();
    hash_members(doc, members, &mut hash);
    format!("{:x}", hash.finalize())
}

/// The same of one value.
pub(super) fn digest_of(doc: &Doc<'_>, node: &Node) -> String {
    let mut hash = Sha256::new();
    hash_node(doc, node, &mut hash);
    format!("{:x}", hash.finalize())
}

fn hash_text(kind: u8, text: &str, hash: &mut Sha256) {
    hash.update([kind]);
    hash.update((text.len() as u64).to_le_bytes());
    hash.update(text);
}

fn hash_members<'n>(doc: &Doc<'_>, members: impl Iterator<Item = &'n Member>, hash: &mut Sha256) {
    // Of a key JSON repeats, both CLIs take the last.
    let members: BTreeMap<_, _> = members.map(|m| (m.key.as_str(), &m.value)).collect();
    hash.update(b"{");
    for (key, value) in members {
        hash_text(b'k', key, hash);
        hash_node(doc, value, hash);
    }
    hash.update(b"}");
}

fn hash_node(doc: &Doc<'_>, node: &Node, hash: &mut Sha256) {
    match &node.kind {
        Kind::Table(members) => hash_members(doc, members.iter(), hash),
        Kind::List(items) => {
            hash.update(b"[");
            items.iter().for_each(|i| hash_node(doc, i, hash));
            hash.update(b"]");
        }
        Kind::Text(text) => hash_text(b't', text, hash),
        Kind::Other => hash_text(b'o', doc.raw(&node.span), hash),
    }
}

/// New text of a container.
enum New {
    Raw(String),
    Table(Vec<(String, New)>),
    List(Vec<New>),
}

type Cuts = Vec<(Range<usize>, String)>;

impl<'a> Doc<'a> {
    fn json(&self) -> bool {
        self.syntax == Syntax::Json
    }

    fn raw(&self, span: &Range<usize>) -> &'a str {
        &self.text[span.clone()]
    }

    fn newline(&self) -> &'static str {
        let crlf = self.text.matches("\r\n").count();
        if crlf * 2 > self.text.matches('\n').count() {
            "\r\n"
        } else {
            "\n"
        }
    }

    fn string(&self, text: &str) -> String {
        // A literal string keeps a Windows path readable.
        if !self.json() && text.contains(['\\', '"']) && !text.contains('\'') && !text.contains(char::is_control) {
            return format!("'{text}'");
        }
        serde_json::Value::from(text).to_string()
    }

    fn key(&self, key: &str) -> String {
        let bare = |b: u8| b.is_ascii_alphanumeric() || b"_-".contains(&b);
        if !self.json() && !key.is_empty() && key.bytes().all(bare) {
            key.into()
        } else {
            serde_json::Value::from(key).to_string()
        }
    }

    /// The node as one inline value.
    pub fn source(&self, node: &Node) -> String {
        if node.form == Form::Inline {
            return self.raw(&node.span).into();
        }
        match &node.kind {
            Kind::Table(members) => {
                let members: Vec<_> = members.iter().map(|m| format!("{} = {}", self.raw(&m.at), self.source(&m.value))).collect();
                if members.is_empty() {
                    "{}".into()
                } else {
                    format!("{{ {} }}", members.join(", "))
                }
            }
            Kind::List(items) => format!("[{}]", items.iter().map(|i| self.source(i)).collect::<Vec<_>>().join(", ")),
            Kind::Text(_) | Kind::Other => String::new(),
        }
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(self.start, |i| i + 1)
    }

    /// Past the line `at` is on.
    fn line_end(&self, at: usize) -> usize {
        self.text[at..].find('\n').map_or(self.text.len(), |i| at + i + 1)
    }

    fn indent(&self, at: usize) -> &'a str {
        let line = &self.text[self.line_start(at)..at];
        &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
    }

    /// The first byte from `at` that is neither blank nor in a comment.
    fn solid(&self, mut at: usize, end: usize) -> usize {
        let bytes = self.text.as_bytes();
        while at < end {
            match bytes[at] {
                b if b.is_ascii_whitespace() => at += 1,
                b'#' if !self.json() => at = self.line_end(at).min(end),
                _ => break,
            }
        }
        at
    }

    fn unit(&self) -> &'a str {
        let first = self.root.members().first().map_or("", |m| self.indent(m.at.start));
        if first.is_empty() {
            "  "
        } else {
            first
        }
    }

    fn render(&self, new: &New, indent: Option<&str>) -> String {
        let (open, close, parts) = match new {
            New::Raw(raw) => return raw.clone(),
            New::Table(members) => {
                let (inner, sep) = (indent.map(|i| format!("{i}{}", self.unit())), if self.json() { ": " } else { " = " });
                let parts: Vec<_> = members.iter().map(|(k, v)| format!("{k}{sep}{}", self.render(v, inner.as_deref()))).collect();
                ('{', '}', parts)
            }
            New::List(items) => {
                let inner = indent.map(|i| format!("{i}{}", self.unit()));
                ('[', ']', items.iter().map(|v| self.render(v, inner.as_deref())).collect())
            }
        };
        if parts.is_empty() {
            return format!("{open}{close}");
        }
        match indent {
            Some(indent) => {
                let nl = self.newline();
                let inner = format!("{nl}{indent}{}", self.unit());
                format!("{open}{inner}{}{nl}{indent}{close}", parts.join(&format!(",{inner}")))
            }
            None if open == '{' && !self.json() => format!("{open} {} {close}", parts.join(", ")),
            None => format!("{open}{}{close}", parts.join(", ")),
        }
    }

    /// The members or items of an inline container, as written.
    fn items(&self, node: &Node) -> Result<Vec<Range<usize>>, String> {
        let spans: Vec<_> = match &node.kind {
            Kind::Table(members) if members.iter().all(|m| m.value.form == Form::Inline) => {
                members.iter().map(|m| m.at.start..m.value.span.end).collect()
            }
            Kind::List(items) => items.iter().map(|i| i.span.clone()).collect(),
            _ => return Err(LAYOUT.into()),
        };
        let mut at = node.span.start + 1;
        for span in &spans {
            if span.start < at || span.end <= span.start || span.end >= node.span.end {
                return Err(LAYOUT.into());
            }
            at = span.end;
        }
        Ok(spans)
    }

    /// Adds a member, with its key, or an item at the container's end.
    fn append(&self, node: &Node, key: Option<&str>, new: &New, cuts: &mut Cuts) -> Result<(), String> {
        let items = self.items(node)?;
        let (open, close) = (node.span.start + 1, node.span.end - 1);
        let nl = self.newline();
        let outer = self.indent(node.span.start);
        let written = |indent: Option<&str>| {
            let sep = if self.json() { ": " } else { " = " };
            key.map_or_else(String::new, |k| format!("{}{sep}", self.key(k))) + &self.render(new, indent)
        };
        let Some(last) = items.last() else {
            let empty = self.text[open..close].trim().is_empty();
            let spread = self.json() && (self.text.contains('\n') || self.root.members().is_empty());
            let text = if spread {
                let inner = format!("{outer}{}", self.unit());
                format!("{nl}{inner}{}{nl}{outer}", written(Some(&inner)))
            } else if node.is_table() && !self.json() {
                format!(" {} ", written(None))
            } else {
                written(None)
            };
            cuts.push((open..if empty { close } else { open }, text));
            return Ok(());
        };
        let first = &items[0];
        if !self.text[open..first.start].contains('\n') {
            cuts.push((last.end..last.end, format!(", {}", written(None))));
            return Ok(());
        }
        let inner = self.indent(first.start);
        let comma = self.solid(last.end, close);
        let has_comma = self.text.as_bytes()[comma] == b',';
        // Past a comment on the last item's line, which is that item's.
        let (mut at, line) = if has_comma { (comma + 1, self.line_end(comma)) } else { (last.end, self.line_end(last.end)) };
        if line <= close && self.solid(at, line) >= line {
            at += self.text[at..line].trim_end().len();
        }
        if !has_comma {
            cuts.push((last.end..last.end, ",".into()));
        }
        let new = written((self.json()).then_some(inner));
        cuts.push((at..at, format!("{nl}{inner}{new}{}", if has_comma { "," } else { "" })));
        Ok(())
    }

    /// Takes out an item with its comma, and its line where nothing else is on it.
    fn remove_item(&self, node: &Node, index: usize, cuts: &mut Cuts) -> Result<(), String> {
        let items = self.items(node)?;
        let item = items.get(index).ok_or(LAYOUT)?;
        let (open, close) = (node.span.start + 1, node.span.end - 1);
        let blank = |r: Range<usize>| self.text[r].trim().is_empty();
        if items.len() == 1 && blank(open..item.start) && blank(item.end..close) {
            cuts.push((open..close, String::new()));
            return Ok(());
        }
        let comma = self.solid(item.end, close);
        let mut end = item.end;
        if self.text.as_bytes()[comma] == b',' {
            if blank(item.end..comma) {
                end = comma + 1;
            } else {
                cuts.push((comma..comma + 1, String::new()));
            }
        } else if let Some(before) = index.checked_sub(1).map(|i| &items[i]) {
            let comma = self.solid(before.end, item.start);
            if blank(comma + 1..item.start) {
                cuts.push((comma..item.end, String::new()));
                return Ok(());
            }
            cuts.push((comma..comma + 1, String::new()));
        }
        let (line, next) = (self.line_start(item.start), self.line_end(end));
        let cut = if line >= open && next <= close && blank(line..item.start) && blank(end..next) {
            line..next
        } else {
            let spaces = self.text[end..close].len() - self.text[end..close].trim_start_matches([' ', '\t']).len();
            item.start..end + spaces
        };
        cuts.push((cut, String::new()));
        Ok(())
    }

    /// Past the last line of the table's own keys, not of a table with a
    /// header of its own below it.
    fn own_end(&self, table: &Node) -> usize {
        fn last(node: &Node) -> usize {
            let own = |m: &Member| match m.value.form {
                Form::Inline => m.value.span.end,
                Form::Lines => last(&m.value),
                Form::Header => 0,
            };
            node.members().iter().map(own).max().unwrap_or(0)
        }
        let at = last(table).max(if table.form == Form::Header { table.span.end } else { 0 });
        if at == 0 {
            0
        } else {
            self.line_end(at)
        }
    }

    fn set(&self, table: &Node, key: &str, value: String, cuts: &mut Cuts) -> Result<(), String> {
        if let Some(member) = table.member(key) {
            if member.value.form != Form::Inline {
                return Err(LAYOUT.into());
            }
            cuts.push((member.value.span.clone(), value));
        } else if table.form == Form::Inline {
            self.append(table, Some(key), &New::Raw(value), cuts)?;
        } else {
            let at = self.own_end(table);
            let nl = self.newline();
            let before = if at > 0 && !self.text[..at].ends_with('\n') { nl } else { "" };
            let indent = table.members().first().map_or("", |m| self.indent(m.at.start));
            cuts.push((at..at, format!("{before}{indent}{} = {value}{nl}", self.key(key))));
        }
        Ok(())
    }

    fn unset(&self, table: &Node, key: &str, cuts: &mut Cuts) -> Result<(), String> {
        let Some(index) = table.members().iter().rposition(|m| m.key == key) else { return Ok(()) };
        if table.form == Form::Inline {
            return self.remove_item(table, index, cuts);
        }
        let member = &table.members()[index];
        if member.value.form != Form::Inline {
            return Err(LAYOUT.into());
        }
        let (start, end) = (self.line_start(member.at.start), member.value.span.end);
        let rest = &self.text[end..self.line_end(end)];
        let after = rest.trim_start_matches([' ', '\t']);
        // A comment on the line is kept, at the line's indent.
        let cut = if after.starts_with('#') {
            start + self.indent(member.at.start).len()..end + rest.len() - after.len()
        } else {
            start..end + rest.len()
        };
        cuts.push((cut, String::new()));
        Ok(())
    }

    /// Every table with a header in `node`, itself included, with its path.
    fn headers<'n>(node: &'n Node, path: &[&'n str], array: bool, out: &mut Vec<(Vec<&'n str>, bool, &'n Node)>) {
        if node.form == Form::Header && node.is_table() {
            out.push((path.to_vec(), array, node));
        }
        for member in node.members() {
            let path: Vec<_> = path.iter().copied().chain([member.key.as_str()]).collect();
            Self::headers(&member.value, &path, false, out);
        }
        if node.form == Form::Header {
            for item in node.list().unwrap_or_default() {
                Self::headers(item, path, true, out);
            }
        }
    }

    /// Takes out `node`'s tables, each header with the lines of its keys.
    /// Comments above a header stay: nothing says whose they are.
    fn remove_tables(&self, node: &Node, cuts: &mut Cuts) {
        let mut tables = Vec::new();
        Self::headers(node, &[], true, &mut tables);
        tables.sort_by_key(|(_, _, table)| table.span.start);
        // One blank line is left where the tables were, not those on both sides.
        let (mut last, mut open) = (None, false);
        for (_, _, table) in tables {
            let start = self.line_start(table.span.start);
            let mut end = self.own_end(table);
            if last != Some(start) {
                open = self.text[self.start..start].lines().next_back().is_none_or(|l| l.trim().is_empty());
            }
            if open {
                while end < self.text.len() && self.text[end..self.line_end(end)].trim().is_empty() {
                    end = self.line_end(end);
                }
            }
            last = Some(end);
            cuts.push((start..end, String::new()));
        }
    }

    /// The value, or the tables with a header that make it up.
    fn ranges(&self, node: &Node) -> Vec<Range<usize>> {
        if node.form == Form::Inline {
            return vec![node.span.clone()];
        }
        let mut tables = Vec::new();
        Self::headers(node, &[], true, &mut tables);
        tables.iter().map(|(_, _, table)| self.line_start(table.span.start)..self.own_end(table)).collect()
    }

    /// The ranges of the file that are the hook's: its own value or tables, and
    /// those of a group that goes with it, but not what else the group's list
    /// of hooks has.
    fn own(&self, found: &Found<'_>) -> Vec<Range<usize>> {
        let inline = found.handler.form == Form::Inline;
        let mut own = self.ranges(found.handler);
        if found.alone() && found.group.form == Form::Header {
            let list = &found.handlers.span;
            for table in self.ranges(found.group) {
                if inline && table.contains(&list.start) {
                    own.extend([table.start..list.start, list.end..table.end]);
                } else {
                    own.push(table);
                }
            }
        }
        own
    }

    /// Whether `changed` has every comment of the file, but for those in `own`.
    fn keeps_comments(&self, changed: &str, mut own: Vec<Range<usize>>) -> bool {
        if self.json() {
            return true;
        }
        // Merged, so that each comment is looked up once however many there are.
        own.sort_by_key(|r| r.start);
        own.dedup_by(|next, last| {
            let within = next.start <= last.end;
            if within {
                last.end = last.end.max(next.end);
            }
            within
        });
        let owned = |at: usize| own[..own.partition_point(|r| r.start <= at)].last().is_some_and(|r| at < r.end);
        let mut there: HashMap<&str, usize> = HashMap::new();
        for comment in comments(changed) {
            *there.entry(&changed[comment]).or_default() += 1;
        }
        comments(self.text).into_iter().filter(|c| !owned(c.start)).all(|comment| {
            there.get_mut(self.raw(&comment)).is_some_and(|left| {
                let some = *left > 0;
                *left = left.saturating_sub(1);
                some
            })
        })
    }

    /// `node`'s tables as text for under another event, a blank line between them.
    fn moved_tables(&self, node: &Node, event: &str, below: &[&str]) -> String {
        let mut tables = Vec::new();
        Self::headers(node, below, true, &mut tables);
        tables.sort_by_key(|(_, _, table)| table.span.start);
        let nl = self.newline();
        let mut out = Vec::new();
        for (path, array, table) in tables {
            let path: Vec<_> = ["hooks", event].into_iter().chain(path).map(|k| self.key(k)).collect();
            let (open, close) = if array { ("[[", "]]") } else { ("[", "]") };
            let body = self.text[table.span.end..self.own_end(table)].trim_end_matches(['\r', '\n']);
            out.push(format!("{open}{}{close}{body}{nl}", path.join(".")));
        }
        out.join(nl)
    }
}

/// The comments of a TOML text that parses, each to its line's end.
fn comments(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'#' => {
                let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
                found.push(at..at + text[at..end].trim_end().len());
                at = end;
            }
            quote @ (b'"' | b'\'') => {
                let long = bytes[at..].starts_with(&[quote; 3]);
                let close: &[u8] = if long { &[quote; 3] } else { &[quote] };
                at += close.len();
                while at < bytes.len() && !bytes[at..].starts_with(close) {
                    at += if quote == b'"' && bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += close.len();
                // A long string may end in one or two quotes of its own.
                while long && bytes.get(at) == Some(&quote) {
                    at += 1;
                }
            }
            _ => at += 1,
        }
    }
    found
}

fn cut(text: &str, mut cuts: Cuts) -> Result<String, String> {
    cuts.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(text.len() + cuts.iter().map(|(_, new)| new.len()).sum::<usize>());
    let mut at = 0;
    for (range, new) in cuts {
        out.push_str(text.get(at..range.start).ok_or(LAYOUT)?);
        out.push_str(&new);
        at = range.end;
    }
    out.push_str(text.get(at..).ok_or(LAYOUT)?);
    Ok(out)
}

struct Found<'n> {
    events: &'n Node,
    event: &'n Member,
    groups: &'n [Node],
    group: &'n Node,
    handlers: &'n Node,
    handler: &'n Node,
}

impl Found<'_> {
    fn alone(&self) -> bool {
        self.handlers.list().is_some_and(|l| l.len() == 1)
    }
}

fn find<'n>(doc: &'n Doc<'_>, at: &Place) -> Result<Found<'n>, String> {
    let found = || {
        let events = doc.root.get("hooks")?;
        let event = events.member(&at.event)?;
        let groups = event.value.list()?;
        let group = groups.get(at.group)?;
        let handlers = group.get("hooks")?;
        let handler = handlers.list()?.get(at.handler).filter(|h| h.is_table())?;
        Some(Found { events, event, groups, group, handlers, handler })
    };
    let found = found().ok_or(MOVED)?;
    if [&doc.root, found.events, found.group, found.handler].into_iter().any(Node::repeats_a_key) {
        return Err("The file repeats a key around this hook. Edit the file itself.".into());
    }
    Ok(found)
}

/// `text` with the one change made. What the change does not name stays byte for byte.
/// `windows` has a command hook's own Windows field stand for its command.
pub(super) fn change(doc: &Doc<'_>, change: &Change, windows: bool) -> Result<String, String> {
    change_with(doc, change, windows, None)
}

/// `change`, of a hook that also has `args`. With None a hook keeps its own.
pub(super) fn change_with(doc: &Doc<'_>, change: &Change, windows: bool, args: Option<&[String]>) -> Result<String, String> {
    let mut want = plain(doc, &doc.root);
    let (changed, from) = match change {
        Change::Add { hook } => (add(doc, hook, args)?, None),
        Change::Remove { at } => (remove(doc, at)?, Some(at)),
        Change::Edit { at, hook } => (edit(doc, at, hook, windows, args)?, Some(at)),
    };
    ask(doc, &mut want, change, windows, args)?;
    let back = read(doc.syntax, &changed).ok_or(LAYOUT)?;
    let from = from.map(|at| at.event.as_str());
    if tidy(plain(&back, &back.root), from) != tidy(want, from) {
        return Err(LAYOUT.into());
    }
    let own = if let Change::Remove { at } = change { doc.own(&find(doc, at)?) } else { Vec::new() };
    if !doc.keeps_comments(&changed, own) {
        return Err(COMMENT.into());
    }
    Ok(changed)
}

/// `to` with the hook at `at` of another text of the same kind, in a group of
/// its own that has every field of the group it is in there.
pub(super) fn carry(from: &Doc<'_>, at: &Place, to: &Doc<'_>) -> Result<String, String> {
    let found = find(from, at)?;
    let changed = if headed(to, &at.event) {
        append_tables(to, &at.event, &group_tables(from, &found, &at.event, None))?
    } else {
        append_group(to, &at.event, group_inline(from, &found, None))?
    };
    let mut group = plain(from, found.group);
    group.put("hooks", Some(Plain::List(vec![plain(from, found.handler)])))?;
    let mut want = plain(to, &to.root);
    want.slot("hooks", Plain::Table(Vec::new()))?.slot(&at.event, Plain::List(Vec::new()))?.list()?.push(group);
    let back = read(to.syntax, &changed).ok_or(LAYOUT)?;
    if tidy(plain(&back, &back.root), None) != tidy(want, None) {
        return Err(LAYOUT.into());
    }
    Ok(changed)
}

/// `text` without the one hook of a group, which stays where it is with none:
/// the groups behind it keep their numbers.
pub(super) fn empty(doc: &Doc<'_>, at: &Place) -> Result<String, String> {
    let found = find(doc, at)?;
    if !found.alone() {
        return Err(LAYOUT.into());
    }
    let mut cuts = Vec::new();
    if found.handlers.form == Form::Header {
        doc.remove_tables(found.handler, &mut cuts);
    } else {
        doc.remove_item(found.handlers, at.handler, &mut cuts)?;
    }
    let changed = cut(doc.text, cuts)?;
    let back = read(doc.syntax, &changed).ok_or(LAYOUT)?;
    // A list of tables goes with its last one.
    let emptied = |doc: &Doc<'_>| -> Result<Plain, String> {
        let mut content = plain(doc, &doc.root);
        let groups = content.slot("hooks", Plain::Table(Vec::new()))?.slot(&at.event, Plain::List(Vec::new()))?.list()?;
        groups.get_mut(at.group).ok_or(LAYOUT)?.put("hooks", None)?;
        content.sort();
        Ok(content)
    };
    if emptied(&back)? != emptied(doc)? {
        return Err(LAYOUT.into());
    }
    let handlers = |doc: &Doc<'_>| {
        let group = doc.root.get("hooks").and_then(|h| h.get(&at.event)).and_then(Node::list).and_then(|g| g.get(at.group));
        group.and_then(|g| g.get("hooks")).and_then(Node::list).map_or(0, <[Node]>::len)
    };
    if handlers(&back) != 0 {
        return Err(LAYOUT.into());
    }
    if !doc.keeps_comments(&changed, doc.ranges(found.handler)) {
        return Err(COMMENT.into());
    }
    Ok(changed)
}

/// Whether the edit puts the hook at the end of an event's groups. The matcher
/// is the group's: with other hooks in it, this one gets a group of its own.
pub(super) fn moves(doc: &Doc<'_>, at: &Place, hook: &Draft) -> Result<bool, String> {
    let found = find(doc, at)?;
    Ok(at.event != hook.event || (rematched(&found, hook) && !found.alone()))
}

fn rematched(found: &Found<'_>, hook: &Draft) -> bool {
    found.group.get("matcher").and_then(Node::text).unwrap_or_default() != hook.matcher
}

/// `args` as one inline list.
fn list_of(doc: &Doc<'_>, args: &[String]) -> New {
    New::Raw(doc.render(&New::List(args.iter().map(|a| New::Raw(doc.string(a))).collect()), None))
}

fn add(doc: &Doc<'_>, hook: &Draft, args: Option<&[String]>) -> Result<String, String> {
    let raw = |s: &str| New::Raw(s.into());
    let mut handler = vec![(doc.key("type"), raw(&doc.string("command"))), (doc.key("command"), raw(&doc.string(&hook.command)))];
    if let Some(args) = args {
        handler.push((doc.key("args"), list_of(doc, args)));
    }
    if !hook.timeout.is_empty() {
        handler.push((doc.key("timeout"), raw(&hook.timeout)));
    }
    let matcher = (!hook.matcher.is_empty()).then(|| (doc.key("matcher"), raw(&doc.string(&hook.matcher))));
    if headed(doc, &hook.event) {
        let nl = doc.newline();
        let lines = |table: &[(String, New)]| table.iter().map(|(k, v)| format!("{k} = {}{nl}", doc.render(v, None))).collect::<String>();
        let event = doc.key(&hook.event);
        let matcher = matcher.map_or_else(String::new, |m| lines(&[m]));
        let block = format!("[[hooks.{event}]]{nl}{matcher}{nl}[[hooks.{event}.hooks]]{nl}{}", lines(&handler));
        return append_tables(doc, &hook.event, &block);
    }
    let group = matcher.into_iter().chain([(doc.key("hooks"), New::List(vec![New::Table(handler)]))]).collect();
    append_group(doc, &hook.event, New::Table(group))
}

/// Whether a new group of `event` gets a `[[hooks.<event>]]` header.
fn headed(doc: &Doc<'_>, event: &str) -> bool {
    let hooks = doc.root.get("hooks");
    let form = hooks.and_then(|h| h.get(event)).or(hooks).map(|n| n.form);
    !doc.json() && form != Some(Form::Inline)
}

fn append_group(doc: &Doc<'_>, event: &str, group: New) -> Result<String, String> {
    let mut cuts = Vec::new();
    let events = doc.root.get("hooks");
    if [Some(&doc.root), events].into_iter().flatten().any(Node::repeats_a_key) {
        return Err("The file repeats a key around its hooks. Edit the file itself.".into());
    }
    match (events, events.and_then(|e| e.get(event))) {
        (_, Some(groups)) if groups.list().is_some() => doc.append(groups, None, &group, &mut cuts)?,
        (Some(events), None) if events.is_table() => doc.append(events, Some(event), &New::List(vec![group]), &mut cuts)?,
        (None, _) => {
            let events = New::Table(vec![(doc.key(event), New::List(vec![group]))]);
            doc.append(&doc.root, Some("hooks"), &events, &mut cuts)?;
        }
        _ => return Err(LAYOUT.into()),
    }
    cut(doc.text, cuts)
}

/// Puts `block` below the event's last table, else below the hooks' last, else
/// at the file's end.
fn append_tables(doc: &Doc<'_>, event: &str, block: &str) -> Result<String, String> {
    let hooks = doc.root.get("hooks");
    let end = |node: &Node| {
        let mut tables = Vec::new();
        Doc::headers(node, &[], true, &mut tables);
        tables.iter().map(|(_, _, table)| doc.own_end(table)).max().unwrap_or(0)
    };
    let at = match hooks.and_then(|h| h.get(event)).map_or(0, end) {
        0 => hooks.map_or(0, |h| h.members().iter().filter(|m| m.value.list().is_some()).map(|m| end(&m.value)).max().unwrap_or(0)),
        at => at,
    };
    let at = if at == 0 { doc.text.len() } else { at };
    let nl = doc.newline();
    let (before, after) = doc.text.split_at(at);
    let mut out = String::from(before);
    if before.len() > doc.start && !before.ends_with('\n') {
        out.push_str(nl);
    }
    if out[doc.start..].lines().next_back().is_some_and(|l| !l.trim().is_empty()) {
        out.push_str(nl);
    }
    out.push_str(block);
    if after.lines().next().is_some_and(|l| !l.trim().is_empty()) {
        out.push_str(nl);
    }
    out.push_str(after);
    Ok(out)
}

fn remove(doc: &Doc<'_>, at: &Place) -> Result<String, String> {
    let found = find(doc, at)?;
    let mut cuts = Vec::new();
    let mut tables = true;
    // A group with no hook left does nothing, nor does an event with no group.
    if !found.alone() {
        if found.handlers.form == Form::Header {
            doc.remove_tables(found.handler, &mut cuts);
        } else {
            doc.remove_item(found.handlers, at.handler, &mut cuts)?;
            tables = false;
        }
    } else if found.event.value.form == Form::Header {
        doc.remove_tables(found.group, &mut cuts);
    } else if found.groups.len() > 1 {
        doc.remove_item(&found.event.value, at.group, &mut cuts)?;
        tables = false;
    } else {
        // An event's list with a comment of its own stays, without a hook.
        let (list, group) = (&found.event.value.span, &found.group.span);
        let noted = !doc.json() && comments(doc.text).iter().any(|c| list.contains(&c.start) && !group.contains(&c.start));
        if noted {
            doc.remove_item(&found.event.value, at.group, &mut cuts)?;
        } else {
            doc.unset(found.events, &at.event, &mut cuts)?;
        }
        tables = false;
    }
    let mut out = cut(doc.text, cuts)?;
    let blank_end = |s: &str| s.lines().next_back().is_some_and(|l| l.trim().is_empty());
    if tables && blank_end(&out) && !blank_end(doc.text) {
        out.truncate(out.trim_end().len());
        if out.len() > doc.start {
            out.push_str(doc.newline());
        }
    }
    Ok(out)
}

fn edit(doc: &Doc<'_>, at: &Place, hook: &Draft, windows: bool, args: Option<&[String]>) -> Result<String, String> {
    let found = find(doc, at)?;
    let get = |key: &str| found.handler.get(key).and_then(Node::text);
    if get("type") != Some("command") || get("command").is_none() {
        return Err("Only a command hook is edited here. Edit the file itself.".into());
    }
    let mut cuts = Vec::new();
    let key = run_key(found.handler, windows);
    if get(key) != Some(&hook.command) {
        doc.set(found.handler, key, doc.string(&hook.command), &mut cuts)?;
    }
    if let Some(args) = args {
        let same = found
            .handler
            .get("args")
            .and_then(Node::list)
            .is_some_and(|there| there.len() == args.len() && there.iter().zip(args).all(|(there, arg)| there.text() == Some(arg)));
        if !same {
            doc.set(found.handler, "args", doc.render(&list_of(doc, args), None), &mut cuts)?;
        }
    }
    let timeout = found.handler.get("timeout").map(|n| doc.raw(&n.span)).unwrap_or_default();
    if timeout != hook.timeout {
        if hook.timeout.is_empty() {
            doc.unset(found.handler, "timeout", &mut cuts)?;
        } else {
            doc.set(found.handler, "timeout", hook.timeout.clone(), &mut cuts)?;
        }
    }
    let (moves, rematched) = (moves(doc, at, hook)?, rematched(&found, hook));
    if rematched && found.alone() {
        if hook.matcher.is_empty() {
            doc.unset(found.group, "matcher", &mut cuts)?;
        } else {
            doc.set(found.group, "matcher", doc.string(&hook.matcher), &mut cuts)?;
        }
    }
    let edited = cut(doc.text, cuts)?;
    if !moves {
        return Ok(edited);
    }
    let doc = read(doc.syntax, &edited).ok_or(LAYOUT)?;
    let found = find(&doc, at)?;
    let matcher = rematched.then_some(hook.matcher.as_str());
    let source = if headed(&doc, &hook.event) {
        Source::Tables(group_tables(&doc, &found, &hook.event, matcher))
    } else {
        Source::Group(group_inline(&doc, &found, matcher))
    };
    let without = remove(&doc, at)?;
    let doc = read(doc.syntax, &without).ok_or(LAYOUT)?;
    match source {
        Source::Tables(block) => append_tables(&doc, &hook.event, &block),
        Source::Group(group) => append_group(&doc, &hook.event, group),
    }
}

enum Source {
    Tables(String),
    Group(New),
}

/// The group with this handler alone in it, whatever else the group has kept.
/// `matcher` is a changed one that the group itself does not have yet.
fn group_inline(doc: &Doc<'_>, found: &Found<'_>, matcher: Option<&str>) -> New {
    if found.alone() {
        return New::Raw(doc.source(found.group));
    }
    let raw = |node: &Node| New::Raw(doc.source(node));
    let new_matcher = matcher.filter(|m| !m.is_empty()).map(|m| (doc.key("matcher"), New::Raw(doc.string(m))));
    let kept = found.group.members().iter().filter(|m| matcher.is_none() || m.key != "matcher").map(|m| {
        let value = if m.key == "hooks" { New::List(vec![raw(found.handler)]) } else { raw(&m.value) };
        (doc.raw(&m.at).to_owned(), value)
    });
    New::Table(new_matcher.into_iter().chain(kept).collect())
}

fn group_tables(doc: &Doc<'_>, found: &Found<'_>, event: &str, matcher: Option<&str>) -> String {
    if found.alone() && found.group.form == Form::Header {
        return doc.moved_tables(found.group, event, &[]);
    }
    let nl = doc.newline();
    let key = doc.key(event);
    let mut out = format!("[[hooks.{key}]]{nl}");
    if let Some(matcher) = matcher.filter(|m| !m.is_empty() && !found.alone()) {
        out += &format!("matcher = {}{nl}", doc.string(matcher));
    }
    for m in found.group.members() {
        if m.key != "hooks" && (m.key != "matcher" || matcher.is_none() || found.alone()) {
            out += &format!("{} = {}{nl}", doc.raw(&m.at), doc.source(&m.value));
        }
    }
    out += nl;
    if found.handler.form == Form::Header {
        out += &doc.moved_tables(found.handler, event, &["hooks"]);
    } else {
        out += &format!("[[hooks.{key}.hooks]]{nl}");
        for m in found.handler.members() {
            out += &format!("{} = {}{nl}", doc.raw(&m.at), doc.source(&m.value));
        }
    }
    out
}

/// A file's content without its layout, for comparing.
#[derive(Clone, Debug, PartialEq)]
enum Plain {
    Table(Vec<(String, Plain)>),
    List(Vec<Plain>),
    Text(String),
    Other(String),
}

fn plain(doc: &Doc<'_>, node: &Node) -> Plain {
    match &node.kind {
        Kind::Table(members) => Plain::Table(members.iter().map(|m| (m.key.clone(), plain(doc, &m.value))).collect()),
        Kind::List(items) => Plain::List(items.iter().map(|i| plain(doc, i)).collect()),
        Kind::Text(text) => Plain::Text(text.clone()),
        Kind::Other => Plain::Other(doc.raw(&node.span).into()),
    }
}

impl Plain {
    fn table(&mut self) -> Result<&mut Vec<(String, Plain)>, String> {
        if let Self::Table(members) = self {
            Ok(members)
        } else {
            Err(LAYOUT.into())
        }
    }

    fn list(&mut self) -> Result<&mut Vec<Plain>, String> {
        if let Self::List(items) = self {
            Ok(items)
        } else {
            Err(LAYOUT.into())
        }
    }

    fn slot(&mut self, key: &str, empty: Plain) -> Result<&mut Plain, String> {
        let members = self.table()?;
        let at = members.iter().rposition(|(k, _)| k == key).unwrap_or_else(|| {
            members.push((key.into(), empty));
            members.len() - 1
        });
        Ok(&mut members[at].1)
    }

    fn put(&mut self, key: &str, value: Option<Plain>) -> Result<(), String> {
        let members = self.table()?;
        members.retain(|(k, _)| k != key);
        members.extend(value.map(|v| (key.into(), v)));
        Ok(())
    }

    fn sort(&mut self) {
        match self {
            Self::Table(members) => {
                members.sort_by(|a, b| a.0.cmp(&b.0));
                members.iter_mut().for_each(|(_, v)| v.sort());
            }
            Self::List(items) => items.iter_mut().for_each(Self::sort),
            Self::Text(_) | Self::Other(_) => {}
        }
    }
}

/// Without the order of keys, and without `hooks` where it is empty: a
/// TOML table goes with its last header. The list of the event `from`, which a
/// hook was taken from, may stay for its comments.
fn tidy(mut content: Plain, from: Option<&str>) -> Plain {
    content.sort();
    if let Plain::Table(members) = &mut content {
        if let Some(Plain::Table(events)) = members.iter_mut().find(|(k, _)| k == "hooks").map(|(_, v)| v) {
            events.retain(|(k, v)| Some(k.as_str()) != from || *v != Plain::List(Vec::new()));
        }
        members.retain(|(k, v)| k != "hooks" || *v != Plain::Table(Vec::new()));
    }
    content
}

/// Makes the change in the content alone, which the changed text has to match.
fn ask(doc: &Doc<'_>, content: &mut Plain, change: &Change, windows: bool, args: Option<&[String]>) -> Result<(), String> {
    let args = args.map(|args| Plain::List(args.iter().cloned().map(Plain::Text).collect()));
    let some = |s: &str| (!s.is_empty()).then(|| Plain::Text(s.into()));
    let number = |s: &str| (!s.is_empty()).then(|| Plain::Other(s.into()));
    let hooks = content.slot("hooks", Plain::Table(Vec::new()))?;
    let (at, hook) = match change {
        Change::Add { hook } => {
            let mut handler = Plain::Table(vec![("type".into(), Plain::Text("command".into()))]);
            handler.put("command", Some(Plain::Text(hook.command.clone())))?;
            handler.put("args", args)?;
            handler.put("timeout", number(&hook.timeout))?;
            let mut group = Plain::Table(vec![("hooks".into(), Plain::List(vec![handler]))]);
            group.put("matcher", some(&hook.matcher))?;
            hooks.slot(&hook.event, Plain::List(Vec::new()))?.list()?.push(group);
            return Ok(());
        }
        Change::Remove { at } => (at, None),
        Change::Edit { at, hook } => (at, Some(hook)),
    };
    let found = find(doc, at)?;
    let groups = hooks.slot(&at.event, Plain::List(Vec::new()))?.list()?;
    let group = groups.get_mut(at.group).ok_or(LAYOUT)?;
    let handlers = group.slot("hooks", Plain::List(Vec::new()))?.list()?;
    let mut taken = None;
    if let Some(hook) = hook {
        let handler = &mut handlers[at.handler];
        handler.put(run_key(found.handler, windows), Some(Plain::Text(hook.command.clone())))?;
        if args.is_some() {
            handler.put("args", args)?;
        }
        handler.put("timeout", number(&hook.timeout))?;
        let handler = handler.clone();
        let rematched = rematched(&found, hook);
        let mut own = group.clone();
        own.put("hooks", Some(Plain::List(vec![handler])))?;
        if rematched {
            own.put("matcher", some(&hook.matcher))?;
        }
        if at.event == hook.event && (!rematched || found.alone()) {
            if found.alone() {
                *group = own;
            }
            return Ok(());
        }
        taken = Some((&hook.event, own));
    }
    let handlers = group.slot("hooks", Plain::List(Vec::new()))?.list()?;
    handlers.remove(at.handler);
    if handlers.is_empty() {
        groups.remove(at.group);
    }
    if groups.is_empty() {
        hooks.put(&at.event, None)?;
    }
    if let Some((event, own)) = taken {
        hooks.slot(event, Plain::List(Vec::new()))?.list()?.push(own);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Syntax::{Json, Toml};

    fn place(event: &str, group: usize, handler: usize) -> Place {
        Place { event: event.into(), group, handler }
    }

    fn draft(event: &str, matcher: &str, command: &str, timeout: &str) -> Draft {
        Draft { event: event.into(), matcher: matcher.into(), command: command.into(), timeout: timeout.into() }
    }

    fn add(event: &str, matcher: &str, command: &str, timeout: &str) -> Change {
        Change::Add { hook: draft(event, matcher, command, timeout) }
    }

    fn edit(at: Place, event: &str, matcher: &str, command: &str, timeout: &str) -> Change {
        Change::Edit { at, hook: draft(event, matcher, command, timeout) }
    }

    fn remove(event: &str, group: usize, handler: usize) -> Change {
        Change::Remove { at: place(event, group, handler) }
    }

    fn change(syntax: Syntax, text: &str, change: &Change) -> Result<String, String> {
        super::change(&read(syntax, text).ok_or(LAYOUT)?, change, false)
    }

    #[track_caller]
    fn becomes(syntax: Syntax, before: &str, made: &Change, after: &str) {
        assert_eq!(change(syntax, before, made).unwrap(), after);
        // The same file with the other line ending keeps that one throughout.
        let crlf = |s: &str| s.replace('\n', "\r\n");
        assert_eq!(change(syntax, &crlf(before), made).unwrap(), crlf(after));
    }

    const SETTINGS: &str = r#"{
  "model": "opus",
  "hooks": {
    "Stop": [
      {
        "hooks": [
          { "type": "command", "command": "a", "later": [1.0, 2e3] },
          {
            "type": "sonar",
            "ping": true
          }
        ]
      }
    ],
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "b",
            "timeout": 30
          }
        ]
      }
    ]
  },
  "zeta": 1.50
}
"#;

    #[test]
    fn json_changes_only_the_bytes_of_the_hook() {
        becomes(
            Json,
            SETTINGS,
            &edit(place("PreToolUse", 0, 0), "PreToolUse", "Edit|Write", r#"say "b""#, ""),
            &SETTINGS.replace("\"Bash\"", "\"Edit|Write\"").replace("\"b\",\n            \"timeout\": 30", r#""say \"b\"""#),
        );
        becomes(
            Json,
            SETTINGS,
            &edit(place("Stop", 0, 0), "Stop", "", "a", "5"),
            &SETTINGS.replace("[1.0, 2e3] }", "[1.0, 2e3], \"timeout\": 5 }"),
        );
        becomes(
            Json,
            SETTINGS,
            &remove("Stop", 0, 0),
            &SETTINGS.replace("          { \"type\": \"command\", \"command\": \"a\", \"later\": [1.0, 2e3] },\n", ""),
        );
        let group = "\n      {\n        \"matcher\": \"Bash\",\n        \"hooks\": [\n          {\n            \"type\": \"command\",\n            \
                     \"command\": \"b\",\n            \"timeout\": 30\n          }\n        ]\n      }";
        assert!(SETTINGS.contains(group));
        becomes(Json, SETTINGS, &remove("PreToolUse", 0, 0), &SETTINGS.replace(&format!(",\n    \"PreToolUse\": [{group}\n    ]"), ""));
        becomes(
            Json,
            SETTINGS,
            &add("PreToolUse", "Bash", "b", "30"),
            &SETTINGS.replace(&format!("{group}\n"), &format!("{group},{group}\n")),
        );
    }

    #[test]
    fn json_moves_a_hook_with_its_unknown_fields() {
        let moved = change(Json, SETTINGS, &edit(place("Stop", 0, 0), "PreToolUse", "", "a", "")).unwrap();
        let handler = r#"{ "type": "command", "command": "a", "later": [1.0, 2e3] }"#;
        assert_eq!(moved.matches(handler).count(), 1);
        let group = format!("      {{\n        \"hooks\": [\n          {handler}\n        ]\n      }}\n    ]\n  }},\n  \"zeta\": 1.50");
        assert!(moved.contains(&group), "{moved}");
        // The matcher is the group's, so a hook that shares one leaves it.
        let split = change(Json, SETTINGS, &edit(place("Stop", 0, 0), "Stop", "x", "a", "")).unwrap();
        let doc = read(Json, &split).unwrap();
        let groups = doc.root.get("hooks").unwrap().get("Stop").unwrap().list().unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[1].get("matcher").unwrap().text(), Some("x"));
        assert!(groups[0].get("matcher").is_none());
    }

    #[test]
    fn json_gets_its_first_hook_in_the_files_own_layout() {
        let hook = add("Stop", "", "a", "");
        let block =
            "\"hooks\": {\n    \"Stop\": [\n      {\n        \"hooks\": [\n          {\n            \"type\": \"command\",\n            \
                     \"command\": \"a\"\n          }\n        ]\n      }\n    ]\n  }";
        becomes(Json, "{}\n", &hook, &format!("{{\n  {block}\n}}\n"));
        becomes(Json, "{\n  \"a\": 1\n}\n", &hook, &format!("{{\n  \"a\": 1,\n  {block}\n}}\n"));
        becomes(Json, "{\n  \"a\": 1,\n  \"hooks\": {}\n}\n", &hook, &format!("{{\n  \"a\": 1,\n  {block}\n}}\n"));
        becomes(Json, "{\n\t\"a\": 1\n}", &hook, &format!("{{\n\t\"a\": 1,\n\t{}\n}}", block.replace("  ", "\t")));
        let one = r#"{"a":1, "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "a"}]}]}}"#;
        becomes(Json, r#"{"a":1}"#, &hook, one);
        becomes(Json, one, &remove("Stop", 0, 0), r#"{"a":1, "hooks": {}}"#);
    }

    #[test]
    fn a_repeated_json_key_near_the_hook_is_refused_and_elsewhere_kept() {
        let twice = r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"a","timeout":1,"timeout":2}]}]}}"#;
        assert!(change(Json, twice, &remove("Stop", 0, 0)).unwrap_err().contains("repeats a key"));
        let elsewhere = r#"{"env":{"a":"1","a":"2"},"hooks":{"Stop":[{"hooks":[{"type":"command","command":"a"}]}]}}"#;
        becomes(Json, elsewhere, &remove("Stop", 0, 0), r#"{"env":{"a":"1","a":"2"},"hooks":{}}"#);
    }

    #[test]
    fn a_hook_that_is_not_where_it_was_is_not_touched() {
        for at in [remove("Stop", 0, 2), remove("Stop", 1, 0), remove("stop", 0, 0)] {
            assert_eq!(change(Json, SETTINGS, &at).unwrap_err(), MOVED);
            assert_eq!(change(Toml, CONFIG, &at).unwrap_err(), MOVED);
        }
    }

    const CONFIG: &str = r#"# My settings
model = "gpt" # the good one

[features]
hooks = true

# Before each tool
[[hooks.PreToolUse]]
matcher = "^Bash$" # shells only

# The check
[[hooks.PreToolUse.hooks]]
type = "command"
command = 'C:\hooks\b.cmd' # mine
timeout = 1_000
later = { a = 1 }

[[hooks.PreToolUse.hooks]]
type = "mcp_tool"
server = "s"
tool = "t"
[hooks.PreToolUse.hooks.input]
k = "v"

[[hooks.Stop]]
[[hooks.Stop.hooks]]
type = "command"
command = "a"

# Approvals
[hooks.state."/x/config.toml:stop:0:0"]
trusted_hash = "sha256:1"
"#;

    #[test]
    fn toml_changes_only_the_lines_of_the_hook_and_keeps_every_comment() {
        becomes(
            Toml,
            CONFIG,
            &edit(place("PreToolUse", 0, 0), "PreToolUse", "^Bash$", "it's", "1_000"),
            &CONFIG.replace(r"'C:\hooks\b.cmd'", "\"it's\""),
        );
        becomes(
            Toml,
            CONFIG,
            &edit(place("Stop", 0, 0), "Stop", "x", r"D:\a.cmd", "7"),
            &CONFIG
                .replace("[[hooks.Stop]]\n", "[[hooks.Stop]]\nmatcher = \"x\"\n")
                .replace("command = \"a\"\n", "command = 'D:\\a.cmd'\ntimeout = 7\n"),
        );
        becomes(
            Toml,
            CONFIG,
            &edit(place("PreToolUse", 0, 0), "PreToolUse", "^Bash$", r"C:\hooks\b.cmd", ""),
            &CONFIG.replace("timeout = 1_000\n", ""),
        );
        becomes(
            Toml,
            CONFIG,
            &remove("PreToolUse", 0, 1),
            &CONFIG.replace(
                "[[hooks.PreToolUse.hooks]]\ntype = \"mcp_tool\"\nserver = \"s\"\ntool = \"t\"\n[hooks.PreToolUse.hooks.input]\nk = \"v\"\n\n",
                "",
            ),
        );
        becomes(
            Toml,
            CONFIG,
            &remove("Stop", 0, 0),
            &CONFIG.replace("[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"a\"\n\n", ""),
        );
    }

    #[test]
    fn toml_adds_below_the_hooks_it_has_or_at_the_end() {
        let block = "[[hooks.Stop]]\nmatcher = \"m\"\n\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"b\"\ntimeout = 5\n";
        let hook = add("Stop", "m", "b", "5");
        becomes(Toml, CONFIG, &hook, &CONFIG.replace("command = \"a\"\n", &format!("command = \"a\"\n\n{block}")));
        assert_eq!(change(Toml, "", &hook).unwrap(), block);
        assert_eq!(change(Toml, "a = 1", &hook).unwrap(), format!("a = 1\n\n{block}"));
        becomes(Toml, "a = 1\n\n# end\n", &hook, &format!("a = 1\n\n# end\n\n{block}"));
        becomes(Toml, &format!("a = 1\n\n{block}"), &remove("Stop", 0, 0), "a = 1\n");
        becomes(Toml, block, &remove("Stop", 0, 0), "");
        let new = add("SessionEnd", "", "b", "");
        let end = "[[hooks.SessionEnd]]\n\n[[hooks.SessionEnd.hooks]]\ntype = \"command\"\ncommand = \"b\"\n";
        becomes(Toml, CONFIG, &new, &CONFIG.replace("command = \"a\"\n", &format!("command = \"a\"\n\n{end}")));
    }

    #[test]
    fn toml_moves_a_hook_with_its_comments_and_tables() {
        let moved = change(Toml, CONFIG, &edit(place("PreToolUse", 0, 0), "Stop", "^Bash$", r"C:\hooks\b.cmd", "1_000")).unwrap();
        let handler = "type = \"command\"\ncommand = 'C:\\hooks\\b.cmd' # mine\ntimeout = 1_000\nlater = { a = 1 }\n";
        let block = format!("[[hooks.Stop]]\nmatcher = \"^Bash$\"\n\n[[hooks.Stop.hooks]]\n{handler}");
        let expected = CONFIG
            .replace(&format!("[[hooks.PreToolUse.hooks]]\n{handler}\n"), "")
            .replace("command = \"a\"\n", &format!("command = \"a\"\n\n{block}"));
        // The comment above the hook stays where it was.
        assert_eq!(moved.replace("# The check\n\n", "# The check\n"), expected);
        for comment in CONFIG.split('#').skip(1).map(|c| c.lines().next().unwrap()) {
            assert!(moved.contains(comment), "{comment}");
        }
        let sole = change(Toml, CONFIG, &edit(place("Stop", 0, 0), "Interrupt", "", "a", "")).unwrap();
        assert_eq!(sole.matches("[[hooks.Interrupt]]\n\n[[hooks.Interrupt.hooks]]\ntype = \"command\"\ncommand = \"a\"\n").count(), 1);
        assert!(!sole.contains("hooks.Stop]"));
    }

    #[test]
    fn toml_arrays_written_inline_stay_inline() {
        let inline = "[hooks]\nStop = [\n  { hooks = [{ type = \"command\", command = \"a\", x = 1 }] }, # first\n]\n";
        becomes(
            Toml,
            inline,
            &add("Stop", "m", "b", "5"),
            &inline
                .replace("# first\n", "# first\n  { matcher = \"m\", hooks = [{ type = \"command\", command = \"b\", timeout = 5 }] },\n"),
        );
        becomes(
            Toml,
            inline,
            &edit(place("Stop", 0, 0), "Stop", "m", "a", "9"),
            &inline.replace("x = 1 }] }", "x = 1, timeout = 9 }], matcher = \"m\" }"),
        );
        becomes(Toml, inline, &remove("Stop", 0, 0), "[hooks]\nStop = [\n  # first\n]\n");
        let moved = change(Toml, inline, &edit(place("Stop", 0, 0), "SessionEnd", "", "a", "")).unwrap();
        assert_eq!(moved, "[hooks]\nStop = [\n  # first\n]\n\n[[hooks.SessionEnd]]\n\n[[hooks.SessionEnd.hooks]]\ntype = \"command\"\ncommand = \"a\"\nx = 1\n");
        let two = "hooks = { Stop = [{ hooks = [{ type = \"command\", command = \"a\" }, { type = \"command\", command = \"b\" }] }] }\n";
        becomes(Toml, two, &remove("Stop", 0, 0), &two.replace("{ type = \"command\", command = \"a\" }, ", ""));
        becomes(Toml, two, &remove("Stop", 0, 1), &two.replace(", { type = \"command\", command = \"b\" }", ""));
        let commented = "hooks.Stop = [\n  # one\n  { hooks = [{ type = \"command\", command = \"a\" }] },\n  # two\n  { hooks = [{ type = \"command\", command = \"b\" }] }\n]\n";
        becomes(
            Toml,
            commented,
            &remove("Stop", 1, 0),
            "hooks.Stop = [\n  # one\n  { hooks = [{ type = \"command\", command = \"a\" }] }\n  # two\n]\n",
        );
    }

    #[test]
    fn a_removal_takes_no_comment_but_the_hooks_own() {
        // Its own: within its tables, and on the lines of a group that goes with it.
        let own = "[[hooks.Stop]]\nmatcher = \"x\" # shells\n[[hooks.Stop.hooks]]\ntype = \"command\"\n# command = \"old\"\ncommand = \"a\" # mine\n";
        becomes(Toml, &format!("# top\n{own}\n# end\n"), &remove("Stop", 0, 0), "# top\n\n# end\n");
        // A sole group's list has a hook that is commented out, and one that is explained.
        let list = "[hooks]\nStop = [\n  # why\n  { hooks = [{ type = \"command\", command = \"a\" }] },\n  # { hooks = [{ type = \"command\", command = \"b\" }] },\n] # guards\n";
        let left = "[hooks]\nStop = [\n  # why\n  # { hooks = [{ type = \"command\", command = \"b\" }] },\n] # guards\n";
        becomes(Toml, list, &remove("Stop", 0, 0), left);
        assert!(change(Toml, left, &add("Stop", "", "c", "")).unwrap().contains("# why"));
        let line = "[hooks]\nStop = [{ hooks = [{ type = \"command\", command = \"a\" }] }] # guards\nz = 1\n";
        becomes(Toml, line, &remove("Stop", 0, 0), "[hooks]\n# guards\nz = 1\n");
        // No layout keeps these without the group they are in.
        for noted in [
            "[hooks]\nStop = [{ hooks = [\n  # why\n  { type = \"command\", command = \"a\" }] }]\n",
            "[[hooks.Stop]]\nhooks = [\n  { type = \"command\", command = \"a\" },\n  # { type = \"command\", command = \"b\" },\n]\n",
        ] {
            assert_eq!(change(Toml, noted, &remove("Stop", 0, 0)).unwrap_err(), COMMENT, "{noted}");
        }
    }

    #[test]
    fn an_edit_that_would_lose_a_comment_is_refused() {
        // Tables into a list written inline, which has no line for a comment.
        let tables = |note: &str| {
            format!("[hooks]\nStop = [{{ hooks = [] }}]\n[[hooks.PreToolUse]]\n[[hooks.PreToolUse.hooks]]\n{note}type = \"command\"\ncommand = \"a\"\n")
        };
        let to_stop = edit(place("PreToolUse", 0, 0), "Stop", "", "a", "");
        assert!(change(Toml, &tables(""), &to_stop).is_ok());
        assert_eq!(change(Toml, &tables("# why\n"), &to_stop).unwrap_err(), COMMENT);
        assert_eq!(change(Toml, &tables("").replace("\"a\"\n", "\"a\" # mine\n"), &to_stop).unwrap_err(), COMMENT);
        let args = "hooks.Stop = [{ hooks = [{ type = \"command\", command = \"a\", x = [ # note\n1] }] }]\n[hooks.state]\n";
        let to_end = edit(place("Stop", 0, 0), "SessionEnd", "", "a", "");
        assert!(change(Toml, args, &to_end).is_err() || change(Toml, args, &to_end).unwrap().contains("# note"));
        // One on a line that goes stays by itself.
        let timeout = "[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"a\"\n  timeout = 5  # enough\n";
        becomes(Toml, timeout, &edit(place("Stop", 0, 0), "Stop", "", "a", ""), &timeout.replace("timeout = 5  ", ""));
    }

    #[test]
    fn comments_are_told_from_strings() {
        let text = "a = \"# no \\\" # no\" # one\nb = '# no \\' # two\nc = \"\"\"\n# no \"\"\"\"\" # three\nd = '''# no''' #four\r\n\"# no\" = '' # é\n#";
        assert!(read(Toml, text).is_some());
        let found: Vec<_> = comments(text).into_iter().map(|c| &text[c]).collect();
        assert_eq!(found, ["# one", "# two", "# three", "#four", "# é", "#"]);
    }

    #[test]
    fn a_byte_order_mark_stays_first() {
        let block = "[[hooks.Stop]]\n\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"a\"\n";
        let hook = add("Stop", "", "a", "");
        for (rest, with) in [("", block.to_owned()), ("a = 1\n", format!("a = 1\n\n{block}"))] {
            assert_eq!(change(Toml, &format!("\u{feff}{rest}"), &hook).unwrap(), format!("\u{feff}{with}"));
            assert_eq!(change(Toml, &format!("\u{feff}{with}"), &remove("Stop", 0, 0)).unwrap(), format!("\u{feff}{rest}"));
        }
        let first = format!("\u{feff}{block}\n[z]\n");
        assert_eq!(change(Toml, &first, &remove("Stop", 0, 0)).unwrap(), "\u{feff}[z]\n");
        let line = "\u{feff}hooks.Stop = [{ hooks = [{ type = \"command\", command = \"a\" }] }]\nz = 1\n";
        assert_eq!(change(Toml, line, &remove("Stop", 0, 0)).unwrap(), "\u{feff}z = 1\n");
    }

    #[test]
    fn the_windows_command_is_changed_in_the_place_of_the_other() {
        let hook = "[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"a\"\ncommandWindows = \"b\"\n";
        let to = edit(place("Stop", 0, 0), "Stop", "", "c", "");
        for (text, windows, after) in [
            (hook.to_owned(), true, hook.replace("\"b\"", "\"c\"")),
            (hook.to_owned(), false, hook.replace("\"a\"", "\"c\"")),
            (hook.replace("commandW", "command_w"), true, hook.replace("commandW", "command_w").replace("\"b\"", "\"c\"")),
            (hook.replace("commandWindows = \"b\"\n", ""), true, hook.replace("commandWindows = \"b\"\n", "").replace("\"a\"", "\"c\"")),
        ] {
            assert_eq!(super::change(&read(Toml, &text).unwrap(), &to, windows).unwrap(), after);
        }
    }

    #[test]
    fn line_endings_that_differ_within_a_file_stay_as_they_are() {
        let mixed = CONFIG.replace("[features]\n", "[features]\r\n").replace("tool = \"t\"\n", "tool = \"t\"\r\n");
        let made = change(Toml, &mixed, &remove("Stop", 0, 0)).unwrap();
        assert_eq!(made, mixed.replace("[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"a\"\n\n", ""));
    }

    #[test]
    fn text_of_a_hook_never_becomes_syntax() {
        for command in ["\", \"x\": \"", "' # \"", "a\\\"b'c", "[[hooks.Stop]]", "é ✓ \u{202e}", "]}\"'''"] {
            let hook = add("Stop", command, command, "");
            for (syntax, text) in [(Json, SETTINGS), (Toml, CONFIG), (Json, "{}"), (Toml, "")] {
                let made = change(syntax, text, &hook).unwrap();
                let doc = read(syntax, &made).unwrap();
                let group = doc.root.get("hooks").unwrap().get("Stop").unwrap().list().unwrap().last().unwrap();
                assert_eq!(group.get("matcher").unwrap().text(), Some(command));
                assert_eq!(group.get("hooks").unwrap().list().unwrap()[0].get("command").unwrap().text(), Some(command));
            }
        }
    }

    #[test]
    fn only_a_command_hook_is_edited() {
        for (syntax, text, at) in [(Json, SETTINGS, place("Stop", 0, 1)), (Toml, CONFIG, place("PreToolUse", 0, 1))] {
            assert!(change(syntax, text, &edit(at, "Stop", "", "x", "")).unwrap_err().contains("Only a command hook"));
        }
    }

    #[test]
    fn a_file_whose_hooks_are_something_else_is_left_alone() {
        for (syntax, text) in [
            (Json, r#"{"hooks":[]}"#),
            (Json, r#"{"hooks":{"Stop":{}}}"#),
            (Json, "[]"),
            (Toml, "hooks = 1\n"),
            (Toml, "[hooks]\nStop = 1\n"),
        ] {
            assert!(change(syntax, text, &add("Stop", "", "a", "")).is_err(), "{text}");
        }
    }
}
