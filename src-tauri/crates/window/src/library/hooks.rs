//! The hooks of every account, This PC's and those of the environments that
//! answer. Equal ones, in all that they do, are one entry; each account keeps
//! its own copy and is changed by itself. The core reads
//! and writes the files (account_settings/editor/hooks.rs); what is typed
//! here is text of a file, shown escaped and never run.

use super::AccountRef;
use super::gets::{Mark, Say, cap, list};
use super::shared::SharedHooks;
use crate::account_hooks::{Change, Draft, Effect, Effects, Fate, FileHooks, Hook, HookFile, Outlook, Place, Review, name_of, shortened};
use crate::accounts::{Identity, Written};
use crate::host::Attachment;
use crate::identity::Target;
use crate::kit::{Tone, text::visible};
use crate::panels::{Provider, ask, cmd};
use gpui::{App, AppContext, Context, Entity, EventEmitter, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};
use serde_json::json;

pub(super) const SAVING: &str = "Saving...";

/// The events of both CLIs in words, as their hooks references tell of them
/// (docs/cli-compatibility.md, "An account's own hooks"). One not here is
/// newer than this Luna, and named as the CLI names it.
const WHEN: [(&str, &str); 37] = [
    ("PreToolUse", "before a tool runs"),
    ("PostToolUse", "after a tool runs"),
    ("PostToolUseFailure", "after a tool fails"),
    ("PermissionRequest", "when a tool asks for permission"),
    ("UserPromptSubmit", "when you send a message"),
    ("SessionStart", "when a session starts"),
    ("SessionEnd", "when a session ends"),
    ("Stop", "when a turn ends"),
    ("Interrupt", "when you interrupt a turn"),
    ("SubagentStart", "when a subagent starts"),
    ("SubagentStop", "when a subagent ends"),
    ("Notification", "when the CLI notifies you"),
    ("PreCompact", "before the context is compacted"),
    ("PostCompact", "after the context is compacted"),
    ("PreModelRequest", "before each request to the model"),
    ("PostModelRequest", "after each request to the model"),
    ("Setup", "when Claude Code is started only to set up or maintain a project"),
    ("UserPromptExpansion", "when a command you typed becomes its full text"),
    ("PreSkillShellCommand", "before a skill runs a shell command of its own"),
    ("PermissionDenied", "when auto mode refuses a tool"),
    ("PostToolBatch", "after a group of tools has run"),
    ("MessageDisplay", "while an answer is shown"),
    ("TaskCreated", "when a task is made"),
    ("TaskCompleted", "when a task is marked done"),
    ("StopFailure", "when an API error ends a turn"),
    ("TeammateIdle", "when a teammate has nothing left to do"),
    ("InstructionsLoaded", "when an instructions file is read"),
    ("ConfigChange", "when a settings file changes"),
    ("CwdChanged", "when the working folder changes"),
    ("DirectoryAdded", "when a folder is added to the session"),
    ("FileChanged", "when a watched file changes"),
    ("WorktreeCreate", "when a worktree is to be made"),
    ("WorktreeRemove", "when a worktree is to be removed"),
    ("PreModelSwitch", "before the model is changed"),
    ("PostModelSwitch", "after the model has changed"),
    ("Elicitation", "when an MCP server asks you something"),
    ("ElicitationResult", "when you have answered an MCP server"),
];

pub(crate) fn event_when(event: &str) -> String {
    let known = WHEN.iter().find(|(e, _)| *e == event).map(|(_, when)| (*when).to_owned());
    known.unwrap_or_else(|| format!("on {}", visible(event)))
}

/// An account where it is. What is asked, typed or on its way is for one of
/// these: its place in a list is another's once the list changes.
#[derive(Clone)]
pub(super) struct Owner {
    pub scope: Attachment,
    /// The environment's name; None: This PC.
    pub env: Option<String>,
    pub account: AccountRef,
}

impl PartialEq for Owner {
    fn eq(&self, other: &Self) -> bool {
        self.account == other.account && self.scope.same(&other.scope)
    }
}

impl std::fmt::Debug for Owner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.named())
    }
}

impl Owner {
    /// Its name with its environment.
    pub fn named(&self) -> String {
        match &self.env {
            Some(env) => format!("{} in {}", self.account.key(), visible(env)),
            None => self.account.key(),
        }
    }

    /// The same account of the same target, whatever connection it is behind.
    pub fn is_at(&self, target: &Target, account: &AccountRef) -> bool {
        self.scope.target() == target && self.account == *account
    }
}

/// An account whose own hooks are read.
pub(super) struct Source {
    pub owner: Owner,
    /// The account folder's identity as first read, which a change is bound to.
    id: Option<String>,
    /// That folder's path, in the account's own place.
    folder: Option<String>,
    pub files: Vec<FileHooks>,
    pub read: bool,
    pub reading: bool,
    pub error: Option<String>,
    /// The file that did not open for the person, and why.
    open_failed: Option<(HookFile, String)>,
}

/// What keeps an account's hooks from being known, and the file to look at.
pub(super) struct Trouble {
    pub tone: Tone,
    pub text: String,
    pub file: Option<HookFile>,
}

impl Source {
    /// The file a new hook goes to: where the hooks are, so that Codex does
    /// not find them in two files, and else the settings file. None while
    /// that one cannot be read.
    fn file_for_new(&self) -> Option<&FileHooks> {
        let settings = self.files.first().filter(|f| f.error.is_none())?;
        let other = self.files.get(1).filter(|f| !f.hooks.is_empty() && f.error.is_none());
        Some(other.filter(|_| settings.hooks.is_empty()).unwrap_or(settings))
    }

    pub fn can_add(&self) -> bool {
        self.file_for_new().is_some()
    }

    fn off(&self) -> bool {
        self.files.iter().any(|f| f.off)
    }

    /// The file that keeps the CLI from starting on the account at all.
    pub fn stopped_by(&self) -> Option<HookFile> {
        self.files.iter().find(|f| f.stops_cli).map(|f| f.file)
    }

    /// Why not all of its hooks are known.
    pub fn troubles(&self) -> Vec<Trouble> {
        let mut out: Vec<_> = self.error.iter().map(|e| Trouble { tone: Tone::Trouble, text: visible(e), file: None }).collect();
        for f in &self.files {
            let name = f.file.name();
            let failed = self.open_failed.as_ref().filter(|(of, _)| *of == f.file);
            let failed = failed.map(|(_, why)| format!(" The file did not open: {}", visible(why))).unwrap_or_default();
            if let Some(e) = &f.error {
                let mut said = if e.contains(name) { visible(e) } else { format!("{name}: {}", visible(e)) };
                if f.stops_cli {
                    said.push_str(&format!(" {} does not start until then.", self.owner.account.provider.label()));
                }
                said.push_str(&failed);
                out.push(Trouble { tone: Tone::Trouble, text: said, file: Some(f.file) });
            } else if f.cut {
                let text = format!("{name} has more hooks than Luna lists. Open the file to see the rest.{failed}");
                out.push(Trouble { tone: Tone::Attention, text, file: Some(f.file) });
            }
        }
        out
    }

    /// Whether the person's editor can open the account's files: it opens
    /// those of this PC alone.
    pub fn opens(&self) -> bool {
        self.owner.env.is_none() && self.folder.is_some()
    }

    /// What to put right in its files, for the list of it. Hooks a file turns
    /// off itself are meant so; those of a file beside it may be a surprise.
    pub fn to_fix(&self) -> Vec<String> {
        let mut out: Vec<_> = self.troubles().into_iter().map(|t| t.text).collect();
        for f in self.files.iter().filter(|f| !f.hooks.is_empty()) {
            if self.off() && !f.off {
                let by = self.files.iter().find(|x| x.off).map_or("", |x| x.file.name());
                out.push(format!("Hooks are turned off in {by}, and that turns off those in {} too.", f.file.name()));
            } else if let Some(why) = f.not_loaded.as_ref().filter(|_| !self.off()) {
                out.push(format!("Codex loads no hook from {}: {}.", f.file.name(), visible(why)));
            }
        }
        out
    }
}

/// How one account's copy of a hook stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Standing {
    Runs,
    /// Codex does not start with the account's config.toml.
    NoStart,
    Missing,
    Review,
    /// Turned off in Codex by itself.
    Off,
    /// The account's settings turn every hook off.
    AllOff,
    /// Codex loads no hook of the file.
    NotLoaded,
    /// A kind this CLI does not run.
    Never,
}

/// One account's copy of a hook.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Copy {
    pub owner: Owner,
    pub file: HookFile,
    pub hook: Hook,
    pub standing: Standing,
}

/// Equal hooks of several accounts.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub key: String,
    /// A script's file name, a host, or the first word of the command.
    pub name: String,
    pub event: String,
    pub matcher: String,
    pub kind: String,
    pub runs: String,
    pub copies: Vec<Copy>,
}

/// All that a hook does. What an older core lists of one without telling it
/// from others is the account's alone.
fn key_of(hook: &Hook, owner: &Owner) -> String {
    let more = match &hook.others {
        Some(others) => others.clone(),
        None if hook.fields.is_empty() => String::new(),
        None => format!("{} {}", owner.named(), hook.fields.join(" ")),
    };
    let or = |text: &Option<String>| text.clone().unwrap_or_default();
    [hook.at.event.clone(), or(&hook.matcher), hook.kind.clone(), hook.runs.clone(), or(&hook.timeout), or(&hook.runs_key), more].join("\n")
}

/// A command among other words: whole, or one too long by its start and its
/// end, with the name it goes by wherever that stands.
fn told(runs: &str, max: usize) -> String {
    shortened(&visible(runs), &name_of("command", runs), max)
}

fn standing(source: &Source, file: &FileHooks, hook: &Hook) -> Standing {
    if source.stopped_by().is_some() {
        Standing::NoStart
    } else if source.off() {
        Standing::AllOff
    } else if file.not_loaded.is_some() {
        Standing::NotLoaded
    } else if source.owner.account.provider == Provider::Codex && matches!(hook.kind.as_str(), "prompt" | "agent") {
        Standing::Never
    } else if hook.review == Some(Review::Off) {
        Standing::Off
    } else if hook.missing.is_some() {
        Standing::Missing
    } else if hook.review == Some(Review::Needed) {
        Standing::Review
    } else {
        Standing::Runs
    }
}

/// `told`: whether a hook's page tells of the Library's hook by this name on an
/// account of an environment.
fn entries(sources: &[Source], told: impl Fn(&Owner, &str) -> bool) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for source in sources {
        for file in &source.files {
            // The Library's own are on their hooks' pages. An environment's
            // word alone hides none: it counts where the page has the hook.
            let on_page = |name: &String| source.owner.env.is_none() || told(&source.owner, name);
            let own = |hook: &&Hook| !hook.library.as_ref().is_some_and(on_page);
            for hook in file.hooks.iter().filter(own) {
                let matcher = hook.matcher.clone().unwrap_or_default();
                let key = key_of(hook, &source.owner);
                let copy =
                    Copy { owner: source.owner.clone(), file: file.file, hook: hook.clone(), standing: standing(source, file, hook) };
                match out.iter_mut().find(|e| e.key == key) {
                    Some(e) => e.copies.push(copy),
                    None => out.push(Entry {
                        key,
                        name: name_of(&hook.kind, &hook.runs),
                        event: hook.at.event.clone(),
                        matcher,
                        kind: hook.kind.clone(),
                        runs: hook.runs.clone(),
                        copies: vec![copy],
                    }),
                }
            }
        }
    }
    out.sort_by_key(|e| (e.name.to_lowercase(), e.event.clone()));
    // Two of one name are told apart by their event, or by a number.
    let names: Vec<_> = out.iter().map(|e| (e.name.clone(), e.event.clone())).collect();
    for (i, entry) in out.iter_mut().enumerate() {
        if names.iter().filter(|(n, _)| *n == names[i].0).count() > 1 {
            let before = names[..i].iter().filter(|n| **n == names[i]).count();
            let nth = if before > 0 { format!(" {}", before + 1) } else { String::new() };
            entry.name = format!("{} ({}{nth})", names[i].0, visible(&names[i].1));
        }
    }
    out
}

/// Accounts in words: This PC's, then each environment's.
fn who(copies: &[&Copy]) -> String {
    let mut places: Vec<(Option<&str>, Vec<String>)> = Vec::new();
    for copy in copies {
        let (name, at) = (copy.owner.account.key(), copy.owner.env.as_deref());
        match places.iter_mut().find(|(env, _)| *env == at) {
            Some((_, names)) if names.contains(&name) => {}
            Some((_, names)) => names.push(name),
            None => places.push((at, vec![name])),
        }
    }
    let said: Vec<_> = places
        .iter()
        .map(|(env, names)| match env {
            Some(env) => format!("{} in {}", list(names), visible(env)),
            None => list(names),
        })
        .collect();
    said.join(", and ")
}

impl Entry {
    pub fn command(&self) -> bool {
        self.kind == "command" || self.kind.is_empty()
    }

    fn with(&self, standing: Standing) -> Vec<&Copy> {
        self.copies.iter().filter(|c| c.standing == standing).collect()
    }

    /// Where it runs and when, in a sentence or a few.
    pub fn sentence(&self) -> Say {
        let when = |say: Say| {
            let say = say.plain(" ").strong(event_when(&self.event));
            if self.matcher.is_empty() {
                return say;
            }
            let only: Vec<_> = self.matcher.split('|').map(visible).collect();
            say.plain(", only for ").strong(list(&only))
        };
        let (runs, missing, review) = (self.with(Standing::Runs), self.with(Standing::Missing), self.with(Standing::Review));
        let none = |say: Say| say.mark(Mark::Bad, "its script is missing").plain(".");
        let waits = |say: Say, copies: &[&Copy]| {
            say.plain(" On ").strong(who(copies)).plain(" it waits for ").mark(Mark::Warn, "your review in Codex").plain(".")
        };
        let mut say = Say::default();
        if !runs.is_empty() {
            say = when(say.plain("Runs on ").strong(who(&runs))).plain(".");
            if !missing.is_empty() {
                say = none(say.plain(" Not on ").strong(who(&missing)).plain(": "));
            }
            if !review.is_empty() {
                say = waits(say, &review);
            }
        } else if !missing.is_empty() {
            say = none(when(say.plain("Should run on ").strong(who(&missing))).plain(", but "));
            if !review.is_empty() {
                say = waits(say, &review);
            }
        } else if !review.is_empty() {
            say = when(say.plain("Will run on ").strong(who(&review)));
            say = say.plain(", once you ").mark(Mark::Warn, "review it in Codex").plain(".");
        } else {
            say = say.strong("Runs nowhere").plain(" now.");
        }
        for (standing, why) in [
            (Standing::NoStart, "Codex does not start with its config.toml"),
            (Standing::Off, "it is turned off in Codex"),
            (Standing::AllOff, "all hooks are turned off"),
            (Standing::NotLoaded, "Codex loads no hook from its file"),
            (Standing::Never, "Codex does not run hooks of this kind"),
        ] {
            let copies = self.with(standing);
            if !copies.is_empty() {
                say = say.plain(" On ").strong(who(&copies)).plain(": ").mark(Mark::Warn, why).plain(".");
            }
        }
        say
    }

    /// The same in a few words, for the list.
    pub fn short(&self) -> String {
        let mut text = cap(&who(&self.copies.iter().collect::<Vec<_>>()));
        for (standing, why) in [
            (Standing::NoStart, "Codex does not start"),
            (Standing::Missing, "script missing"),
            (Standing::Review, "needs review"),
            (Standing::Off, "turned off"),
            (Standing::AllOff, "hooks turned off"),
            (Standing::NotLoaded, "not loaded"),
            (Standing::Never, "never runs"),
        ] {
            if !self.with(standing).is_empty() {
                text.push_str(&format!(" · {why}"));
            }
        }
        text
    }

    /// The mark on its row: something keeps a copy from running that is not
    /// plainly meant so.
    pub fn badge(&self) -> Option<Tone> {
        let off_beside = |c: &Copy| c.standing == Standing::AllOff && c.file == HookFile::Hooks;
        let held = |c: &Copy| matches!(c.standing, Standing::Review | Standing::NotLoaded | Standing::Never) || off_beside(c);
        if self.copies.iter().any(|c| matches!(c.standing, Standing::Missing | Standing::NoStart)) {
            return Some(Tone::Trouble);
        }
        self.copies.iter().any(held).then_some(Tone::Attention)
    }

    /// What to put right in the hook itself, for the list of it; what is
    /// wrong with its file is said once for the account (`Source::to_fix`).
    pub fn to_fix(&self) -> impl Iterator<Item = &'static str> {
        let texts = [
            (Standing::Missing, "Its script is missing, so the hook fails."),
            (Standing::Review, "Codex runs it only after your review."),
            (Standing::Never, "Codex does not run hooks of this kind."),
        ];
        texts.into_iter().filter(|(standing, _)| !self.with(*standing).is_empty()).map(|(_, text)| text)
    }

    pub fn has(&self, owner: &Owner) -> bool {
        self.copies.iter().any(|c| c.owner == *owner)
    }
}

/// A change that waits for a yes: a removal, or one that does something to
/// other hooks too.
pub(super) struct Asked {
    pub owner: Owner,
    /// The account folder the change was asked for: another one of that name
    /// is refused.
    id: Option<String>,
    file: HookFile,
    revision: Option<String>,
    pub change: Change,
    /// What the hook to remove runs.
    pub removes: Option<String>,
    /// Another account has the hook to remove too.
    others: bool,
    /// The hook to change, as it is.
    was: Option<Hook>,
    pub effects: Effects,
}

fn event_of(change: &Change) -> &str {
    match change {
        Change::Add { hook } | Change::Edit { hook, .. } => &hook.event,
        Change::Remove { at } => &at.event,
    }
}

/// What to say when the file is no longer as it was.
fn moved(change: &Change) -> &'static str {
    match change {
        Change::Remove { .. } => "The file changed on disk, so nothing was removed. Check the hook and try again.",
        _ => "The file changed on disk. Check the hook and save again.",
    }
}

/// `text` escaped, and cut where it is long.
pub(super) fn brief(text: &str, max: usize) -> String {
    let text = visible(text);
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

pub(super) struct Form {
    pub owner: Owner,
    /// The account's identity as the form was opened on it.
    id: Option<String>,
    pub file: HookFile,
    /// The hook as it was opened; None for a new one.
    pub was: Option<Hook>,
    /// The accounts a copy can go to; None: any.
    among: Option<Vec<Owner>>,
    revision: Option<String>,
    pub event: String,
    pub matcher: Entity<InputState>,
    pub command: Entity<InputState>,
    pub timeout: Entity<InputState>,
    /// The hook is no longer in the file as it was opened.
    pub lost: bool,
    /// Its account came back, on another connection or after it was gone: the
    /// file is read again before anything is saved.
    follows: bool,
    _subs: [Subscription; 3],
}

impl Form {
    fn draft(&self, cx: &App) -> Draft {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        Draft {
            event: self.event.clone(),
            matcher: text(&self.matcher),
            command: text(&self.command),
            timeout: text(&self.timeout).trim().to_owned(),
        }
    }

    fn changed(&self, cx: &App) -> bool {
        self.was.as_ref().is_none_or(|was| self.draft(cx) != draft_of(was))
    }

    /// Whether closing it loses something: a new one has only what is in its
    /// fields.
    pub fn typed(&self, cx: &App) -> bool {
        let draft = self.draft(cx);
        self.changed(cx) && (self.was.is_some() || [draft.matcher, draft.command, draft.timeout].iter().any(|text| !text.trim().is_empty()))
    }
}

fn draft_of(hook: &Hook) -> Draft {
    Draft {
        event: hook.at.event.clone(),
        matcher: hook.matcher.clone().unwrap_or_default(),
        command: hook.runs.clone(),
        timeout: hook.timeout.clone().unwrap_or_default(),
    }
}

/// The hook a draft becomes, of the one it was.
fn made(was: Option<&Hook>, draft: &Draft) -> Hook {
    let set = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    let mut hook = was.cloned().unwrap_or_else(|| Hook {
        at: Place { event: String::new(), group: 0, handler: 0 },
        matcher: None,
        kind: "command".into(),
        runs: String::new(),
        runs_key: None,
        timeout: None,
        fields: Vec::new(),
        others: None,
        editable: true,
        removable: true,
        missing: None,
        review: None,
        library: None,
    });
    hook.at.event.clone_from(&draft.event);
    (hook.matcher, hook.runs, hook.timeout) = (set(&draft.matcher), draft.command.clone(), set(&draft.timeout));
    hook
}

/// The hook as its file has it, without what was found out about it.
fn as_filed(hook: &Hook) -> Hook {
    Hook { missing: None, review: None, ..hook.clone() }
}

/// Where a file is changed when not here. Edit settings opens only the CLI's
/// settings file.
pub(super) fn by_hand(file: HookFile) -> &'static str {
    match file {
        HookFile::Settings | HookFile::Config => "Use Edit… on its page in Accounts to change it.",
        HookFile::Hooks => "Use another editor to change it.",
    }
}

/// A change was written: the entry it is now.
pub(super) struct Saved {
    pub to: Option<String>,
}

pub(super) struct Hooks {
    pub sources: Vec<Source>,
    /// A change on its way: one at a time.
    pub busy: Option<&'static str>,
    pub error: Option<String>,
    pub form: Option<Form>,
    pub asked: Option<Asked>,
    /// This PC and an environment, which is Linux, are not one platform: a
    /// command of one is not taken for one of the other.
    pub apart: bool,
}

impl EventEmitter<Saved> for Hooks {}

/// What did not happen to a hook whose account is gone.
fn undone(change: &Change) -> &'static str {
    if matches!(change, Change::Remove { .. }) { "removed" } else { "saved" }
}

impl Hooks {
    pub fn new() -> Hooks {
        Hooks { sources: Vec::new(), busy: None, error: None, form: None, asked: None, apart: cfg!(not(target_os = "linux")) }
    }

    pub fn entries(&self) -> Vec<Entry> {
        entries(&self.sources, |_, _| false)
    }

    /// Without what the Library's hooks have on their pages, in environments too.
    pub fn entries_beside(&self, shared: &SharedHooks) -> Vec<Entry> {
        let told = |owner: &Owner, name: &str| owner.env.as_deref().is_some_and(|env| shared.told_of(name, env, &owner.account.key()));
        entries(&self.sources, told)
    }

    pub fn loading(&self) -> bool {
        self.sources.iter().any(|s| s.reading)
    }

    pub fn source(&self, owner: &Owner) -> Option<&Source> {
        self.sources.iter().find(|s| s.owner == *owner)
    }

    pub fn source_at(&self, target: &Target, account: &AccountRef) -> Option<&Source> {
        self.sources.iter().find(|s| s.owner.is_at(target, account))
    }

    /// The accounts whose hooks are to be read: those there still keep what
    /// was read of them, and the form and the question on them stay.
    pub fn reconcile(&mut self, wanted: Vec<Owner>, cx: &mut Context<Self>) {
        let mut was = std::mem::take(&mut self.sources);
        if wanted.len() == was.len() && wanted.iter().zip(&was).all(|(a, b)| *a == b.owner && a.env == b.owner.env) {
            self.sources = was;
            return;
        }
        self.sources = wanted
            .into_iter()
            .map(|owner| match was.iter().position(|w| w.owner == owner) {
                Some(i) => Source { owner, ..was.remove(i) },
                None => {
                    Source { owner, id: None, folder: None, files: Vec::new(), read: false, reading: false, error: None, open_failed: None }
                }
            })
            .collect();
        self.follow_accounts();
        let unread: Vec<_> = self.sources.iter().filter(|s| !s.read && !s.reading).map(|s| s.owner.clone()).collect();
        for owner in unread {
            self.load(&owner, None, cx);
        }
        cx.notify();
    }

    /// The question and the form, on the accounts as they are now. A question
    /// whose account is gone ends. A form stays with what was typed, and goes
    /// on where its account comes back.
    fn follow_accounts(&mut self) {
        if let Some(asked) = self.asked.take_if(|a| !self.sources.iter().any(|s| s.owner == a.owner)) {
            self.error = Some(format!("{} is no longer here, so nothing was {}.", asked.owner.named(), undone(&asked.change)));
        }
        let Some(form) = &mut self.form else { return };
        if let Some(s) = self.sources.iter().find(|s| s.owner == form.owner) {
            form.owner = s.owner.clone();
            // Gone and back in between, it may be another folder of that name.
            form.follows |= s.id != form.id;
        } else if let Some(s) = self.sources.iter().find(|s| s.owner.is_at(form.owner.scope.target(), &form.owner.account)) {
            form.owner = s.owner.clone();
            form.follows = true;
        }
    }

    pub fn ready(&self) -> bool {
        self.busy.is_none() && self.asked.is_none()
    }

    pub fn can_reload(&self) -> bool {
        self.ready() && self.form.is_none() && !self.loading()
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.ready() && self.form.is_none() {
            self.error = None;
            for owner in self.sources.iter().map(|s| s.owner.clone()).collect::<Vec<_>>() {
                self.load(&owner, None, cx);
            }
        }
    }

    /// Opens an account's file in the editor the file viewer uses.
    pub fn open_file(&mut self, owner: &Owner, file: HookFile, cx: &mut Context<Self>) {
        let Some(s) = self.sources.iter_mut().find(|s| s.owner == *owner && s.opens()) else { return };
        let Some(folder) = &s.folder else { return };
        s.open_failed = None;
        let path = std::path::Path::new(folder).join(file.name());
        let answer = s.owner.scope.call(crate::host::cmd::OPEN_TEXT_FILE_EDITOR, json!({ "path": path.to_string_lossy() }));
        let owner = owner.clone();
        cx.spawn(async move |this, cx| {
            let Err(why) = answer.await else { return };
            let _ = this.update(cx, |v, cx| {
                if let Some(s) = v.sources.iter_mut().find(|s| s.owner == owner) {
                    s.open_failed = Some((file, why));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Reads an account's hooks again. `moved` is what to say of a change
    /// that found the file no longer as it was.
    fn load(&mut self, owner: &Owner, moved: Option<&'static str>, cx: &mut Context<Self>) {
        let Some(s) = self.sources.iter_mut().find(|s| s.owner == *owner) else { return };
        s.reading = true;
        let (owner, id) = (s.owner.clone(), s.id.clone());
        cx.spawn(async move |this, cx| {
            let result = async {
                let (host, account) = (&owner.scope, &owner.account);
                let args = json!({ "provider": account.provider, "name": account.name });
                let identity = ask::<Identity>(host, cmd::EDIT_ACCOUNT_IDENTITY, args).await?;
                if id.is_some_and(|id| id != identity.id) {
                    return Err("The account folder has changed. Open Library again.".into());
                }
                let args = json!({ "provider": account.provider, "name": account.name, "accountId": identity.id });
                Ok::<_, String>((identity, ask::<Vec<FileHooks>>(host, cmd::ACCOUNT_HOOKS, args).await?))
            }
            .await;
            let _ = this.update(cx, |v, cx| {
                let Some(s) = v.sources.iter_mut().find(|s| s.owner == owner) else { return };
                s.reading = false;
                match result {
                    Ok(_) if owner.scope.ensure_current().is_err() => {
                        s.files.clear();
                        s.error = Some("The session core has changed. Open Library again.".into());
                    }
                    Ok((identity, files)) => {
                        (s.id, s.folder) = (Some(identity.id), Some(identity.path));
                        s.open_failed = None;
                        s.files = files;
                        s.read = true;
                        s.error = None;
                        if let Some(moved) = moved {
                            v.error = Some(moved.into());
                        }
                        if v.form.as_ref().is_some_and(|f| f.owner == owner && (moved.is_some() || f.follows)) {
                            v.follow_file();
                        }
                    }
                    Err(e) => s.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The open form, on the file as it is now: with the same hook in the
    /// same place, what was typed can still be saved.
    fn follow_file(&mut self) {
        let Some(form) = &mut self.form else { return };
        let Some(source) = self.sources.iter().find(|s| s.owner == form.owner) else { return };
        form.follows = false;
        if form.id != source.id {
            form.lost = true;
            self.error = Some(format!("{} has another folder now, so this cannot be saved there.", form.owner.named()));
            return;
        }
        let Some(was) = &form.was else {
            match source.file_for_new() {
                Some(file) => (form.file, form.revision) = (file.file, file.revision.clone()),
                None => form.revision = None,
            }
            return;
        };
        let file = source.files.iter().find(|f| f.file == form.file);
        form.revision = file.and_then(|f| f.revision.clone());
        form.lost = !file.is_some_and(|f| f.hooks.iter().any(|h| as_filed(h) == as_filed(was)));
        if form.lost {
            self.error = Some("This hook changed on disk since you opened it. Go back to see it as it is now.".into());
        }
    }

    /// Why the account of the form cannot take it now, for as long as that is so.
    pub fn form_held(&self) -> Option<String> {
        let form = self.form.as_ref()?;
        let name = form.owner.named();
        let Some(source) = self.source(&form.owner) else {
            let way = if form.was.is_none() {
                " Choose another account, or copy the text before you close this."
            } else {
                " Copy the text before you close this."
            };
            return Some(format!("{name} is no longer here, so this cannot be saved.{way}"));
        };
        if form.follows {
            return Some(source.error.clone().unwrap_or_else(|| format!("Reading the hooks of {name} again…")));
        }
        (form.was.is_none() && !source.can_add()).then(|| format!("{name} takes no new hook now: {}.", self.no_room(source)))
    }

    /// Why an account takes no new hook, in a few words.
    pub fn no_room(&self, source: &Source) -> String {
        let broken = source.files.first().filter(|f| f.error.is_some());
        match broken {
            Some(f) => format!("{} cannot be read", f.file.name()),
            None if source.reading => "being read".into(),
            None => "its hooks cannot be read".into(),
        }
    }

    /// The accounts a new hook can go to in the form that is open.
    pub fn choices(&self) -> impl Iterator<Item = &Source> {
        let among = self.form.as_ref().and_then(|f| f.among.as_ref());
        self.sources.iter().filter(move |s| among.is_none_or(|among| among.contains(&s.owner)))
    }

    pub fn can_add(&self) -> bool {
        self.ready() && self.form.is_none() && self.sources.iter().any(Source::can_add)
    }

    /// The accounts that can get a hook the same in all it does, by the form
    /// for a new one; else why none can, in a few words.
    pub fn copy_to(&self, entry: &Entry) -> Result<Vec<Owner>, &'static str> {
        let Some(copy) = entry.copies.first() else { return Err("No account has it.") };
        let hook = &copy.hook;
        if hook.kind != "command" {
            return Err("Luna writes command hooks only.");
        }
        // The form's fields are one line each and drop a line break.
        if !hook.editable {
            return Err("Its text does not fit the form.");
        }
        if hook.others.is_some() || !hook.fields.is_empty() || hook.runs_key.is_some() {
            return Err("It has settings the form would leave out.");
        }
        let left = self.sources.iter().filter(|s| !entry.has(&s.owner)).collect::<Vec<_>>();
        if left.is_empty() {
            return Err("Every account has it.");
        }
        let able = left.into_iter().filter_map(|s| Some((s, s.file_for_new()?.file))).collect::<Vec<_>>();
        if able.is_empty() {
            return Err("No other account's file can take it now.");
        }
        let known = able.into_iter().filter(|(_, file)| file.events().contains(&hook.at.event.as_str())).collect::<Vec<_>>();
        if known.is_empty() {
            return Err("The other CLI has no such event.");
        }
        let near = |s: &Source| !self.apart || entry.copies.iter().any(|c| c.owner.env.is_none() == s.owner.env.is_none());
        let near = known.into_iter().filter(|(s, _)| near(s)).map(|(s, _)| s.owner.clone()).collect::<Vec<_>>();
        if near.is_empty() { Err("Its command is for another system.") } else { Ok(near) }
    }

    /// The form for a new hook, on `on` where that account can take one.
    pub fn add(&mut self, on: Option<(&Target, &AccountRef)>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_add() {
            return;
        }
        let asked = on.and_then(|(target, account)| self.source_at(target, account)).filter(|s| s.can_add());
        let Some(owner) = asked.or_else(|| self.sources.iter().find(|s| s.can_add())).map(|s| s.owner.clone()) else { return };
        let empty = Draft { event: String::new(), matcher: String::new(), command: String::new(), timeout: String::new() };
        self.open_new(&owner, None, empty, window, cx);
    }

    /// The form for a copy of `entry` on an account that has none yet.
    pub fn add_copy(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_add() {
            return;
        }
        let Ok(among) = self.copy_to(entry) else { return };
        let (owner, draft) = (among[0].clone(), draft_of(&entry.copies[0].hook));
        self.open_new(&owner, Some(among), draft, window, cx);
    }

    fn open_new(&mut self, owner: &Owner, among: Option<Vec<Owner>>, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let Some((file, revision)) = self.source(owner).and_then(Source::file_for_new).map(|f| (f.file, f.revision.clone())) else {
            return;
        };
        self.open_form(owner.clone(), file, revision, None, draft, window, cx);
        if let Some(form) = &mut self.form {
            form.among = among;
        }
    }

    /// Another account for the new hook in the form.
    pub fn form_account(&mut self, owner: &Owner, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let Some(source) = self.sources.iter().find(|s| s.owner == *owner) else { return };
        let Some((file, revision)) = source.file_for_new().map(|f| (f.file, f.revision.clone())) else { return };
        if let Some(form) = self.form.as_mut().filter(|f| f.was.is_none()) {
            if !file.events().contains(&form.event.as_str()) {
                form.event.clear();
            }
            (form.owner, form.id, form.file, form.revision) = (source.owner.clone(), source.id.clone(), file, revision);
            (form.lost, form.follows) = (false, false);
            self.error = None;
            cx.notify();
        }
    }

    pub fn set_event(&mut self, event: &str, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut().filter(|_| self.busy.is_none() && self.asked.is_none()) {
            form.event = event.to_owned();
            self.error = None;
            cx.notify();
        }
    }

    pub fn edit(&mut self, copy: Copy, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() || self.form.is_some() || !copy.hook.editable {
            return;
        }
        let draft = draft_of(&copy.hook);
        let revision = self.revision(&copy.owner, copy.file);
        self.open_form(copy.owner, copy.file, revision, Some(copy.hook), draft, window, cx);
    }

    fn revision(&self, owner: &Owner, file: HookFile) -> Option<String> {
        self.source(owner)?.files.iter().find(|f| f.file == file)?.revision.clone()
    }

    #[allow(clippy::too_many_arguments)]
    fn open_form(
        &mut self,
        owner: Owner,
        file: HookFile,
        revision: Option<String>,
        was: Option<Hook>,
        draft: Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut field = |text: String, hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text));
        let matcher = field(draft.matcher, "Every one. Or a matcher, such as Bash|Edit");
        let command = field(draft.command, "Command line");
        let timeout = field(draft.timeout, "Default");
        let subs = [&matcher, &command, &timeout].map(|f| {
            cx.subscribe(f, |v: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    v.error = None;
                    cx.notify();
                }
            })
        });
        command.update(cx, |f, cx| f.focus(window, cx));
        self.error = None;
        self.form = Some(Form {
            id: self.source(&owner).and_then(|s| s.id.clone()),
            owner,
            file,
            was,
            among: None,
            revision,
            event: draft.event,
            matcher,
            command,
            timeout,
            lost: false,
            follows: false,
            _subs: subs,
        });
        cx.notify();
    }

    /// Leaves the question, or else the form. Says whether there was one.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        if self.asked.take().is_some() {
            return true;
        }
        if self.busy.is_none() && self.form.take().is_some() {
            self.error = None;
            return true;
        }
        // While a change is on its way its form stays.
        self.form.is_some()
    }

    /// Closes the form, the person having let go of what is in it.
    pub fn drop_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.error = None;
        cx.notify();
    }

    pub fn can_save(&self, cx: &App) -> bool {
        self.ready()
            && self.form_held().is_none()
            && self
                .form
                .as_ref()
                .is_some_and(|f| !f.lost && !f.event.is_empty() && !f.command.read(cx).value().trim().is_empty() && f.changed(cx))
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        let Some(form) = &self.form else { return };
        let hook = form.draft(cx);
        let change = match &form.was {
            Some(was) => Change::Edit { at: was.at.clone(), hook },
            None => Change::Add { hook },
        };
        self.propose(
            Asked {
                owner: form.owner.clone(),
                id: form.id.clone(),
                file: form.file,
                revision: form.revision.clone(),
                change,
                removes: None,
                others: false,
                was: form.was.clone(),
                effects: Effects::default(),
            },
            cx,
        );
    }

    pub fn ask_remove(&mut self, copy: Copy, cx: &mut Context<Self>) {
        if self.ready() && self.form.is_none() && copy.hook.removable {
            let others = |e: &Entry| e.copies.contains(&copy) && e.copies.iter().any(|c| c.owner != copy.owner);
            let asked = Asked {
                revision: self.revision(&copy.owner, copy.file),
                others: self.entries().iter().any(others),
                id: self.source(&copy.owner).and_then(|s| s.id.clone()),
                owner: copy.owner.clone(),
                file: copy.file,
                change: Change::Remove { at: copy.hook.at.clone() },
                removes: Some(copy.hook.runs.clone()),
                was: None,
                effects: Effects::default(),
            };
            self.error = None;
            self.propose(asked, cx);
        }
    }

    /// Makes the change, or asks first: for a removal, and for one that does
    /// something to another hook. Codex alone keeps a hook's state by its place.
    fn propose(&mut self, mut asked: Asked, cx: &mut Context<Self>) {
        if self.source(&asked.owner).is_none() {
            return self.gone(&asked, cx);
        }
        if asked.owner.account.provider != Provider::Codex {
            return self.ask_or_write(asked, cx);
        }
        let answer = ask::<Outlook>(&asked.owner.scope, cmd::ACCOUNT_HOOK_EFFECTS, args(&asked));
        self.busy = Some("Checking the file...");
        self.error = None;
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = None;
                if v.source(&asked.owner).is_none() {
                    return v.gone(&asked, cx);
                }
                match result {
                    Ok(Outlook::Effects { effects }) => {
                        asked.effects = effects;
                        v.ask_or_write(asked, cx);
                    }
                    Ok(Outlook::Conflict { .. }) => v.load(&asked.owner, Some(moved(&asked.change)), cx),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Ends a change whose account went before anything was written.
    fn gone(&mut self, asked: &Asked, cx: &mut Context<Self>) {
        self.error = Some(format!("{} is no longer here, so nothing was {}.", asked.owner.named(), undone(&asked.change)));
        cx.notify();
    }

    fn ask_or_write(&mut self, asked: Asked, cx: &mut Context<Self>) {
        if asked.removes.is_none() && asked.effects == Effects::default() {
            self.write(asked, cx);
        } else {
            self.asked = Some(asked);
            cx.notify();
        }
    }

    pub fn agree(&mut self, cx: &mut Context<Self>) {
        if let Some(asked) = self.asked.take().filter(|_| self.busy.is_none()) {
            self.write(asked, cx);
        }
    }

    fn write(&mut self, asked: Asked, cx: &mut Context<Self>) {
        if self.source(&asked.owner).is_none() {
            return self.gone(&asked, cx);
        }
        let mut args = args(&asked);
        args["effects"] = json!(asked.effects);
        let answer = ask::<Written>(&asked.owner.scope, cmd::CHANGE_ACCOUNT_HOOK, args);
        self.busy = Some(SAVING);
        self.error = None;
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                v.busy = None;
                let (owner, name) = (&asked.owner, asked.owner.named());
                let here = v.source(owner).is_some();
                match result {
                    Ok(Written::Saved { durability_error, .. }) => {
                        v.form = None;
                        v.error = durability_error;
                        if here {
                            v.load(owner, None, cx);
                            let to = match &asked.change {
                                Change::Add { hook } | Change::Edit { hook, .. } => Some(key_of(&made(asked.was.as_ref(), hook), owner)),
                                Change::Remove { .. } => None,
                            };
                            cx.emit(Saved { to });
                        } else {
                            v.error = Some(format!("The change was made on {name}, which is no longer here."));
                        }
                    }
                    // The answer of a core that went may be lost, not the change.
                    Err(_) if !here => {
                        v.error = Some(format!(
                            "{name} went away before it answered, so Luna cannot tell whether the change was made. Check its hooks once it is back."
                        ));
                    }
                    _ if !here => return v.gone(&asked, cx),
                    Ok(Written::Conflict { .. }) => v.load(owner, Some(moved(&asked.change)), cx),
                    Ok(Written::Invalid { .. }) => v.error = Some("The change was refused. Edit the file itself.".into()),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn args(asked: &Asked) -> serde_json::Value {
    json!({
        "provider": asked.owner.account.provider, "name": asked.owner.account.name, "accountId": asked.id,
        "file": asked.file, "revision": asked.revision, "change": asked.change,
    })
}

/// The question's text: what goes, then what the lines below it are about.
pub(super) fn asked_text(asked: &Asked) -> String {
    let mut lines = Vec::new();
    if let Some(runs) = &asked.removes {
        lines.push(format!("This takes the hook on {} out of {}.", brief(event_of(&asked.change), 40), asked.file.name()));
        if !runs.is_empty() {
            lines.push(format!("It has: {}", told(runs, 400)));
        }
        let keep = if asked.others { "The other accounts keep theirs. " } else { "" };
        lines.push(format!("{keep}The script itself stays where it is."));
    }
    let hooks = &asked.effects.hooks;
    if hooks.iter().any(|effect| !effect.own) {
        lines.push("Codex keeps what you approved or turned off by a hook's place, and this changes places:".into());
    } else if !hooks.is_empty() {
        lines.push("Codex keeps what you approved or turned off by a hook's place, and has kept something for this one:".into());
    }
    lines.join("\n")
}

/// What happens to each hook, in the order the core gives them.
pub(super) fn effect_lines(effects: &Effects) -> Vec<String> {
    let line = |effect: &Effect| {
        let who = match (effect.own, effect.runs.as_str()) {
            (true, _) => "This hook".into(),
            (false, "") => format!("A hook on {}", brief(&effect.event, 40)),
            (false, runs) => told(runs, 240),
        };
        let fate = match effect.fate {
            Fate::Off => "will be turned off",
            Fate::On => "is turned off and will run again",
            Fate::OnNeedsReview => "is no longer turned off and needs your review",
            Fate::NeedsReview => "needs your review again",
            Fate::Approved if effect.own => "runs at once, without a review: Codex already trusts it there",
            Fate::Approved => "will count as approved and run",
        };
        format!("• {who} – {fate}")
    };
    effects.hooks.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every event either CLI has is said in words: none is left to its name.
    #[test]
    fn every_event_of_both_clis_is_said_in_words() {
        use crate::account_hooks::{CLAUDE_EVENTS, CODEX_EVENTS};
        let mut said = std::collections::BTreeMap::new();
        for event in CLAUDE_EVENTS.iter().chain(&CODEX_EVENTS) {
            let when = event_when(event);
            assert!(!when.contains(event) && !when.starts_with("on "), "{event}: {when}");
            assert!(["before ", "after ", "when ", "while "].iter().any(|word| when.starts_with(word)), "{event}: {when}");
            assert!(said.insert(when.clone(), event).is_none_or(|other| other == event), "{event}: {when} is another's too");
        }
        assert!(WHEN.iter().all(|(event, _)| CLAUDE_EVENTS.contains(event) || CODEX_EVENTS.contains(event)));
        assert_eq!(event_when("Newer"), "on Newer");
    }

    #[test]
    fn a_hook_is_named_by_its_script_its_host_or_its_first_word() {
        for (kind, runs, name) in [
            ("command", "python3 C:\\Users\\me\\hooks\\check_command.py --strict", "check_command.py"),
            ("command", "pwsh -NoProfile -File \"C:\\hooks\\notify.ps1\"", "notify.ps1"),
            ("command", "bash ~/hooks/check_paths.sh", "check_paths.sh"),
            ("command", "\"C:\\tools\\say.exe\" done", "say.exe"),
            ("command", "notify-send \"Codex is done\"", "notify-send"),
            ("command", "cmd /c echo ran>>E:\\logs\\marker.log", "cmd"),
            ("command", "cmd /c \"C:\\hooks\\note.cmd\" > \"C:\\my logs\\out.log\" 2>&1", "note.cmd"),
            ("command", "jq -r .tool < in.json | node check.js", "check.js"),
            ("http", "https://hooks.example.com/tools", "hooks.example.com"),
            ("prompt", "", "prompt"),
        ] {
            assert_eq!(name_of(kind, runs), name, "{runs}");
        }
    }

    /// Whatever its length, what tells one command from the next is there.
    #[test]
    fn a_long_command_keeps_its_script_in_a_question() {
        let deep = "very-long-folder-name/".repeat(20);
        let effect = |runs: String| Effect { event: "Stop".into(), runs, own: false, fate: Fate::NeedsReview };
        for after in [String::new(), format!(" --log {deep}out --name {deep}")] {
            let command = |script: &str| effect(format!("pwsh -NoProfile -File E:/{deep}{script}{after}"));
            let lines = effect_lines(&Effects { hooks: ["one.ps1", "two.ps1"].map(command).to_vec() });
            assert!(lines[0].contains("one.ps1") && lines[1].contains("two.ps1"), "{lines:?}");
        }
        assert_eq!(told("echo done", 60), "echo done");
        // Nor does one the core has shortened lose it to a tighter line.
        let long = format!("pwsh -NoProfile -File E:/{deep}three.ps1 --log {deep}out");
        let core = shortened(&long, &name_of("command", &long), 200);
        assert_eq!((core.chars().count(), told(&core, 100).chars().count()), (200, 100), "{core}");
        assert!(told(&core, 100).contains("…three.ps1…"), "{}", told(&core, 100));
    }
}
