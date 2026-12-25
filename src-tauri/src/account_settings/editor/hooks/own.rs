//! The entries of the Library's hooks in an account's files: found again by
//! just what was written, put in, changed where they stand and taken out,
//! through the text layer that leaves the rest of the file as it is
//! (docs/adr/0049). What is to be there is the Library's to say
//! (library/hooks).

use super::*;
use luna_window::shared_hooks::{Interpreter, Named};
use serde::Deserialize;

/// The hook and its group as Luna writes them: that handler alone in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Own {
    pub event: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub matcher: String,
    pub command: String,
    /// Claude Code's, which starts the command without a shell then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
}

impl Own {
    pub(crate) fn handler(&self) -> Value {
        let mut handler = serde_json::json!({"type": "command", "command": self.command});
        if let Some(args) = &self.args {
            handler["args"] = args.as_slice().into();
        }
        if let Some(timeout) = self.timeout {
            handler["timeout"] = timeout.into();
        }
        handler
    }

    fn draft(&self) -> Draft {
        let timeout = self.timeout.map(|t| t.to_string()).unwrap_or_default();
        Draft { event: self.event.clone(), matcher: self.matcher.clone(), command: self.command.clone(), timeout }
    }
}

/// One change of a file's text.
pub(crate) enum Step {
    Add(Own),
    Set(Place, Own),
    Take(Place),
}

pub(crate) enum Rewritten {
    Saved,
    /// The file is no longer as it was read.
    Conflict,
    /// Codex would change its mind about other hooks of the account.
    Moves(Effects),
}

/// A hook of the account's own that is one interpreter and one script, and has
/// nothing that the Library's form cannot hold.
#[derive(Debug)]
pub(crate) struct OwnScript {
    pub timeout: Option<u32>,
    pub interpreter: Interpreter,
    pub path: String,
}

/// One of the account's own hooks that runs a given script.
pub(crate) struct OwnRun {
    pub file: HookFile,
    pub named: Named,
    pub matcher: String,
    /// As the form would have it, or what the form has no field for.
    pub script: Result<OwnScript, String>,
}

struct Read {
    file: HookFile,
    revision: Option<String>,
    /// Its text, or why it cannot be read.
    text: Result<String, String>,
    /// Its `hooks`.
    events: Value,
}

/// An account's hook files as they were read, held to one account folder.
pub(crate) struct HookFiles {
    root: PathBuf,
    provider: Provider,
    name: String,
    id: String,
    files: Vec<Read>,
}

impl HookFiles {
    /// The caller holds `editing` from before this to its last `rewrite`.
    pub(crate) fn read(root: &Path, provider: Provider, name: &str) -> Result<Self, String> {
        crate::accounts::validate_name(name)?;
        let account = root.join(provider.accounts_dir()).join(name);
        let id = crate::accounts::held_local_account(root, &account)?.id().map_err(|e| format!("{}: {e}", account.display()))?;
        let mut read = Vec::new();
        for &file in files(provider) {
            let snapshot = open(root, provider, name, &id, file)?.read().map(|s| s.map(|s| (s.bytes, s.revision)));
            let (text, revision) = match snapshot {
                Ok(None) if file == HookFile::Hooks => continue,
                Ok(None) => (Ok(empty(file).into()), None),
                Ok(Some((bytes, revision))) => (utf8(file, bytes), Some(revision)),
                Err(e) => (Err(e), None),
            };
            let text = text.and_then(|text| parsed(file, &text).map(drop).map(|()| text));
            let events = text.as_ref().map(|text| events_of(file, text)).unwrap_or_default();
            read.push(Read { file, revision, text, events });
        }
        Ok(Self { root: root.to_owned(), provider, name: name.into(), id, files: read })
    }

    /// The account folder's identity.
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    fn of(&self, file: HookFile) -> Option<&Read> {
        self.files.iter().find(|f| f.file == file)
    }

    pub(crate) fn revision(&self, file: HookFile) -> Option<String> {
        self.of(file)?.revision.clone()
    }

    /// Why one of the files cannot be read.
    pub(crate) fn trouble(&self) -> Option<String> {
        self.files.iter().find_map(|f| f.text.as_ref().err().cloned())
    }

    /// The file a new hook goes to, as the window picks it for one of the
    /// account's own: where the hooks are, else the settings file.
    pub(crate) fn for_new(&self) -> HookFile {
        let has =
            |f: &Read| f.events.as_object().is_some_and(|e| e.values().any(|v| v.as_array().is_some_and(|groups| !groups.is_empty())));
        match self.files.as_slice() {
            [settings, other] if has(other) && !has(settings) => other.file,
            [settings, ..] => settings.file,
            [] => files(self.provider)[0],
        }
    }

    /// Where `own` stands in the account's files, just as Luna writes it: in a
    /// group with this matcher and nothing else but handlers.
    pub(crate) fn find(&self, own: &Own) -> Vec<(HookFile, Place)> {
        self.files.iter().flat_map(|f| places(&f.events, own).into_iter().map(|at| (f.file, at))).collect()
    }

    /// Each handler that names a script of the Library's, and its versions.
    pub(crate) fn of_library(&self) -> Vec<(HookFile, Named, Vec<String>)> {
        let mut found = Vec::new();
        for f in &self.files {
            for (at, _, handler) in handlers(&f.events) {
                let digests = digests_of(handler);
                if !digests.is_empty() {
                    found.push((f.file, Named { at, runs: clip(&runs_of(handler, f.file), MAX_TEXT) }, digests));
                }
            }
        }
        found
    }

    /// The versions of the Library's hooks that the account's files name
    /// anywhere. An error: one of them cannot be read.
    pub(crate) fn digests(&self) -> Result<Vec<String>, String> {
        let texts = self.files.iter().map(|f| f.text.as_deref().map(library_digests).map_err(Clone::clone));
        Ok(texts.collect::<Result<Vec<_>, _>>()?.concat())
    }

    /// The account's own hooks that run the script at `path`.
    pub(crate) fn running(&self, path: &str) -> Vec<OwnRun> {
        let key = crate::paths::path_key_loose(path);
        let mut found = Vec::new();
        for f in &self.files {
            for (at, group, handler) in handlers(&f.events) {
                let args = args_of(handler, f.file);
                let command = handler[command_key(handler, f.file)].as_str().unwrap_or_default();
                let named = script::named(command, args.as_deref());
                let alone = script::alone(command, args.as_deref()).map(|a| a.script);
                if named.iter().chain(&alone).any(|p| crate::paths::path_key_loose(p) == key) {
                    let matcher = group["matcher"].as_str().unwrap_or_default().to_owned();
                    let named = Named { at, runs: clip(&runs_of(handler, f.file), MAX_TEXT) };
                    found.push(OwnRun { file: f.file, named, matcher, script: own_script(f.file, group, handler) });
                }
            }
        }
        found
    }

    /// The file with a hook of the account's own that runs, on this event and
    /// matcher, one script of just this text.
    pub(crate) fn same_script(&self, event: &str, matcher: &str, text: &str) -> Option<HookFile> {
        let same = |file: HookFile, at: &Place, group: &Value, handler: &Value| {
            let script = own_script(file, group, handler).ok().filter(|script| library_digests(&script.path).is_empty());
            at.event == event
                && group["matcher"].as_str().unwrap_or_default() == matcher
                && script.is_some_and(|script| read_script(&script.path, text.len()).is_ok_and(|bytes| bytes == text.as_bytes()))
        };
        self.files.iter().find(|f| handlers(&f.events).any(|(at, group, handler)| same(f.file, &at, group, handler))).map(|f| f.file)
    }

    /// The hook at `at` as the form would have it, with its matcher.
    pub(crate) fn script_at(&self, file: HookFile, at: &Place) -> Result<(String, OwnScript), String> {
        let events = &self.of(file).ok_or(text::MOVED)?.events;
        let group = events[&at.event].get(at.group).ok_or(text::MOVED)?;
        let handler = group["hooks"].get(at.handler).ok_or(text::MOVED)?;
        let script = own_script(file, group, handler)?;
        Ok((group["matcher"].as_str().unwrap_or_default().to_owned(), script))
    }

    /// The setting that turns off all hooks of the account.
    pub(crate) fn off(&self) -> bool {
        self.files.iter().any(|f| f.text.as_ref().is_ok_and(|text| parsed(f.file, text).is_ok_and(|doc| turned_off(f.file, &doc))))
    }

    /// Why Codex loads no hook of the file.
    pub(crate) fn not_loaded(&self, file: HookFile) -> Option<String> {
        let f = self.of(file).filter(|f| f.file != HookFile::Settings)?;
        let text = f.text.as_deref().ok()?;
        crate::codex::project_hooks::not_loaded((file == HookFile::Hooks).then_some(text), &f.events).map(|why| clip(&why, FIELD))
    }

    fn approved(&self) -> Option<Approved> {
        let text = self.of(HookFile::Config)?.text.as_deref().ok()?;
        parsed(HookFile::Config, text).ok().map(|doc| Approved::read(&doc))
    }

    fn target(&self, file: HookFile) -> Result<Target, String> {
        open(&self.root, self.provider, &self.name, &self.id, file)
    }

    /// Whether the person switched off, in Codex, what stands at `at`; and the
    /// hash they approved there.
    pub(crate) fn state(&self, file: HookFile, at: &Place) -> Result<(bool, Option<String>), String> {
        let label = crate::codex::project_hooks::event_label(&at.event).ok_or("Codex has no such event")?;
        let state =
            self.approved().ok_or("its config.toml cannot be read")?.state(&keyed_paths(&self.target(file)?), label, at.group, at.handler);
        Ok((state.off, state.trusted))
    }

    /// The key Codex has the hook at `at` by, or why it would not run it from
    /// this file at all.
    pub(crate) fn key(&self, file: HookFile, at: &Place) -> Result<String, String> {
        let label = crate::codex::project_hooks::event_label(&at.event).ok_or("Codex has no such event")?;
        let target = self.target(file)?;
        if let Some(why) = self.not_loaded(file) {
            return Err(format!("Codex does not load {}: {why}", target.file));
        }
        if !crate::codex::project_hooks::loads(&target.dir, &target.file) {
            return Err(format!("Codex does not load {}", target.file));
        }
        let account = target.path.parent().and_then(|account| crate::checkout::hook_path(account, &target.dir));
        let path = account.map(|account| account.join(&target.file)).and_then(|path| path.into_os_string().into_string().ok());
        let path = path.ok_or("the account's folder has no plain local path")?;
        Ok(format!("{path}:{label}:{}:{}", at.group, at.handler))
    }

    fn made(&self, file: HookFile, steps: &[Step], target: &Target) -> Result<(String, Effects), String> {
        let text = self.of(file).map_or_else(|| Ok(empty(file).into()), |f| f.text.clone())?;
        let approved = (self.provider == Provider::Codex).then(|| self.approved()).flatten().map(|a| (a, keyed_paths(target)));
        apply(file, text, steps, approved.as_ref())
    }

    /// What the changes would do to other hooks.
    pub(crate) fn effects(&self, file: HookFile, steps: &[Step]) -> Result<Effects, String> {
        Ok(self.made(file, steps, &self.target(file)?)?.1)
    }

    /// Makes the changes in one write. `told`: what the person was told that
    /// they do to other hooks; None refuses any such change.
    pub(crate) fn rewrite(&self, file: HookFile, steps: &[Step], told: Option<&Effects>) -> Result<Rewritten, String> {
        let target = self.target(file)?;
        let (changed, effects) = self.made(file, steps, &target)?;
        let revision = self.revision(file);
        if effects != Effects::default() && told != Some(&effects) {
            return Ok(Rewritten::Moves(effects));
        }
        match target.save(&changed, revision.as_deref(), false)? {
            ConfigWrite::Saved { durability_error, .. } => {
                if let Some(e) = durability_error {
                    crate::log::warn("library", &e);
                }
                Ok(Rewritten::Saved)
            }
            ConfigWrite::Conflict { .. } => Ok(Rewritten::Conflict),
            ConfigWrite::Invalid { .. } | ConfigWrite::CommentLoss { .. } => Err(text::LAYOUT.into()),
        }
    }
}

fn events_of(file: HookFile, text: &str) -> Value {
    match syntax(file) {
        Syntax::Json => {
            serde_json::from_str::<serde_json::Map<String, Value>>(text).ok().and_then(|mut top| top.remove("hooks")).unwrap_or_default()
        }
        Syntax::Toml => codex_json(file, text),
    }
}

fn handlers(events: &Value) -> impl Iterator<Item = (Place, &Value, &Value)> {
    let events = events.as_object().into_iter().flatten();
    let groups =
        events.flat_map(|(event, groups)| groups.as_array().into_iter().flatten().enumerate().map(move |(g, group)| (event, g, group)));
    groups.flat_map(|(event, g, group)| {
        let handlers = group["hooks"].as_array().into_iter().flatten().enumerate();
        handlers.map(move |(h, handler)| (Place { event: event.clone(), group: g, handler: h }, group, handler))
    })
}

fn places(events: &Value, own: &Own) -> Vec<Place> {
    let wanted = own.handler();
    let stands = |(at, group, handler): (Place, &Value, &Value)| {
        let bare = group.as_object()?.keys().all(|k| matches!(k.as_str(), "matcher" | "hooks"));
        // An empty matcher is none to both CLIs, and Luna writes none.
        let matcher = group.get("matcher").map_or(Some(""), Value::as_str)?;
        (at.event == own.event && bare && matcher == own.matcher && *handler == wanted).then_some(at)
    };
    handlers(events).filter_map(stands).collect()
}

fn command_key(handler: &Value, file: HookFile) -> &'static str {
    let own = ["commandWindows", "command_windows"].into_iter().find(|key| handler[*key].is_string());
    own.filter(|_| on_windows(file)).unwrap_or("command")
}

fn args_of(handler: &Value, file: HookFile) -> Option<Vec<&str>> {
    let args = handler.get("args").filter(|_| file == HookFile::Settings)?.as_array()?;
    args.iter().map(Value::as_str).collect()
}

/// All of a command and its arguments, one separator for a path's.
fn runs_of(handler: &Value, file: HookFile) -> String {
    let command = handler[command_key(handler, file)].as_str().unwrap_or_default();
    let args = args_of(handler, file).unwrap_or_default();
    std::iter::once(command).chain(args).collect::<Vec<_>>().join(" ")
}

fn own_script(file: HookFile, group: &Value, handler: &Value) -> Result<OwnScript, String> {
    let has = |field: &str| format!("it has `{}`, which the Library's form does not hold", clip(field, 64));
    let known = |key: &str| matches!(key, "type" | "command" | "timeout") || (key == "args" && file == HookFile::Settings);
    if let Some(field) = group.as_object().and_then(|g| g.keys().find(|k| !matches!(k.as_str(), "matcher" | "hooks"))) {
        return Err(has(field));
    }
    if group.get("matcher").is_some_and(|m| !m.is_string()) {
        return Err("its matcher is not text".into());
    }
    if let Some(field) = handler.as_object().ok_or("it is not a table")?.keys().find(|k| !known(k)) {
        return Err(has(field));
    }
    if handler["type"] != "command" {
        return Err("it does not run a command".into());
    }
    let timeout = match handler.get("timeout") {
        None => None,
        Some(t) => Some(t.as_u64().and_then(|t| u32::try_from(t).ok()).filter(|t| *t > 0).ok_or("its timeout is not in whole seconds")?),
    };
    let args = args_of(handler, file);
    if args.is_none() && handler.get("args").is_some() {
        return Err("its `args` are not a list of texts".into());
    }
    let not_alone = "its command is more than one interpreter and one script by its full path";
    let alone = script::alone(handler["command"].as_str().unwrap_or_default(), args.as_deref()).ok_or(not_alone)?;
    let program = alone.program.rsplit(std::path::is_separator).next().unwrap_or_default().to_ascii_lowercase();
    let program = program.strip_suffix(".exe").unwrap_or(&program);
    let interpreter = match program {
        "python3" => Some(Interpreter::Python),
        name => Interpreter::ALL.into_iter().find(|i| i.name() == name),
    };
    let interpreter = interpreter.ok_or_else(|| format!("the Library runs no hook with `{}`", clip(program, 64)))?;
    let options: Vec<_> = alone.options.iter().map(|o| o.to_ascii_lowercase()).collect();
    if let Some(option) = foreign_option(interpreter, &options) {
        return Err(format!("it gives {} `{}`, which the Library does not", interpreter.name(), clip(&option, 64)));
    }
    Ok(OwnScript { timeout, interpreter, path: alone.script })
}

/// The first option that Luna does not give the interpreter itself.
fn foreign_option(interpreter: Interpreter, options: &[String]) -> Option<String> {
    if !matches!(interpreter, Interpreter::Pwsh | Interpreter::Powershell) {
        return options.first().cloned();
    }
    let Some((file, rest)) = options.split_last() else { return Some("no -File".into()) };
    if file != "-file" {
        return Some(file.clone());
    }
    let mut rest = rest.iter();
    while let Some(option) = rest.next() {
        match option.as_str() {
            "-noprofile" | "-noninteractive" => {}
            "-executionpolicy" | "-ep" if rest.next().is_some_and(|policy| policy == "bypass") => {}
            _ => return Some(option.clone()),
        }
    }
    None
}

/// The text with the steps made in turn, each place as it is by then, and what
/// they do to other hooks in Codex.
fn apply(file: HookFile, text: String, steps: &[Step], approved: Option<&(Approved, Vec<String>)>) -> Result<(String, Effects), String> {
    let mut all = Effects::default();
    let mut text = text;
    let mut make = |text: &mut String, change: &Change, args: Option<&[String]>| -> Result<(), String> {
        let changed = {
            let doc = parsed(file, text)?;
            let changed = text::change_with(&doc, change, false, args)?;
            limit(changed.len())?;
            if let Some((approved, paths)) = approved {
                let after = parsed(file, &changed)?;
                let json = (codex_json(file, text), codex_json(file, &changed));
                let told = effects(file, (&doc, &after), (&json.0, &json.1), change, (approved, paths))?;
                all.hooks.extend(told.hooks.into_iter().filter(|effect| !effect.own));
            }
            changed
        };
        *text = changed;
        Ok(())
    };
    for step in steps {
        match step {
            Step::Add(own) => make(&mut text, &Change::Add { hook: own.draft() }, own.args.as_deref())?,
            Step::Set(at, own) => {
                let events = events_of(file, &text);
                let group = &events[&at.event][at.group];
                let alone = group["hooks"].as_array().is_some_and(|h| h.len() == 1);
                if own.event == at.event && alone {
                    make(&mut text, &Change::Edit { at: at.clone(), hook: own.draft() }, own.args.as_deref())?;
                } else {
                    take(file, &mut text, at, &mut make)?;
                    make(&mut text, &Change::Add { hook: own.draft() }, own.args.as_deref())?;
                }
            }
            Step::Take(at) => take(file, &mut text, at, &mut make)?,
        }
    }
    Ok((text, all))
}

type Make<'a> = dyn FnMut(&mut String, &Change, Option<&[String]>) -> Result<(), String> + 'a;

/// Takes a hook out. Codex keeps its approvals by the number of a group, so
/// with groups behind it the hook's own stays there, empty.
fn take(file: HookFile, text: &mut String, at: &Place, make: &mut Make<'_>) -> Result<(), String> {
    let events = events_of(file, text);
    let groups = events[&at.event].as_array().map_or(&[][..], Vec::as_slice);
    let alone = groups.get(at.group).is_some_and(|g| g["hooks"].as_array().is_some_and(|h| h.len() == 1));
    if file != HookFile::Settings && alone && groups.len() > at.group + 1 {
        let emptied = text::empty(&parsed(file, text)?, at)?;
        *text = emptied;
        return Ok(());
    }
    make(text, &Change::Remove { at: at.clone() }, None)
}

/// The versions of the Library's hooks that `text` names by their place in
/// Luna's data, whichever folder that is: an entry kept as the account's own,
/// one from before the data moved and one of a lost index name them too.
pub(crate) fn library_digests(text: &str) -> Vec<String> {
    let text = text.to_ascii_lowercase().replace('\\', "/");
    let mut found: Vec<String> = Vec::new();
    for (at, dir) in text.match_indices(crate::library::HOOKS_DIR) {
        let Some(rest) = text[at + dir.len()..].strip_prefix('/') else { continue };
        let digest = rest.trim_start_matches('/').get(..64).filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
        found.extend(digest.filter(|d| !found.iter().any(|f| f == d)).map(str::to_owned));
    }
    found
}

/// All that a handler has, a command for one system included.
fn digests_of(handler: &Value) -> Vec<String> {
    library_digests(&handler.to_string())
}

/// The text of an account's settings file without the entries that run a script
/// of the Library's, for a copy to another account: they are each account's
/// own, one that was changed or kept by hand too.
pub(crate) fn without(provider: Provider, text: &str) -> Result<String, String> {
    let file = files(provider)[0];
    let events = events_of(file, text);
    let mut out: Vec<_> = handlers(&events).filter(|(_, _, handler)| !digests_of(handler).is_empty()).map(|(at, ..)| at).collect();
    // From the last: a place before it stays where it is.
    out.sort_by_key(|at| std::cmp::Reverse((at.group, at.handler)));
    let steps: Vec<_> = out.into_iter().map(Step::Take).collect();
    Ok(apply(file, text.into(), &steps, None)?.0)
}

/// `text`, a copy of another account's, with the entries that run a script of
/// the Library's and that the account has in `before`: each as it was, with all
/// its fields and its group's. An error names one that cannot be carried over,
/// and nothing is to be written then.
pub(crate) fn with_kept(provider: Provider, mut text: String, before: &str) -> Result<String, String> {
    let file = files(provider)[0];
    let content = |at: Place, group: &Value, handler: &Value| {
        let mut group = group.clone();
        group.as_object_mut().map(|group| group.remove("hooks"));
        (at.event, group, handler.clone())
    };
    let (had, there) = (events_of(file, before), events_of(file, &text));
    let mut there: Vec<_> = handlers(&there).map(|(at, group, handler)| content(at, group, handler)).collect();
    for (at, group, handler) in handlers(&had).filter(|(_, _, handler)| !digests_of(handler).is_empty()) {
        let own = content(at.clone(), group, handler);
        if let Some(same) = there.iter().position(|there| *there == own) {
            there.swap_remove(same);
            continue;
        }
        let carried = parsed(file, before).and_then(|from| text::carry(&from, &at, &parsed(file, &text)?)).map_err(|why| {
            let runs = clip(&runs_of(handler, file), 200);
            format!("Nothing was changed: the account's own {} hook \"{runs}\" could not be kept. {why}", at.event)
        })?;
        limit(carried.len())?;
        text = carried;
    }
    Ok(text)
}

/// Whether `path` can stand in a command that Luna writes: in double quotes, it
/// is that path to every shell.
pub(crate) fn plain_path(path: &str) -> bool {
    script::quotable(path)
}

/// A script an account's own hook runs, by its full path.
pub(crate) fn read_script(path: &str, max: usize) -> Result<Vec<u8>, String> {
    script::read(path, max)
}
