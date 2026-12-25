//! An account's own hooks: the `hooks` of Claude Code's `settings.json`, and of
//! Codex's `config.toml` and the `hooks.json` beside it. Listed as the files
//! have them, and changed one at a time through the settings editor's checked
//! save. What Luna gives a session at launch is in none of these files, so
//! it is never listed.

use super::*;
use luna_window::account_hooks::{
    name_of, shortened, Change, Draft, Effect, Effects, Fate, FileHooks, Hook, HookFile, Outlook, Place, Review, MAX_EFFECTS, MAX_FIELDS,
    MAX_HOOKS, MAX_TEXT,
};
use std::collections::HashMap;
use text::{Node, Syntax};

pub(crate) mod own;
mod script;
mod text;

/// Bytes of hook text one listing carries.
const LISTING: usize = 512 * 1024;
/// Characters of a field's value shown beside its name.
const FIELD: usize = 200;
/// Bytes of matchers hashed for one listing or change.
const HASHED: usize = 8 * 1024 * 1024;

fn files(provider: Provider) -> &'static [HookFile] {
    match provider {
        Provider::Claude => &[HookFile::Settings],
        Provider::Codex => &[HookFile::Config, HookFile::Hooks],
    }
}

fn syntax(file: HookFile) -> Syntax {
    match file {
        HookFile::Settings | HookFile::Hooks => Syntax::Json,
        HookFile::Config => Syntax::Toml,
    }
}

/// The CLI whose settings have the file's syntax, for what goes by that alone.
fn alike(file: HookFile) -> Provider {
    match syntax(file) {
        Syntax::Json => Provider::Claude,
        Syntax::Toml => Provider::Codex,
    }
}

fn open(root: &Path, provider: Provider, name: &str, account_id: &str, file: HookFile) -> Result<Target, String> {
    Ok(Target::open(root, provider, name, account_id)?.beside(file.name()))
}

pub(crate) fn account_hooks(provider: Provider, name: String, account_id: String) -> Result<Vec<FileHooks>, String> {
    let mut files = list(&crate::accounts::accounts_root()?, provider, &name, &account_id, &settings_sync_state())?;
    crate::library::mark_entries(provider, &name, &mut files);
    Ok(files)
}

fn list(root: &Path, provider: Provider, name: &str, account_id: &str, sync: &SyncState) -> Result<Vec<FileHooks>, String> {
    let mut listed = Vec::new();
    let mut left = Room { hooks: MAX_HOOKS, bytes: LISTING, hashed: HASHED };
    let mut scripts = Vec::new();
    // Codex keeps its approvals of both files' hooks in config.toml, and the
    // setting that turns them off.
    let (mut approved, mut off) = (None, false);
    for &file in files(provider) {
        let target = open(root, provider, name, account_id, file)?;
        let snapshot = match target.read() {
            Ok(None) if file == HookFile::Hooks => continue,
            Ok(snapshot) => Ok(snapshot.map(|s| (s.bytes, s.revision))),
            Err(e) => Err(e),
        };
        let mut out = FileHooks {
            file,
            revision: None,
            hooks: Vec::new(),
            error: None,
            stops_cli: false,
            cut: false,
            not_loaded: None,
            off: false,
            will_overwrite_on_sync: false,
        };
        let read = snapshot.and_then(|snapshot| {
            // Sync copies the one settings file; hooks.json stays the account's own.
            if file != HookFile::Hooks {
                out.will_overwrite_on_sync = sync_child(root, provider, name, sync, snapshot.as_ref().map(|s| s.0.as_slice()));
            }
            let (bytes, revision) = snapshot.map_or_else(|| (Vec::new(), None), |(bytes, revision)| (bytes, Some(revision)));
            out.revision = revision;
            let text = if out.revision.is_none() { empty(file).into() } else { utf8(file, bytes)? };
            // Codex exits on a config.toml that is not TOML, chat and helper alike.
            let doc = parsed(file, &text).inspect_err(|_| {
                out.stops_cli = file == HookFile::Config && count(file, &text).is_ok() && parse_config(alike(file), &text).is_err();
            })?;
            if file == HookFile::Config {
                approved = Some(Approved::read(&doc));
            }
            out.off = turned_off(file, &doc);
            off |= out.off;
            let json = codex_json(file, &text);
            if file != HookFile::Settings {
                let text = (file == HookFile::Hooks).then_some(text.as_str());
                out.not_loaded = crate::codex::project_hooks::not_loaded(text, &json).map(|why| clip(&why, FIELD));
            }
            // Codex has no say on a hook that it does not load.
            let judge = approved.as_ref().filter(|_| !off && out.not_loaded.is_none()).map(|a| (a, keyed_paths(&target)));
            read_file(file, &doc, &json, judge.as_ref(), &mut left)
        });
        match read {
            Ok((hooks, cut)) => {
                out.cut = cut;
                for (hook, named) in hooks {
                    out.hooks.push(hook);
                    scripts.push(named);
                }
            }
            Err(e) => out.error = Some(clip(&e, MAX_TEXT)),
        }
        listed.push(out);
    }
    let gone = script::missing(scripts.iter().flatten().cloned().collect());
    for (hook, named) in listed.iter_mut().flat_map(|f| &mut f.hooks).zip(scripts) {
        hook.missing = named.into_iter().find(|s| gone.contains(s)).map(|s| clip(&s, MAX_TEXT));
    }
    Ok(listed)
}

/// Whether the file has the setting that turns off all of the CLI's hooks.
fn turned_off(file: HookFile, doc: &text::Doc<'_>) -> bool {
    let is = |node: Option<&Node>, value: &str| node.is_some_and(|n| doc.source(n) == value);
    match file {
        HookFile::Settings => is(doc.root.get("disableAllHooks"), "true"),
        HookFile::Config => {
            // `codex_hooks` is the older name of the same feature.
            let feature = |key: &str| doc.root.get("features").and_then(|f| f.get(key));
            is(feature("hooks").or_else(|| feature("codex_hooks")), "false")
        }
        HookFile::Hooks => false,
    }
}

/// The hooks of a Codex file as JSON, which its approvals are hashes of.
fn codex_json(file: HookFile, text: &str) -> Value {
    match file {
        HookFile::Settings => Value::Null,
        HookFile::Hooks => serde_json::from_str::<Value>(text).map(|mut v| v["hooks"].take()).unwrap_or_default(),
        HookFile::Config => crate::codex::project_hooks::toml_hooks(text),
    }
}

/// Whether Codex takes a Windows command in the place of `command`: only where
/// the account is on Windows, which is where this runs.
fn on_windows(file: HookFile) -> bool {
    cfg!(windows) && file != HookFile::Settings
}

fn empty(file: HookFile) -> &'static str {
    match syntax(file) {
        Syntax::Json => "{}\n",
        Syntax::Toml => "",
    }
}

fn utf8(file: HookFile, bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8 text.", file.name()))
}

/// Refuses a file before it is parsed.
fn count(file: HookFile, text: &str) -> Result<(), String> {
    if crowded(alike(file), text) {
        return Err(format!("{} has more in it than Luna reads here. Edit the file itself.", file.name()));
    }
    Ok(())
}

fn parsed(file: HookFile, text: &str) -> Result<text::Doc<'_>, String> {
    count(file, text)?;
    text::read(syntax(file), text).ok_or_else(|| {
        let why = match parse_config(alike(file), text) {
            Err(e) => format!("does not parse (line {}, column {})", e.line, e.column),
            Ok(_) => "cannot be read".into(),
        };
        format!("{} {why}. Correct the file itself first.", file.name())
    })
}

/// What a listing may still take.
struct Room {
    hooks: usize,
    bytes: usize,
    /// Bytes of matchers to hash, one group's again for each of its hooks.
    hashed: usize,
}

impl Room {
    /// Adds the hook that `make` builds, unless the listing is full.
    fn add(&mut self, out: &mut Vec<Row>, make: impl FnOnce(&mut Self) -> Row) -> bool {
        if self.hooks == 0 {
            return false;
        }
        let row = make(self);
        let hook = &row.0;
        let texts = [&hook.at.event, &hook.kind, &hook.runs].into_iter().chain([&hook.matcher, &hook.timeout].into_iter().flatten());
        let size = 128 + texts.chain(&hook.fields).map(String::len).sum::<usize>();
        if size > self.bytes {
            return false;
        }
        self.hooks -= 1;
        self.bytes -= size;
        out.push(row);
        true
    }
}

/// A hook with the paths its command cannot work without.
type Row = (Hook, Vec<String>);

/// The hooks of a file, and whether there are more than fit.
fn read_file(
    file: HookFile,
    doc: &text::Doc<'_>,
    json: &Value,
    judge: Option<&(&Approved, Vec<String>)>,
    left: &mut Room,
) -> Result<(Vec<Row>, bool), String> {
    let mut out = Vec::new();
    let Some(hooks) = doc.root.get("hooks") else { return Ok((out, false)) };
    if !hooks.is_table() {
        return Err(format!("`hooks` in {} is not a table of events. Edit the file itself.", file.name()));
    }
    let windows = on_windows(file);
    // Of an event JSON repeats, both CLIs take the last.
    let last: HashMap<_, _> = hooks.members().iter().enumerate().map(|(i, event)| (event.key.as_str(), i)).collect();
    for (i, event) in hooks.members().iter().enumerate() {
        if last[event.key.as_str()] != i || (file == HookFile::Config && event.key == "state") {
            continue;
        }
        let odd = |group: usize, handler: usize, node: &Node| {
            let at = Place { event: clip(&event.key, MAX_TEXT), group, handler };
            let others = Some(text::digest_of(doc, node));
            // Codex runs one that is a list, which Luna does not read.
            let review = judge.filter(|_| node.list().is_some()).and_then(|(approved, paths)| approved.review_unread(paths, &at));
            (Hook { runs: clip(&doc.source(node), FIELD), others, removable: false, review, ..blank(at) }, Vec::new())
        };
        let Some(groups) = event.value.list() else {
            if !left.add(&mut out, |_| odd(0, 0, &event.value)) {
                return Ok((out, true));
            }
            continue;
        };
        for (g, group) in groups.iter().enumerate() {
            let Some(handlers) = group.get("hooks").and_then(Node::list) else {
                if !left.add(&mut out, |_| odd(g, 0, group)) {
                    return Ok((out, true));
                }
                continue;
            };
            let mut shared = None;
            for (h, handler) in handlers.iter().enumerate() {
                let added = left.add(&mut out, |left| {
                    if !handler.is_table() {
                        return odd(g, h, handler);
                    }
                    let shared = shared.get_or_insert_with(|| Shared::of(doc, group));
                    let mut hook = hook(doc, Place { event: event.key.clone(), group: g, handler: h }, shared, handler, windows);
                    if let Some((approved, paths)) = judge {
                        hook.review = approved.review(paths, &hook.at, &json[&event.key][g], &mut left.hashed);
                    }
                    let command = handler.get("type").and_then(Node::text) == Some("command");
                    (hook, if command { named(doc, file, handler) } else { Vec::new() })
                });
                if !added {
                    return Ok((out, true));
                }
            }
        }
    }
    Ok((out, false))
}

fn blank(at: Place) -> Hook {
    Hook {
        at,
        matcher: None,
        kind: String::new(),
        runs: String::new(),
        runs_key: None,
        timeout: None,
        fields: Vec::new(),
        others: None,
        editable: false,
        removable: true,
        missing: None,
        review: None,
        library: None,
    }
}

fn spelled(doc: &text::Doc<'_>, node: &Node) -> String {
    node.text().map_or_else(|| doc.source(node), str::to_owned)
}

/// A value for a person to read: a list by its items, in quotes where one
/// could be taken for several, however its lines are laid out in the file.
fn value(doc: &text::Doc<'_>, node: &Node) -> String {
    let short = |node: &Node| match node.list() {
        Some([]) => Some("[]"),
        Some(_) => Some("[…]"),
        None => node.is_table().then_some("{…}"),
    };
    let Some(items) = node.list().filter(|items| !items.is_empty()) else {
        return short(node).map_or_else(|| spelled(doc, node), str::to_owned);
    };
    let item = |node: &Node| match (short(node), spelled(doc, node)) {
        (Some(short), _) => short.to_owned(),
        (None, text) if text.is_empty() || text.contains(|c: char| c.is_whitespace() || c == '"') => format!("\"{text}\""),
        (None, text) => text,
    };
    // More than fit are cut with the text.
    items.iter().take(FIELD).map(item).collect::<Vec<_>>().join(" ")
}

/// The members of a hook or its group that the list has no name for.
fn others<'n>(doc: &text::Doc<'_>, node: &'n Node, named: impl Fn(&str) -> bool + 'n) -> Vec<String> {
    let field = |m: &text::Member| clip(&format!("{} {}", clip(&m.key, FIELD), clip(&value(doc, &m.value), FIELD)), FIELD * 2);
    node.members().iter().filter(|m| !named(&m.key)).take(MAX_FIELDS + 1).map(field).collect()
}

/// The members of a hook or its group that a listing does not say whole: those
/// not `named`, and one that is cut or of another type than it is shown as.
fn unsaid<'n>(node: &'n Node, named: impl Fn(&str) -> bool + 'n) -> impl Iterator<Item = &'n text::Member> {
    node.members().iter().filter(move |m| {
        let max = if matches!(m.key.as_str(), "type" | "timeout") { FIELD } else { MAX_TEXT };
        let whole = match m.value.text() {
            Some(text) => m.key != "timeout" && text.char_indices().nth(max).is_none(),
            None => m.key == "timeout" && !m.value.is_table() && m.value.list().is_none(),
        };
        !named(&m.key) || !whole
    })
}

/// What the hooks of a group have of it, made once for all of them.
struct Shared {
    matcher: Option<String>,
    fits: bool,
    fields: Vec<String>,
    /// A digest of what the listing does not say whole, if anything.
    others: Option<String>,
}

impl Shared {
    fn of(doc: &text::Doc<'_>, group: &Node) -> Self {
        let matcher = group.get("matcher");
        Self {
            matcher: matcher.map(|m| clip(&spelled(doc, m), MAX_TEXT)),
            fits: matcher.is_none_or(|m| m.text().is_some_and(|m| fits(m).is_ok())),
            fields: others(doc, group, |key| matches!(key, "matcher" | "hooks")),
            others: {
                let rest = || unsaid(group, |key| key == "matcher").filter(|m| m.key != "hooks");
                rest().next().is_some().then(|| text::digest(doc, rest()))
            },
        }
    }
}

fn hook(doc: &text::Doc<'_>, at: Place, shared: &Shared, handler: &Node, windows: bool) -> Hook {
    let get = |key: &str| handler.get(key).and_then(Node::text);
    let kind = handler.get("type").map(|kind| spelled(doc, kind)).unwrap_or_default();
    let key = text::run_key(handler, windows);
    let (runs, used): (_, &[&str]) = match (get(key), get("url"), get("server"), get("tool"), get("prompt")) {
        (Some(command), ..) => (clip(command, MAX_TEXT), &[key]),
        (_, Some(url), ..) => (clip(url, MAX_TEXT), &["url"]),
        (_, _, Some(server), Some(tool), _) => (clip(&format!("{server}/{tool}"), MAX_TEXT), &["server", "tool"]),
        (.., Some(prompt)) => (clip(prompt, MAX_TEXT), &["prompt"]),
        _ => (String::new(), &[]),
    };
    let mut fields = others(doc, handler, |key| matches!(key, "type" | "timeout") || used.contains(&key));
    fields.extend_from_slice(&shared.fields);
    if fields.len() > MAX_FIELDS {
        fields.truncate(MAX_FIELDS - 1);
        fields.push("…".into());
    }
    // A server and its tool are shown as one text, which two could share.
    let rest = || unsaid(handler, |key| matches!(key, "type" | "timeout") || used == [key]);
    let mut digests = rest().next().is_some().then(|| text::digest(doc, rest()));
    if let Some(shared) = &shared.others {
        digests = Some(format!("{}+{shared}", digests.unwrap_or_default()));
    }
    let timeout = handler.get("timeout");
    let editable = kind == "command"
        && get("command").is_some()
        && get(key).is_some_and(|c| !c.trim().is_empty() && fits(c).is_ok())
        && shared.fits
        && timeout.is_none_or(|t| t.text().is_none() && doc.source(t).starts_with(|c: char| c.is_ascii_digit()))
        && fits(&at.event).is_ok();
    Hook {
        matcher: shared.matcher.clone(),
        kind: clip(&kind, FIELD),
        runs,
        runs_key: (key != "command").then(|| key.into()),
        timeout: timeout.map(|t| clip(&spelled(doc, t), FIELD)),
        fields,
        others: digests,
        editable,
        ..blank(at)
    }
}

fn named(doc: &text::Doc<'_>, file: HookFile, handler: &Node) -> Vec<String> {
    let command = handler.get(text::run_key(handler, on_windows(file)));
    let Some(command) = command.and_then(Node::text) else { return Vec::new() };
    let args = handler.get("args").filter(|_| file == HookFile::Settings);
    match args {
        None => script::named(command, None),
        Some(args) if doc.source(args) == "null" => script::named(command, None),
        Some(args) => {
            let args: Option<Vec<_>> = args.list().and_then(|l| l.iter().map(Node::text).collect());
            args.map_or_else(Vec::new, |args| script::named(command, Some(&args)))
        }
    }
}

/// `text` cut to `max` characters, with a mark where it was longer.
fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into(),
    }
}

/// How a hook's file is spelled in Codex's keys: as CODEX_HOME has it, or resolved.
fn keyed_paths(target: &Target) -> Vec<String> {
    let key = |path: &Path| crate::paths::path_key_loose(path.to_str().unwrap_or_default().trim_start_matches(r"\\?\"));
    [Some(key(&target.path)), target.path.canonicalize().ok().map(|p| key(&p))].into_iter().flatten().collect()
}

/// What Codex keeps of the hook at one place.
#[derive(Clone, Default)]
struct State {
    off: bool,
    trusted: Option<String>,
}

/// Codex's approvals: by the event and place of the hook each is for, those of
/// every file.
struct Approved(HashMap<String, Vec<(String, State)>>);

impl Approved {
    fn read(doc: &text::Doc<'_>) -> Self {
        let mut states: HashMap<_, Vec<_>> = HashMap::new();
        for m in doc.root.get("hooks").and_then(|h| h.get("state")).map(Node::members).unwrap_or_default() {
            let key = m.key.trim();
            // `<file>:<event label>:<group>:<handler>`
            let Some((at, _)) = key.rmatch_indices(':').nth(2) else { continue };
            let enabled = m.value.get("enabled").map(|e| doc.source(e));
            let hash = m.value.get("trusted_hash");
            // Codex passes over an entry whose values are of another type.
            if enabled.as_ref().is_some_and(|e| !matches!(e.as_str(), "true" | "false")) || hash.is_some_and(|h| h.text().is_none()) {
                continue;
            }
            let state = State { off: enabled.as_deref() == Some("false"), trusted: hash.and_then(Node::text).map(str::to_owned) };
            states.entry(key[at..].to_owned()).or_default().push((key[..at].to_owned(), state));
        }
        Self(states)
    }

    fn state(&self, paths: &[String], label: &str, group: usize, handler: usize) -> State {
        let Some(states) = self.0.get(&format!(":{label}:{group}:{handler}")) else { return State::default() };
        let of_file = |file: &str| paths.contains(&crate::paths::path_key_loose(file.trim_start_matches(r"\\?\")));
        states.iter().rev().find(|(file, _)| of_file(file)).map(|(_, state)| state.clone()).unwrap_or_default()
    }

    fn review_unread(&self, paths: &[String], at: &Place) -> Option<Review> {
        let label = crate::codex::project_hooks::event_label(&at.event)?;
        Some(if self.state(paths, label, at.group, at.handler).off { Review::Off } else { Review::Needed })
    }

    fn review(&self, paths: &[String], at: &Place, group: &Value, left: &mut usize) -> Option<Review> {
        let label = crate::codex::project_hooks::event_label(&at.event)?;
        let state = self.state(paths, label, at.group, at.handler);
        let hash = identity(&at.event, group, at.handler, left)?;
        match state.off {
            true => Some(Review::Off),
            // Luna's own grants leave such a hook to the person too.
            false if crate::codex::project_hooks::is_unsure(group, at.handler) => Some(Review::Needed),
            false => (state.trusted != Some(hash?)).then_some(Review::Needed),
        }
    }
}

/// `trust_identity` of one of a group's hooks. With nothing `left` to hash its
/// matcher with, it says only whether Codex would run the hook.
fn identity(event: &str, group: &Value, handler: usize, left: &mut usize) -> Option<Option<String>> {
    let (matcher, handler) = (group["matcher"].as_str(), &group["hooks"][handler]);
    let long = matcher.map_or(0, str::len);
    if long > *left {
        return crate::codex::project_hooks::trust_identity(event, None, handler).map(|_| None);
    }
    *left -= long;
    crate::codex::project_hooks::trust_identity(event, matcher, handler)
}

/// One of an event's hooks, in the file's order.
struct Stood<'n> {
    group: usize,
    handler: usize,
    node: &'n Node,
}

fn stood<'n>(doc: &'n text::Doc<'_>, event: &str) -> Vec<Stood<'n>> {
    let groups = doc.root.get("hooks").and_then(|h| h.get(event)).and_then(Node::list).unwrap_or_default();
    let of_group = |(group, node): (usize, &'n Node)| {
        let handlers = node.get("hooks").and_then(Node::list).unwrap_or_default();
        handlers.iter().enumerate().map(move |(handler, node)| Stood { group, handler, node })
    };
    groups.iter().enumerate().flat_map(of_group).collect()
}

/// What `change` does in Codex to the hooks whose places it moves, and to its
/// own hook what a person would not expect: those that stop or start being off
/// first. `json` has the file's hooks before and after.
fn effects(
    file: HookFile,
    (before, after): (&text::Doc<'_>, &text::Doc<'_>),
    json: (&Value, &Value),
    change: &Change,
    (approved, paths): (&Approved, &[String]),
) -> Result<Effects, String> {
    let (gone, lands, stays) = match change {
        Change::Add { hook } => (None, Some(hook.event.as_str()), None),
        Change::Remove { at } => (Some(at), None, None),
        Change::Edit { at, hook } if text::moves(before, at, hook)? => (Some(at), Some(hook.event.as_str()), None),
        Change::Edit { at, .. } => (None, None, Some(at)),
    };
    let mut left = HASHED;
    let mut found = Vec::new();
    let mut add = |event: &str, hook: &Stood<'_>, own: bool, fate: Fate| {
        // One more than may be told is enough to refuse the change.
        if found.len() > MAX_EFFECTS {
            return;
        }
        let get = |key: &str| hook.node.get(key).and_then(Node::text);
        let runs = match (get(text::run_key(hook.node, on_windows(file))), get("server"), get("tool")) {
            (Some(command), ..) => shortened(command, &name_of("command", command), FIELD),
            (_, Some(server), Some(tool)) => clip(&format!("{server}/{tool}"), FIELD),
            _ => String::new(),
        };
        found.push(Effect { event: clip(event, FIELD), runs, own, fate });
    };
    let mut was = State::default();
    let mut landed = None;
    if let Some(at) = stays {
        let stood = stood(after, &at.event).into_iter().find(|s| (s.group, s.handler) == (at.group, at.handler)).ok_or(text::MOVED)?;
        was = crate::codex::project_hooks::event_label(&at.event)
            .map(|label| approved.state(paths, label, at.group, at.handler))
            .unwrap_or_default();
        landed = Some((at.event.as_str(), stood));
    }
    for event in gone.map(|at| at.event.as_str()).into_iter().chain(lands.filter(|event| gone.is_none_or(|at| at.event != **event))) {
        let (mut old, mut new) = (stood(before, event), stood(after, event));
        let label = crate::codex::project_hooks::event_label(event);
        if let Some(at) = gone.filter(|at| at.event == event) {
            let index = old.iter().position(|s| (s.group, s.handler) == (at.group, at.handler)).ok_or(text::MOVED)?;
            old.remove(index);
            was = label.map(|label| approved.state(paths, label, at.group, at.handler)).unwrap_or_default();
        }
        if lands == Some(event) {
            landed = new.pop().map(|stood| (event, stood));
        }
        if old.len() != new.len() {
            return Err(text::LAYOUT.into());
        }
        let Some(label) = label else { continue };
        for (old, new) in old.iter().zip(&new) {
            if (old.group, old.handler) == (new.group, new.handler) {
                continue;
            }
            let (was, now) = (approved.state(paths, label, old.group, old.handler), approved.state(paths, label, new.group, new.handler));
            if (was.off, &was.trusted) == (now.off, &now.trusted) {
                continue;
            }
            let Some(hash) = identity(event, &json.0[event][old.group], old.handler, &mut left) else { continue };
            // Of a hash Luna cannot work out, the one it was approved by.
            let hash = hash.or_else(|| was.trusted.clone());
            let trusted = |state: &State| hash.is_some() && state.trusted == hash;
            let fate = match (was.off, now.off) {
                (false, true) => Fate::Off,
                (true, false) if trusted(&now) => Fate::On,
                (true, false) => Fate::OnNeedsReview,
                (false, false) if trusted(&was) && !trusted(&now) => Fate::NeedsReview,
                (false, false) if trusted(&now) && !trusted(&was) => Fate::Approved,
                _ => continue,
            };
            add(event, new, false, fate);
        }
    }
    // Of the hook itself the form says that it needs a review, but not this.
    if let Some((event, at)) = landed {
        let label = crate::codex::project_hooks::event_label(event);
        let now = label.map(|label| approved.state(paths, label, at.group, at.handler)).unwrap_or_default();
        // Its matcher is no longer than the form takes, whatever the others left.
        let hash = identity(event, &json.1[event][at.group], at.handler, &mut { HASHED }).flatten();
        let trusted = hash.is_some() && now.trusted == hash;
        match (was.off, now.off) {
            (false, true) => add(event, &at, true, Fate::Off),
            (true, false) => add(event, &at, true, if trusted { Fate::On } else { Fate::OnNeedsReview }),
            (false, false) if trusted => add(event, &at, true, Fate::Approved),
            _ => {}
        }
    }
    if found.len() > MAX_EFFECTS {
        return Err(format!("This changes what Codex does with more than {MAX_EFFECTS} hooks. Edit the file itself."));
    }
    found.sort_by_key(|effect| match effect.fate {
        Fate::Off | Fate::On | Fate::OnNeedsReview => 0,
        Fate::NeedsReview => 1,
        Fate::Approved => 2,
    });
    Ok(Effects { hooks: found })
}

fn fits(text: &str) -> Result<(), String> {
    if text.chars().count() > MAX_TEXT {
        return Err(format!("A hook's text here is at most {MAX_TEXT} characters. Edit the file itself."));
    }
    if text.contains(char::is_control) {
        return Err("A hook's text here is one line without control characters. Edit the file itself.".into());
    }
    Ok(())
}

fn check(file: HookFile, hook: &Draft, before: Option<&Place>, doc: &text::Doc<'_>) -> Result<(), String> {
    [&hook.matcher, &hook.command].into_iter().try_for_each(|s| fits(s))?;
    if hook.command.trim().is_empty() {
        return Err("Enter the command to run.".into());
    }
    if !file.events().contains(&hook.event.as_str()) && before.is_none_or(|at| at.event != hook.event) {
        return Err("Choose one of the events.".into());
    }
    let whole = hook.timeout.parse::<u32>().is_ok_and(|n| n > 0) && hook.timeout.bytes().all(|b| b.is_ascii_digit());
    if hook.timeout.is_empty() || (whole && !hook.timeout.starts_with('0')) {
        return Ok(());
    }
    // One the file already has stays, whatever its spelling.
    let kept = before.is_some_and(|at| {
        let group = doc.root.get("hooks").and_then(|h| h.get(&at.event)).and_then(Node::list).and_then(|g| g.get(at.group));
        let handler = group.and_then(|g| g.get("hooks")).and_then(Node::list).and_then(|h| h.get(at.handler));
        handler.and_then(|h| h.get("timeout")).is_some_and(|t| t.text().is_none() && doc.source(t) == hook.timeout)
    });
    if kept {
        Ok(())
    } else {
        Err("Enter the timeout in whole seconds, or leave it empty.".into())
    }
}

/// What a change would do to other hooks, without making it.
pub(crate) fn account_hook_effects(
    provider: Provider,
    name: String,
    account_id: String,
    file: HookFile,
    revision: Option<String>,
    change: Change,
) -> Result<Outlook, String> {
    of_cli(provider, file)?;
    let root = crate::accounts::accounts_root()?;
    let target = open(&root, provider, &name, &account_id, file)?;
    let approved = approvals(&root, provider, &name, &account_id)?;
    Ok(match prepare(&target, file, revision.as_deref(), &change, approved.as_ref())? {
        Prepared::Conflict(revision) => Outlook::Conflict { revision },
        Prepared::Ready { effects, .. } => Outlook::Effects { effects },
    })
}

/// `effects` are those the person was told of. With others the change is not
/// made, as with another revision.
pub(crate) fn change_account_hook(
    provider: Provider,
    name: String,
    account_id: String,
    file: HookFile,
    revision: Option<String>,
    change: Change,
    effects: Effects,
) -> Result<ConfigWrite, String> {
    of_cli(provider, file)?;
    // Idle, as Edit settings: Claude Code takes hooks up while it runs.
    with_config_writer(provider, &name, &account_id, true, |target, root| {
        let target = target.beside(file.name());
        let approved = approvals(root, provider, &name, &account_id)?;
        write(&target, file, revision.as_deref(), &change, approved.as_ref(), &effects, |text| {
            file != HookFile::Hooks && sync_child(root, provider, &name, &settings_sync_state(), Some(text.as_bytes()))
        })
    })
}

fn of_cli(provider: Provider, file: HookFile) -> Result<(), String> {
    if files(provider).contains(&file) {
        Ok(())
    } else {
        Err(format!("{} is not a hooks file of this account's CLI", file.name()))
    }
}

/// None for Claude Code, and where config.toml cannot be read: nothing is said
/// of approvals then.
fn approvals(root: &Path, provider: Provider, name: &str, account_id: &str) -> Result<Option<Approved>, String> {
    if provider != Provider::Codex {
        return Ok(None);
    }
    let bytes = open(root, provider, name, account_id, HookFile::Config)?.read().ok().flatten().map(|s| s.bytes);
    let text = bytes.and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default();
    Ok(parsed(HookFile::Config, &text).ok().map(|doc| Approved::read(&doc)))
}

enum Prepared {
    Conflict(Option<String>),
    Ready { text: String, effects: Effects },
}

/// The file's text with the change made, for the revision the person saw.
fn prepare(
    target: &Target,
    file: HookFile,
    revision: Option<&str>,
    change: &Change,
    approved: Option<&Approved>,
) -> Result<Prepared, String> {
    // Windows keeps the file open in a snapshot, which a save would trip over.
    let read = target.read()?.map(|s| (s.bytes, s.revision));
    let seen = read.as_ref().map(|(_, revision)| revision.as_str());
    if seen != revision {
        return Ok(Prepared::Conflict(seen.map(str::to_owned)));
    }
    let text = read.map_or_else(|| Ok(empty(file).into()), |(bytes, _)| utf8(file, bytes))?;
    let doc = parsed(file, &text)?;
    match change {
        Change::Add { hook } => check(file, hook, None, &doc)?,
        Change::Edit { at, hook } => check(file, hook, Some(at), &doc)?,
        Change::Remove { .. } => {}
    }
    let changed = text::change(&doc, change, on_windows(file))?;
    limit(changed.len())?;
    // What is saved here can be listed here.
    count(file, &changed)?;
    let effects = match approved {
        Some(approved) => {
            let after = parsed(file, &changed)?;
            let json = (codex_json(file, &text), codex_json(file, &changed));
            effects(file, (&doc, &after), (&json.0, &json.1), change, (approved, &keyed_paths(target)))?
        }
        None => Effects::default(),
    };
    Ok(Prepared::Ready { text: changed, effects })
}

fn write(
    target: &Target,
    file: HookFile,
    revision: Option<&str>,
    change: &Change,
    approved: Option<&Approved>,
    told: &Effects,
    overwritten: impl FnOnce(&str) -> bool,
) -> Result<ConfigWrite, String> {
    match prepare(target, file, revision, change, approved)? {
        Prepared::Conflict(revision) => Ok(ConfigWrite::Conflict { revision }),
        Prepared::Ready { effects, .. } if effects != *told => Ok(ConfigWrite::Conflict { revision: revision.map(str::to_owned) }),
        Prepared::Ready { text, .. } => target.save(&text, revision, overwritten(&text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Account {
        root: PathBuf,
        path: PathBuf,
        id: String,
        provider: Provider,
    }

    impl Account {
        fn new(tag: &str, provider: Provider) -> Self {
            let root = dir(tag);
            let path = root.join(provider.accounts_dir()).join("work");
            fs::create_dir_all(&path).unwrap();
            let id = crate::accounts::held_local_account(&root, &path).unwrap().id().unwrap();
            Self { root, path, id, provider }
        }

        fn list(&self) -> Vec<FileHooks> {
            self.synced(None)
        }

        fn synced(&self, parent: Option<&str>) -> Vec<FileHooks> {
            let parent = parent.map(str::to_owned);
            let state = SyncState { claude: parent.clone(), codex: parent, on_start: false };
            list(&self.root, self.provider, "work", &self.id, &state).unwrap()
        }

        fn prepare(&self, file: HookFile, revision: Option<&str>, change: &Change) -> Result<Prepared, String> {
            let approved = approvals(&self.root, self.provider, "work", &self.id).unwrap();
            prepare(&open(&self.root, self.provider, "work", &self.id, file).unwrap(), file, revision, change, approved.as_ref())
        }

        fn write(&self, file: HookFile, revision: Option<&str>, change: &Change) -> Result<ConfigWrite, String> {
            let effects = match self.prepare(file, revision, change)? {
                Prepared::Ready { effects, .. } => effects,
                Prepared::Conflict(_) => Effects::default(),
            };
            self.write_told(file, revision, change, &effects)
        }

        fn write_told(&self, file: HookFile, revision: Option<&str>, change: &Change, told: &Effects) -> Result<ConfigWrite, String> {
            let approved = approvals(&self.root, self.provider, "work", &self.id).unwrap();
            let target = open(&self.root, self.provider, "work", &self.id, file).unwrap();
            write(&target, file, revision, change, approved.as_ref(), told, |_| false)
        }

        fn text(&self, file: HookFile) -> String {
            fs::read_to_string(self.path.join(file.name())).unwrap()
        }
    }

    impl Drop for Account {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn draft(event: &str, matcher: &str, command: &str, timeout: &str) -> Draft {
        Draft { event: event.into(), matcher: matcher.into(), command: command.into(), timeout: timeout.into() }
    }

    fn at(event: &str) -> Place {
        Place { event: event.into(), group: 0, handler: 0 }
    }

    const CLAUDE: &str = r#"{
  "model": "opus",
  "hooks": {
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [
        { "type": "command", "command": "a", "args": ["x", "y"], "timeout": 30, "async": true },
        { "type": "http", "url": "https://h/", "headers": { "X": "y" } },
        { "type": "sonar", "ping": 3 }
      ] }
    ],
    "SomedayEvent": [{ "since": "3.0", "hooks": [{ "type": "prompt", "prompt": "Is it\nfine?" }] }],
    "Stop": "soon",
    "Setup": [{ "hooks": ["odd"] }, { "matcher": "x" }, { "hooks": [{ "type": "command", "command": "b", "timeout": "5" }] }]
  }
}
"#;

    #[test]
    fn every_hook_of_claudes_settings_is_listed_under_the_files_own_names() {
        let account = Account::new("hooks-claude", Provider::Claude);
        assert_eq!(account.list().len(), 1);
        assert_eq!((account.list()[0].revision.clone(), account.list()[0].hooks.len()), (None, 0));
        fs::write(account.path.join("settings.json"), CLAUDE).unwrap();
        let listed = account.list();
        let rows: Vec<_> = listed[0]
            .hooks
            .iter()
            .map(|h| (h.at.event.as_str(), h.at.group, h.at.handler, h.kind.as_str(), h.runs.as_str(), h.editable, h.removable))
            .collect();
        assert_eq!(
            rows,
            [
                ("PreToolUse", 0, 0, "command", "a", true, true),
                ("PreToolUse", 0, 1, "http", "https://h/", false, true),
                ("PreToolUse", 0, 2, "sonar", "", false, true),
                ("SomedayEvent", 0, 0, "prompt", "Is it\nfine?", false, true),
                ("Stop", 0, 0, "", "\"soon\"", false, false),
                ("Setup", 0, 0, "", "\"odd\"", false, false),
                ("Setup", 1, 0, "", "{ \"matcher\": \"x\" }", false, false),
                ("Setup", 2, 0, "command", "b", false, true),
            ]
        );
        let first = &listed[0].hooks[0];
        assert_eq!((first.matcher.as_deref(), first.timeout.as_deref()), (Some("Bash"), Some("30")));
        assert_eq!(first.fields, ["args x y", "async true"]);
        assert_eq!(listed[0].hooks[1].fields, ["headers {…}"]);
        assert_eq!(listed[0].hooks[2].fields, ["ping 3"]);
        assert_eq!(listed[0].hooks[3].fields, ["since 3.0"]);
        assert!(listed[0].hooks.iter().all(|h| h.review.is_none() && h.missing.is_none()));
        assert!(luna_window::account_hooks::valid_listing(&serde_json::to_value(&listed).unwrap()));
    }

    /// A list is laid out over lines as often as not, and Claude Code's `args`
    /// are paths: neither line ends nor JSON's escapes are of the value.
    #[test]
    fn a_list_is_told_by_its_values() {
        let account = Account::new("hooks-list", Provider::Claude);
        let args =
            "[\r\n        \"-File\",\r\n        \"E:\\\\My hooks\\\\format.ps1\",\r\n        \"\", 3, [\"a\"], { \"b\": 1 }\r\n      ]";
        let text = format!(r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"pwsh","args":{args},"none":[]}}]}}]}}}}"#);
        fs::write(account.path.join("settings.json"), text).unwrap();
        assert_eq!(account.list()[0].hooks[0].fields, [r#"args -File "E:\My hooks\format.ps1" "" 3 […] {…}"#, "none []"]);
        let account = Account::new("hooks-list-toml", Provider::Codex);
        let hook = "[[hooks.Stop]]\nhooks = [{ type = \"command\", command = \"a\", env = [\n  'A', # why\n  \"B\",\n] }]\n";
        fs::write(account.path.join("config.toml"), hook).unwrap();
        assert_eq!(account.list()[0].hooks[0].fields, ["env A B"]);
    }

    #[test]
    fn a_change_follows_the_revision_the_person_saw() {
        for (provider, file, text) in [
            (Provider::Claude, HookFile::Settings, CLAUDE),
            (Provider::Codex, HookFile::Config, "# mine\nmodel = \"gpt\"\n"),
            (Provider::Codex, HookFile::Hooks, "{\"description\": \"d\", \"hooks\": {}}"),
        ] {
            let account = Account::new("hooks-revision", provider);
            fs::write(account.path.join(file.name()), text).unwrap();
            let hook = draft("PreCompact", "", "echo", "");
            let add = Change::Add { hook };
            let seen = account.list().into_iter().find(|f| f.file == file).unwrap().revision;
            assert!(matches!(account.write(file, None, &add).unwrap(), ConfigWrite::Conflict { revision } if revision == seen));
            assert!(matches!(account.write(file, seen.as_deref(), &add).unwrap(), ConfigWrite::Saved { .. }));
            let after = account.text(file);
            assert_ne!(after, text);
            // The revision seen before is spent.
            assert!(matches!(account.write(file, seen.as_deref(), &add).unwrap(), ConfigWrite::Conflict { .. }));
            assert_eq!(account.text(file), after);
            let now = account.list().into_iter().find(|f| f.file == file).unwrap();
            assert!(now.hooks.iter().any(|h| h.at.event == "PreCompact" && h.runs == "echo" && h.editable));
            let gone = Change::Remove { at: at("PreCompact") };
            assert!(matches!(account.write(file, now.revision.as_deref(), &gone).unwrap(), ConfigWrite::Saved { .. }));
            assert!(!account.text(file).contains("PreCompact"));
        }
    }

    #[test]
    fn the_first_hook_makes_the_file() {
        for (provider, file) in [(Provider::Claude, HookFile::Settings), (Provider::Codex, HookFile::Config)] {
            let account = Account::new("hooks-first", provider);
            let add = Change::Add { hook: draft("Stop", "", "echo", "5") };
            assert!(matches!(account.write(file, None, &add).unwrap(), ConfigWrite::Saved { .. }));
            let listed = account.list();
            assert_eq!((listed.len(), listed[0].hooks.len()), (1, 1));
            assert_eq!(listed[0].hooks[0].timeout.as_deref(), Some("5"));
        }
    }

    #[test]
    fn a_draft_the_file_could_not_hold_as_written_is_refused() {
        let account = Account::new("hooks-draft", Provider::Claude);
        let file = HookFile::Settings;
        fs::write(account.path.join("settings.json"), CLAUDE.replace("30", "0.5")).unwrap();
        let revision = account.list().remove(0).revision;
        let try_add = |hook| account.write(file, revision.as_deref(), &Change::Add { hook }).unwrap_err();
        for (hook, why) in [
            (draft("Stop", "", " ", ""), "command"),
            (draft("Stop", "", "a\nb", ""), "one line"),
            (draft("Stop", "a\u{7f}", "a", ""), "one line"),
            (draft("stop", "", "a", ""), "events"),
            (draft("PreModelRequest", "", "a", ""), "events"),
            (draft("Stop", "", "a", "0"), "seconds"),
            (draft("Stop", "", "a", "05"), "seconds"),
            (draft("Stop", "", "a", "1, \"x\": 1"), "seconds"),
            (draft("Stop", "", "a", "0.5"), "seconds"),
            (draft("Stop", "", &"a".repeat(MAX_TEXT + 1), ""), "characters"),
        ] {
            assert!(try_add(hook.clone()).contains(why), "{hook:?}");
        }
        assert_eq!(account.text(file), CLAUDE.replace("30", "0.5"));
        // A timeout only the file may spell so is kept when it is not touched.
        let hook = draft("PreToolUse", "Bash", "z", "0.5");
        let edit = Change::Edit { at: at("PreToolUse"), hook };
        assert!(matches!(account.write(file, revision.as_deref(), &edit).unwrap(), ConfigWrite::Saved { .. }));
        assert_eq!(account.text(file), CLAUDE.replace("30", "0.5").replace("\"command\": \"a\"", "\"command\": \"z\""));
    }

    #[test]
    fn a_file_that_does_not_parse_is_named_and_not_written() {
        let account = Account::new("hooks-broken", Provider::Codex);
        fs::write(account.path.join("config.toml"), "token = \"LEAK\nx").unwrap();
        fs::write(account.path.join("hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"a"}]}]}}"#).unwrap();
        let listed = account.list();
        let error = listed[0].error.as_deref().unwrap();
        assert!(error.starts_with("config.toml does not parse (line ") && !error.contains("LEAK"), "{error}");
        // The other file's hooks are still there, and nothing is said of an approval that cannot be read.
        assert_eq!((listed[1].hooks.len(), listed[1].hooks[0].review), (1, None));
        // Codex does not start with it. That is not known of a broken
        // hooks.json or of TOML Luna cannot place, and Claude Code does start.
        assert_eq!((listed[0].stops_cli, listed[1].stops_cli), (true, false));
        fs::write(account.path.join("hooks.json"), "{").unwrap();
        fs::write(account.path.join("config.toml"), "hooks = 3").unwrap();
        assert!(account.list().iter().all(|f| f.error.is_some() && !f.stops_cli));
        fs::write(account.path.join("config.toml"), "token = \"LEAK\nx").unwrap();
        let claude = Account::new("hooks-broken-claude", Provider::Claude);
        fs::write(claude.path.join("settings.json"), "{").unwrap();
        assert!(claude.list()[0].error.is_some() && !claude.list()[0].stops_cli);
        let listed = account.list();
        let add = Change::Add { hook: draft("Stop", "", "a", "") };
        assert!(account.write(HookFile::Config, listed[0].revision.as_deref(), &add).unwrap_err().contains("does not parse"));
        assert_eq!(account.text(HookFile::Config), "token = \"LEAK\nx");
    }

    #[test]
    fn a_linked_hooks_file_is_neither_read_nor_written() {
        let account = Account::new("hooks-link", Provider::Codex);
        let outside = account.root.join("outside.json");
        let text = r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"SECRET"}]}]}}"#;
        fs::write(&outside, text).unwrap();
        fs::hard_link(&outside, account.path.join("hooks.json")).unwrap();
        let listed = account.list();
        assert!(listed[1].hooks.is_empty() && listed[1].error.as_deref().is_some_and(|e| e.contains("hard link")));
        assert!(account.write(HookFile::Hooks, None, &Change::Remove { at: at("Stop") }).is_err());
        assert_eq!(fs::read_to_string(&outside).unwrap(), text);
    }

    #[test]
    fn a_file_of_the_other_cli_is_refused() {
        for (provider, file) in
            [(Provider::Claude, HookFile::Hooks), (Provider::Claude, HookFile::Config), (Provider::Codex, HookFile::Settings)]
        {
            let gone = Change::Remove { at: at("Stop") };
            let asked = account_hook_effects(provider, "work".into(), "id".into(), file, None, gone.clone()).unwrap_err();
            assert!(asked.contains("not a hooks file"), "{asked}");
            let refused = change_account_hook(provider, "work".into(), "id".into(), file, None, gone, Effects::default()).unwrap_err();
            assert!(refused.contains("not a hooks file"), "{refused}");
        }
    }

    #[test]
    fn a_child_account_hears_that_sync_replaces_its_settings_file_alone() {
        let account = Account::new("hooks-sync", Provider::Codex);
        let parent = account.root.join("openai").join("parent");
        fs::create_dir_all(&parent).unwrap();
        fs::write(parent.join("config.toml"), "model = \"gpt\"\n").unwrap();
        fs::write(account.path.join("hooks.json"), "{}").unwrap();
        assert_eq!(account.synced(Some("parent")).iter().map(|f| f.will_overwrite_on_sync).collect::<Vec<_>>(), [true, false]);
        assert!(account.list().iter().all(|f| !f.will_overwrite_on_sync));
        // One that is the same as its parent is told before it changes, hooks or none.
        fs::write(account.path.join("config.toml"), "model = \"gpt\"\n").unwrap();
        assert!(account.synced(Some("parent"))[0].will_overwrite_on_sync);
    }

    #[test]
    fn a_missing_script_is_marked_and_nothing_else_is() {
        let account = Account::new("hooks-missing", Provider::Claude);
        let base = account.path.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\").replace('\\', "/");
        fs::write(account.path.join("here.sh"), "").unwrap();
        let commands =
            [format!("bash \"{base}/here.sh\""), format!("bash \"{base}/gone.sh\""), "bash \"$HOME/gone.sh\"".into(), "gone.sh".into()];
        let handlers: Vec<_> = commands.iter().map(|c| json!({"type":"command","command":c})).collect();
        let mut handlers = Value::Array(handlers);
        handlers.as_array_mut().unwrap().push(json!({"type":"command","command":"python3","args":[format!("{base}/no.py"), "$x"]}));
        handlers.as_array_mut().unwrap().push(json!({"type":"later","command":format!("bash \"{base}/gone.sh\"")}));
        fs::write(account.path.join("settings.json"), json!({"hooks":{"Stop":[{"hooks":handlers}]}}).to_string()).unwrap();
        let missing: Vec<_> = account.list().remove(0).hooks.into_iter().map(|h| h.missing).collect();
        assert_eq!(missing, [None, Some(format!("{base}/gone.sh")), None, None, Some(format!("{base}/no.py")), None]);
    }

    #[test]
    fn codex_hooks_of_both_files_say_whether_codex_has_approved_them() {
        let account = Account::new("hooks-review", Provider::Codex);
        let handler = json!({"type":"command","command":"a","timeout":5});
        let identity = |handler: &Value| crate::codex::project_hooks::trust_identity("Stop", None, handler).unwrap().unwrap();
        let hash = identity(&handler);
        let blocks = identity(&json!({"type":"command","command":"a","onFailure":"block"}));
        let key = |file: &str, place: &str| toml_edit::Value::from(format!("{}:{place}", account.path.join(file).display())).to_string();
        let block =
            |command: &str| format!("[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"{command}\"\ntimeout = 5\n");
        let config = format!(
            "{}{}{}{}[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"a\"\nonFailure = \"block\"\n\
             {}onTimeout = \"block\"\n\n[hooks.state]\n\
             {} = {{ trusted_hash = \"{hash}\" }}\n{} = {{ trusted_hash = \"{hash}\" }}\n{} = {{ enabled = false }}\n\
             {} = {{ trusted_hash = \"{blocks}\" }}\n{} = {{ trusted_hash = \"{hash}\" }}\n{} = {{ trusted_hash = \"{hash}\" }}\n",
            block("a"),
            block("edited"),
            block("a"),
            block("a"),
            block("a"),
            key("config.toml", "stop:0:0"),
            key("config.toml", "stop:1:0"),
            key("config.toml", "stop:2:0"),
            key("config.toml", "stop:4:0"),
            key("config.toml", "stop:5:0"),
            key("hooks.json", "stop:0:0"),
        );
        fs::write(account.path.join("config.toml"), config).unwrap();
        fs::write(account.path.join("hooks.json"), json!({"hooks":{"Stop":[{"hooks":[handler]}]}}).to_string()).unwrap();
        let listed = account.list();
        let reviews = |file: usize| listed[file].hooks.iter().map(|h| h.review).collect::<Vec<_>>();
        // The last has a field Luna does not know, which its approval says nothing of.
        assert_eq!(reviews(0), [None, Some(Review::Needed), Some(Review::Off), Some(Review::Needed), None, Some(Review::Needed)]);
        assert_eq!(reviews(1), [None]);
        assert!(listed[0].hooks.iter().all(|h| h.at.event == "Stop"), "hooks.state is no event");
    }

    /// Codex hashes a number as the file spells it, which Luna does not see, so
    /// the approval of 1.5 must not pass for one of 1.50.
    #[test]
    fn a_hook_that_luna_would_not_approve_itself_is_never_listed_as_approved() {
        let account = Account::new("hooks-unsure", Provider::Codex);
        let hooks = account.path.join("hooks.json");
        // `currentHash` of Codex 0.179.0 and 0.180.0 for each input.
        let approvals = [
            ("1", "893fc3569f86f5ff70bc89dc43cca0ee72b868e49479ae60ad02935a6896f528"),
            ("1.5", "bcc30a02b2f4e7bf38cca4474ec25f881c331a763ad70eff2d65fad478016c41"),
            ("1.50", "2bb05f91259d7ae75f4549ebe3af5dd0921b2945b3d9976f55ee14c84503cf52"),
        ];
        for (approved, hash) in approvals {
            let key = toml_edit::Value::from(format!("{}:stop:0:0", hooks.display())).to_string();
            fs::write(account.path.join("config.toml"), format!("[hooks.state]\n{key} = {{ trusted_hash = \"sha256:{hash}\" }}\n"))
                .unwrap();
            for (input, _) in approvals {
                let hook = format!(r#"{{"type":"mcp_tool","server":"notes","tool":"add","input":{{"b":{input}}}}}"#);
                fs::write(&hooks, format!(r#"{{"hooks":{{"Stop":[{{"hooks":[{hook}]}}]}}}}"#)).unwrap();
                let review = account.list()[1].hooks[0].review;
                assert_eq!(review.is_none(), (approved, input) == ("1", "1"), "{input} after {approved}");
            }
        }
        // Codex reads and runs these, with nothing wrong in the file.
        fs::write(&hooks, r#"{"hooks":{"Stop":[["x",[{"type":"command","command":"a"}]],{"hooks":[["command","b"]]}]}}"#).unwrap();
        let listed = account.list().remove(1);
        assert_eq!(listed.not_loaded, None);
        assert_eq!(listed.hooks.iter().map(|h| h.review).collect::<Vec<_>>(), [Some(Review::Needed); 2]);
    }

    fn hash_of(matcher: Option<&str>, handler: &Value) -> String {
        crate::codex::project_hooks::trust_identity("PreToolUse", matcher, handler).unwrap().unwrap()
    }

    /// A hook of each command in a group of its own, and what Codex keeps of
    /// each place: an approval of the command named, or "off".
    fn approved_account(tag: &str, event: &str, commands: &[&str], places: &[(&str, &str)]) -> Account {
        let account = Account::new(tag, Provider::Codex);
        let mut config = String::new();
        for command in commands {
            config += &format!("[[hooks.{event}]]\nhooks = [{{ type = \"command\", command = \"{command}\" }}]\n");
        }
        config += "[hooks.state]\n";
        for (place, state) in places {
            let key = toml_edit::Value::from(format!("{}:{place}", account.path.join("config.toml").display())).to_string();
            let state = match *state {
                "off" => "enabled = false".into(),
                command => {
                    let label = place.split(':').next().unwrap();
                    let event = if label == "stop" { "Stop" } else { "PreToolUse" };
                    let handler = json!({"type":"command","command":command});
                    let hash = crate::codex::project_hooks::trust_identity(event, None, &handler).unwrap().unwrap();
                    format!("trusted_hash = \"{hash}\"")
                }
            };
            config += &format!("{key} = {{ {state} }}\n");
        }
        fs::write(account.path.join("config.toml"), config).unwrap();
        account
    }

    fn told(account: &Account, change: &Change) -> Vec<(String, bool, Fate)> {
        let revision = account.list().remove(0).revision;
        let Prepared::Ready { effects, .. } = account.prepare(HookFile::Config, revision.as_deref(), change).unwrap() else {
            panic!("the revision was just read")
        };
        effects.hooks.into_iter().map(|e| (e.runs, e.own, e.fate)).collect()
    }

    #[test]
    fn a_change_tells_what_codex_does_to_the_hooks_that_take_other_places() {
        let place = |event: &str, group: usize| Place { event: event.into(), group, handler: 0 };
        let gone = |event: &str, group: usize| Change::Remove { at: place(event, group) };
        // The review's example: b loses its "off", and c is off without a word from Codex.
        let account =
            approved_account("hooks-places", "Stop", &["a", "b", "c"], &[("stop:0:0", "a"), ("stop:1:0", "off"), ("stop:2:0", "c")]);
        let first = [("b".to_owned(), false, Fate::OnNeedsReview), ("c".to_owned(), false, Fate::Off)];
        assert_eq!(told(&account, &gone("Stop", 0)), first);
        assert_eq!(told(&account, &gone("Stop", 1)), [("c".to_owned(), false, Fate::Off)]);
        assert_eq!(told(&account, &gone("Stop", 2)), []);
        let edit =
            |group: usize, event: &str, command: &str| Change::Edit { at: place("Stop", group), hook: draft(event, "", command, "") };
        // In its place nothing else changes; moved, it leaves the others as a removal does.
        assert_eq!(told(&account, &edit(0, "Stop", "z")), []);
        assert_eq!(told(&account, &edit(0, "Interrupt", "a")), first);
        assert_eq!(
            told(&account, &edit(1, "Interrupt", "b")),
            [("c".to_owned(), false, Fate::Off), ("b".to_owned(), true, Fate::OnNeedsReview)]
        );
        // Those that need a review come after the ones turned off or on again.
        let states = [("stop:0:0", "a"), ("stop:1:0", "b"), ("stop:2:0", "c"), ("stop:3:0", "d"), ("stop:4:0", "off"), ("stop:5:0", "f")];
        let account = approved_account("hooks-places-order", "Stop", &["a", "b", "c", "d", "e", "f"], &states);
        let [b, c, d] = ["b", "c", "d"].map(|runs| (runs.to_owned(), false, Fate::NeedsReview));
        let urgent = [("e".to_owned(), false, Fate::OnNeedsReview), ("f".to_owned(), false, Fate::Off)];
        assert_eq!(told(&account, &gone("Stop", 0)), [&urgent[..], &[b, c, d]].concat());
        let account =
            approved_account("hooks-places-write", "Stop", &["a", "b", "c"], &[("stop:0:0", "a"), ("stop:1:0", "off"), ("stop:2:0", "c")]);
        // What the person was not told of is not done.
        let revision = account.list().remove(0).revision;
        let before = account.text(HookFile::Config);
        let blind = account.write_told(HookFile::Config, revision.as_deref(), &gone("Stop", 0), &Effects::default());
        assert!(matches!(blind.unwrap(), ConfigWrite::Conflict { .. }));
        assert_eq!(account.text(HookFile::Config), before);
        assert!(matches!(account.write(HookFile::Config, revision.as_deref(), &gone("Stop", 0)).unwrap(), ConfigWrite::Saved { .. }));
        assert_eq!(account.list()[0].hooks.iter().map(|h| h.review).collect::<Vec<_>>(), [Some(Review::Needed), Some(Review::Off)]);
        let state = |text: &str| text[text.find("[hooks.state]").unwrap()..].to_owned();
        assert_eq!(state(&account.text(HookFile::Config)), state(&before), "hooks.state is Codex's");

        let account = approved_account("hooks-places-2", "Stop", &["a", "b", "b"], &[("stop:1:0", "b"), ("stop:3:0", "off")]);
        // b twice: the one that takes the approved place counts as approved.
        assert_eq!(told(&account, &gone("Stop", 0)), [("b".to_owned(), false, Fate::NeedsReview), ("b".to_owned(), false, Fate::Approved)]);
        // A place left off by a hook that is gone.
        assert_eq!(told(&account, &Change::Add { hook: draft("Stop", "", "z", "") }), [("z".to_owned(), true, Fate::Off)]);
        // One whose approval was left behind, or is taken back to, runs with no review.
        let account = approved_account("hooks-places-again", "Stop", &["a"], &[("stop:0:0", "z"), ("stop:1:0", "b")]);
        let at_once = |runs: &str| [(runs.to_owned(), true, Fate::Approved)];
        assert_eq!(told(&account, &Change::Add { hook: draft("Stop", "", "b", "") }), at_once("b"));
        assert_eq!(told(&account, &Change::Add { hook: draft("Stop", "", "c", "") }), []);
        assert_eq!(told(&account, &edit(0, "Stop", "z")), at_once("z"));
        // Nothing kept, nothing told.
        let account = approved_account("hooks-places-3", "Stop", &["a", "b"], &[]);
        assert_eq!(told(&account, &gone("Stop", 0)), []);
    }

    /// Two that differ in their script alone are told apart, wherever in a
    /// long command it stands.
    #[test]
    fn a_long_command_that_takes_another_place_is_told_with_its_script() {
        let deep = "very-long-folder-name/".repeat(15);
        for after in [String::new(), format!(" --log {deep}out --name {deep}")] {
            let command = |script: &str| format!("pwsh -NoProfile -File E:/{deep}{script}{after}");
            let (one, two) = (command("one.ps1"), command("two.ps1"));
            let states = [("stop:0:0", "a"), ("stop:1:0", one.as_str()), ("stop:2:0", two.as_str())];
            let account = approved_account("hooks-places-long", "Stop", &["a", &one, &two], &states);
            let runs: Vec<_> = told(&account, &Change::Remove { at: at("Stop") }).into_iter().map(|(runs, ..)| runs).collect();
            assert!(runs[0].contains("one.ps1") && runs[1].contains("two.ps1"), "{runs:?}");
            let end = if after.is_empty() { "ps1" } else { "very-long-folder-name/" };
            assert!(runs.iter().all(|r| r.starts_with("pwsh -NoProfile") && r.ends_with(end) && r.chars().count() <= FIELD), "{runs:?}");
        }
    }

    #[test]
    fn every_hook_that_changes_is_told_or_the_change_is_refused() {
        for behind in [MAX_EFFECTS, MAX_EFFECTS + 1] {
            // Every other place is off, so each hook that moves up by one changes.
            let places: Vec<_> = (0..=behind).step_by(2).map(|i| format!("stop:{i}:0")).collect();
            let places: Vec<_> = places.iter().map(|place| (place.as_str(), "off")).collect();
            let account = approved_account("hooks-places-many", "Stop", &vec!["a"; behind + 1], &places);
            let revision = account.list().remove(0).revision;
            match account.prepare(HookFile::Config, revision.as_deref(), &Change::Remove { at: at("Stop") }) {
                Ok(Prepared::Ready { effects, .. }) => assert_eq!((effects.hooks.len(), behind), (MAX_EFFECTS, MAX_EFFECTS)),
                Ok(Prepared::Conflict(_)) => panic!("the revision was just read"),
                Err(e) => assert!(behind > MAX_EFFECTS && e.contains("Edit the file itself"), "{e}"),
            }
        }
    }

    #[test]
    fn a_hook_is_told_to_be_off_whatever_there_is_left_to_hash() {
        let account = Account::new("hooks-hashed", Provider::Codex);
        // Of a matcher this long, two hooks' hashes are all that is worked out.
        let matcher = "x".repeat(HASHED * 3 / 8);
        let mut hooks: Vec<_> = ["a", "b", "c", "d", "e"].map(|c| json!({"type":"command","command":c})).into();
        hooks.push(json!({"type":"prompt","prompt":"Codex never runs this"}));
        fs::write(account.path.join("hooks.json"), json!({"hooks":{"PreToolUse":[{"matcher":matcher,"hooks":hooks}]}}).to_string())
            .unwrap();
        let file = account.path.join("hooks.json").display().to_string();
        let states: String = [(0, "trusted_hash = 'x'"), (1, "trusted_hash = 'y'"), (2, "trusted_hash = 'z'"), (3, "enabled = false")]
            .into_iter()
            .chain([(5, "enabled = false")])
            .map(|(i, state)| format!("{} = {{ {state} }}\n", toml_edit::Value::from(format!("{file}:pre_tool_use:0:{i}"))))
            .collect();
        fs::write(account.path.join("config.toml"), format!("[hooks.state]\n{states}")).unwrap();
        let listed = account.list().remove(1);
        assert_eq!(listed.hooks[3].review, Some(Review::Off));
        let change = Change::Remove { at: at("PreToolUse") };
        let Prepared::Ready { effects, .. } = account.prepare(HookFile::Hooks, listed.revision.as_deref(), &change).unwrap() else {
            panic!("the revision was just read")
        };
        let told: Vec<_> = effects.hooks.iter().map(|e| (e.runs.as_str(), e.fate)).collect();
        assert_eq!(told, [("d", Fate::OnNeedsReview), ("e", Fate::Off)]);
    }

    #[test]
    fn a_date_where_codex_takes_text_is_that_text() {
        let account = Account::new("hooks-date", Provider::Codex);
        let hash = hash_of(Some("1979-05-27"), &json!({"type":"command","command":"a"}));
        let key = toml_edit::Value::from(format!("{}:pre_tool_use:0:0", account.path.join("config.toml").display())).to_string();
        let hook = "hooks = [{ type = \"command\", command = \"a\" }]\n";
        fs::write(
            account.path.join("config.toml"),
            format!("[[hooks.PreToolUse]]\nmatcher = 1979-05-27\n{hook}[hooks.state]\n{key} = {{ trusted_hash = \"{hash}\" }}\n"),
        )
        .unwrap();
        let listed = account.list().remove(0);
        assert_eq!((listed.not_loaded, listed.hooks[0].review), (None, None));
        assert_eq!(listed.hooks[0].matcher.as_deref(), Some("1979-05-27"));
        // A number is not.
        fs::write(account.path.join("config.toml"), format!("[[hooks.PreToolUse]]\nmatcher = 1979\n{hook}")).unwrap();
        assert!(account.list()[0].not_loaded.is_some());
    }

    #[test]
    fn a_matcher_that_splits_a_group_moves_the_ones_behind_it() {
        let account = Account::new("hooks-split", Provider::Codex);
        let group = "[[hooks.PreToolUse]]\nhooks = [{ type = \"command\", command = \"a\" }, { type = \"command\", command = \"b\" }]\n";
        let key = toml_edit::Value::from(format!("{}:pre_tool_use:0:0", account.path.join("config.toml").display())).to_string();
        fs::write(account.path.join("config.toml"), format!("{group}[hooks.state]\n{key} = {{ enabled = false }}\n")).unwrap();
        let split = Change::Edit { at: at("PreToolUse"), hook: draft("PreToolUse", "x", "a", "") };
        assert_eq!(told(&account, &split), [("b".to_owned(), false, Fate::Off), ("a".to_owned(), true, Fate::OnNeedsReview)]);
    }

    #[test]
    fn a_file_codex_drops_and_hooks_that_are_off_are_said_without_a_word_on_approval() {
        let account = Account::new("hooks-dropped", Provider::Codex);
        let hook = "[[hooks.Stop]]\nhooks = [{ type = \"command\", command = \"a\" }]\n";
        fs::write(account.path.join("config.toml"), hook).unwrap();
        fs::write(account.path.join("hooks.json"), r#"{"$schema":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"b"}]}]}}"#)
            .unwrap();
        let listed = account.list();
        assert_eq!((listed[0].not_loaded.as_deref(), listed[0].hooks[0].review), (None, Some(Review::Needed)));
        assert!(listed[1].not_loaded.as_deref().unwrap().contains("`$schema`"));
        assert_eq!((listed[1].hooks[0].runs.as_str(), listed[1].hooks[0].review), ("b", None));
        for setting in ["[features]\nhooks = false\n", "[features]\ncodex_hooks = false\n"] {
            fs::write(account.path.join("config.toml"), format!("{setting}{hook}")).unwrap();
            let listed = account.list();
            assert!(listed[0].off && listed.iter().all(|f| f.hooks[0].review.is_none()), "{setting}");
        }
        fs::write(account.path.join("config.toml"), format!("[features]\nhooks = true\ncodex_hooks = false\n{hook}")).unwrap();
        assert!(!account.list()[0].off);
        let account = Account::new("hooks-off", Provider::Claude);
        for (value, off) in [("true", true), ("false", false)] {
            fs::write(account.path.join("settings.json"), CLAUDE.replacen('{', &format!("{{ \"disableAllHooks\": {value},"), 1)).unwrap();
            assert_eq!((account.list()[0].off, account.list()[0].hooks.is_empty()), (off, false));
        }
    }

    /// The window takes two hooks for one only by what the listing says, so
    /// all that it does not say whole is told apart by `others`.
    #[test]
    fn hooks_that_do_not_do_the_same_are_told_apart() {
        let listed = |file: HookFile, text: &str| {
            let doc = parsed(file, text).unwrap();
            let (hooks, _) =
                read_file(file, &doc, &Value::Null, None, &mut Room { hooks: MAX_HOOKS, bytes: LISTING, hashed: HASHED }).unwrap();
            hooks.into_iter().map(|(hook, _)| hook.others).collect::<Vec<_>>()
        };
        let claude = |handler: Value| listed(HookFile::Settings, &json!({"hooks":{"Stop":[{"hooks":[handler]}]}}).to_string()).remove(0);
        let with = |more: Value| {
            let mut handler = json!({ "type": "command", "command": "a", "timeout": 5 });
            handler.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            claude(handler)
        };
        assert_eq!(with(json!({})), None, "the listing says all of it");
        let long = "x".repeat(MAX_TEXT);
        let apart = [
            with(json!({ "args": ["x"] })),
            with(json!({ "args": ["y"] })),
            with(json!({ "async": true })),
            with(json!({ "async": "true" })),
            with(json!({ "headers": { "a": "1" } })),
            with(json!({ "headers": { "a": "2" } })),
            with(json!({ "command": format!("{long}1") })),
            with(json!({ "command": format!("{long}2") })),
            with(json!({ "timeout": "5" })),
            claude(json!({ "type": "mcp_tool", "server": "a/b", "tool": "c" })),
            claude(json!({ "type": "mcp_tool", "server": "a", "tool": "b/c" })),
        ];
        assert!(apart.iter().all(Option::is_some));
        assert_eq!(apart.iter().collect::<std::collections::BTreeSet<_>>().len(), apart.len());
        // The order and the file's syntax are no difference; the group's own
        // fields are each of its hooks'.
        let group = "[[hooks.Stop]]\nif = \"y\"\n[[hooks.Stop.hooks]]\n";
        let toml =
            listed(HookFile::Config, &format!("{group}type = \"command\"\ncommand = \"a\"\nasync = true\nenv = {{ a = \"1\", b = 2 }}\n"));
        let json = json!({"hooks":{"Stop":[{"if":"y","hooks":[{"env":{"b":2,"a":"1"},"async":true,"type":"command","command":"a"}]}]}});
        assert_eq!(toml, listed(HookFile::Hooks, &json.to_string()));
        assert_ne!(toml[0], with(json!({ "env": { "a": "1", "b": 2 }, "async": true })));
    }

    #[test]
    fn a_hook_is_listed_by_the_command_its_cli_runs_here() {
        for key in ["commandWindows", "command_windows"] {
            let text = json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":"a","timeout":5,key:"b"}]}]}}).to_string();
            let doc = parsed(HookFile::Hooks, &text).unwrap();
            let group = &doc.root.get("hooks").unwrap().get("Stop").unwrap().list().unwrap()[0];
            let handler = &group.get("hooks").unwrap().list().unwrap()[0];
            let listed = |windows| hook(&doc, at("Stop"), &Shared::of(&doc, group), handler, windows);
            let (here, there) = (listed(true), listed(false));
            assert_eq!((here.runs.as_str(), here.runs_key.as_deref(), &here.fields[..]), ("b", Some(key), &["command a".to_owned()][..]));
            assert_eq!((there.runs.as_str(), there.runs_key, there.fields), ("a", None, vec![format!("{key} b")]));
            assert!(here.editable && there.editable);
        }
        // The missing mark and an edit go by the same one.
        let account = Account::new("hooks-windows", Provider::Codex);
        let base = account.path.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\").replace('\\', "/");
        let (posix, windows) = (format!("bash \"{base}/posix.sh\""), format!("bash \"{base}/windows.sh\""));
        let text = json!({"hooks":{"Stop":[{"hooks":[{"type":"command","command":posix,"commandWindows":windows}]}]}}).to_string();
        fs::write(account.path.join("hooks.json"), &text).unwrap();
        let listed = account.list().remove(1);
        let (mine, other) = if cfg!(windows) { ("windows.sh", "posix.sh") } else { ("posix.sh", "windows.sh") };
        assert!(listed.hooks[0].missing.as_deref().unwrap().ends_with(mine));
        let edit = Change::Edit { at: at("Stop"), hook: draft("Stop", "", "z", "") };
        assert!(matches!(account.write(HookFile::Hooks, listed.revision.as_deref(), &edit).unwrap(), ConfigWrite::Saved { .. }));
        let after = account.text(HookFile::Hooks);
        assert!(after.contains(other) && !after.contains(mine) && after.contains("\"z\""), "{after}");
    }

    #[test]
    fn a_matcher_longer_than_the_list_shows_is_still_approved_whole() {
        let account = Account::new("hooks-long", Provider::Codex);
        let (matcher, handler) = ("x".repeat(MAX_TEXT + 10), json!({"type":"command","command":"a"}));
        let key = format!("{}:pre_tool_use:0:0", account.path.join("hooks.json").display());
        let config =
            format!("[hooks.state]\n{} = {{ trusted_hash = \"{}\" }}\n", toml_edit::Value::from(key), hash_of(Some(&matcher), &handler));
        fs::write(account.path.join("config.toml"), config).unwrap();
        fs::write(account.path.join("hooks.json"), json!({"hooks":{"PreToolUse":[{"matcher":matcher,"hooks":[handler]}]}}).to_string())
            .unwrap();
        let hook = &account.list()[1].hooks[0];
        assert!(hook.matcher.as_deref().unwrap().ends_with('…'));
        assert_eq!(hook.review, None);
    }

    /// Files made to cost what they can, each just below a limit or far over
    /// it. The time allowed is for an unoptimized build on a busy machine:
    /// optimized, the slowest took about a second for both together.
    #[test]
    fn a_hostile_file_is_listed_and_changed_in_little_time() {
        use std::time::{Duration, Instant};
        let full = SETTINGS_MAX as usize - 1024;
        let handlers = |n: usize, one: &str| vec![one; n].join(",");
        let keys = |n: usize| (0..n).map(|i| format!("\"k{i}\":0")).collect::<Vec<_>>().join(",");
        let events = |n: usize| (0..n).map(|i| format!("\"e{i}\":[]")).collect::<Vec<_>>().join(",");
        let command = r#"{"type":"command","command":"a"}"#;
        let stop = |group: &str, hooks: &str| format!("{{\"hooks\":{{\"Stop\":[{{{group}\"hooks\":[{hooks}]}}]}}}}");
        let long = format!("\"matcher\":\"{}\",", "x".repeat(full - 40 * 1024));
        let json_files = [
            (
                "empty handlers, far too many",
                stop(&format!("\"matcher\":\"{}\",", "x".repeat(MAX_TEXT)), &handlers(1_300_000, "{}")),
                false,
            ),
            ("empty handlers", stop(&format!("\"matcher\":\"{}\",", "x".repeat(MAX_TEXT)), &handlers(45_000, "{}")), true),
            ("a matcher of nearly the whole file", stop(&long, &handlers(MAX_HOOKS + 1, command)), true),
            ("keys of a group", stop(&format!("{},", keys(45_000)), &handlers(MAX_HOOKS + 1, command)), true),
            ("events", format!("{{\"hooks\":{{{}}}}}", events(45_000)), true),
            ("keys of a hook", stop("", &format!("{{{}}}", keys(90_000))), true),
        ];
        let remove = Change::Remove { at: at("Stop") };
        for (what, text, read) in json_files {
            assert!(text.len() < SETTINGS_MAX as usize, "{what}");
            for (provider, file) in [(Provider::Claude, HookFile::Settings), (Provider::Codex, HookFile::Hooks)] {
                let account = Account::new("hooks-hostile", provider);
                fs::write(account.path.join(file.name()), &text).unwrap();
                let start = Instant::now();
                let listed = account.list().pop().unwrap();
                let took = start.elapsed();
                assert_eq!(listed.error.is_none(), read, "{what}: {:?}", listed.error);
                let sent = serde_json::to_string(&listed).unwrap().len();
                assert!(listed.hooks.len() <= MAX_HOOKS && sent < 4 * LISTING, "{what}: {sent}");
                let start = Instant::now();
                let made = account.prepare(file, listed.revision.as_deref(), &remove);
                assert!(read || made.is_err(), "{what}");
                eprintln!("{what} ({}): listed in {took:?}, prepared in {:?}", file.name(), start.elapsed());
                assert!(took < Duration::from_secs(10) && start.elapsed() < Duration::from_secs(10), "{what}: {took:?}");
            }
        }
        let account = Account::new("hooks-hostile", Provider::Codex);
        let states: String = (0..8_000).map(|i| format!("\"/x/config.toml:stop:{i}:0\" = {{ enabled = false }}\n")).collect();
        let hooks = "[[hooks.Stop]]\nhooks = [{ type = \"command\", command = \"a\" }]\n".repeat(5_000);
        let tables: String = (0..15_000).map(|i| format!("[hooks.Stop.hooks.t{i}]\n")).collect();
        let noted =
            format!("[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"a\"\n{tables}{}", "#\n".repeat(1_500_000));
        for (text, read) in
            [(format!("{hooks}[hooks.state]\n{states}"), true), (noted, true), (format!("a = [{}]", handlers(1_300_000, "{}")), false)]
        {
            fs::write(account.path.join("config.toml"), &text).unwrap();
            let start = Instant::now();
            let listed = account.list().remove(0);
            assert_eq!(listed.error.is_none(), read, "{:?}", listed.error);
            let made = account.prepare(HookFile::Config, listed.revision.as_deref(), &remove);
            assert_eq!(made.is_ok(), read);
            eprintln!("config.toml: listed and prepared in {:?}", start.elapsed());
            assert!(start.elapsed() < Duration::from_secs(20));
        }
    }

    #[test]
    fn a_listing_of_very_many_hooks_is_cut_and_says_so() {
        let account = Account::new("hooks-many", Provider::Claude);
        let handler = json!({"type":"command","command":"x".repeat(MAX_TEXT + 10)});
        let many = |n: usize, handler: &Value| json!({"hooks":{"Stop":[{"hooks":vec![handler.clone(); n]}]}}).to_string();
        fs::write(account.path.join("settings.json"), many(MAX_HOOKS + 1, &json!({"type":"command","command":"a"}))).unwrap();
        let listed = account.list().remove(0);
        assert_eq!((listed.hooks.len(), listed.cut), (MAX_HOOKS, true));
        fs::write(account.path.join("settings.json"), many(1, &handler)).unwrap();
        let listed = account.list().remove(0);
        assert!(!listed.hooks[0].editable && listed.hooks[0].removable && listed.hooks[0].runs.ends_with('…'));
        fs::write(account.path.join("settings.json"), many(300, &handler)).unwrap();
        let listed = account.list().remove(0);
        assert!(listed.cut && listed.hooks.len() < 300);
    }
}
