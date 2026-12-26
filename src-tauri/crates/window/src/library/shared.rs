//! The Library's own hooks: a script kept once, approved by the person and
//! laid into the accounts they tick (docs/adr/0049). The core holds what is
//! approved and where it stands (src/library/hooks); this asks for it, sends
//! the person's choices one at a time, and puts it in words. A hook and its
//! script are text of a file, shown escaped and never run here.

use super::gets::{Mark, Say, cap, list};
use super::hooks::event_when;
use crate::account_hooks::{CLAUDE_EVENTS, CODEX_EVENTS, Effects, HookFile, Place};
use crate::accounts::Identity;
use crate::dialogs::keys::Keys;
use crate::host::Attachment;
use crate::kit::text::{SPACES, show, show_to, visible};
use crate::kit::{End, Tone, end_seen};
use crate::line_diff;
use crate::panels::{Provider, ask, cmd};
use crate::shared_hooks::{
    Choice, Command, Covered, Folder, Form, Interpreter, Listing, Named, Note, Now, On, OtherOwn, Picked, Program, Replaced, Shared,
    SharedHook, Standing, View, Was,
};
use gpui::{App, AppContext, Context, Entity, EventEmitter, ScrollHandle, Subscription, Window};
use gpui_component::input::{EditorState, InputEvent, InputState};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::Duration;

mod away;
pub(super) use away::{place_note, row_key, runs_away, told_away};

/// How long the approval is up before it takes a yes: the second click of a
/// double click on what opened it approves nothing.
const ARM: Duration = Duration::from_millis(500);

/// What an account's key is of.
pub(super) fn provider_of(key: &str) -> Provider {
    if key.starts_with("codex/") { Provider::Codex } else { Provider::Claude }
}

pub(super) fn has_event(provider: Provider, event: &str) -> bool {
    match provider {
        Provider::Claude => CLAUDE_EVENTS.contains(&event),
        Provider::Codex => CODEX_EVENTS.contains(&event),
    }
}

/// Every event a hook may have, and the one CLI that has it, where the other
/// has not.
pub(super) fn events() -> impl Iterator<Item = (&'static str, Option<Provider>)> {
    let claude = CLAUDE_EVENTS.iter().map(|e| (*e, (!CODEX_EVENTS.contains(e)).then_some(Provider::Claude)));
    let codex = CODEX_EVENTS.iter().filter(|e| !CLAUDE_EVENTS.contains(e)).map(|e| (*e, Some(Provider::Codex)));
    claude.chain(codex)
}

/// When it runs, said of a script: each time, by the CLI itself.
fn each_time(event: &str, matcher: &str) -> String {
    let shell = |name: &str| matches!(name, "Bash" | "PowerShell" | "Monitor");
    let call = if !matcher.is_empty() && matcher.split('|').all(shell) { "command" } else { "tool call" };
    match event {
        "PreToolUse" => format!("before each {call}"),
        "PostToolUse" => format!("after each {call}"),
        _ => event_when(event),
    }
}

/// What a hook is, to someone who has never had one, made from this one.
pub(super) fn what_it_is(event: &str, matcher: &str) -> String {
    let when = each_time(event, matcher);
    match (has_event(Provider::Claude, event), has_event(Provider::Codex, event)) {
        (true, true) => format!("A script Claude Code and Codex run by themselves, outside their sandbox, {when}."),
        (false, true) => format!("A script Codex runs by itself, outside its sandbox, {when}."),
        _ => format!("A script Claude Code runs by itself, outside its sandbox, {when}."),
    }
}

fn when(say: Say, event: &str, matcher: &str) -> Say {
    let say = say.plain(" ").strong(event_when(event));
    if matcher.is_empty() { say } else { say.plain(", only for ").strong(visible(matcher)) }
}

/// What the yes makes of it.
pub(super) fn will_run(form: &Form, view: &View) -> Say {
    if view.program.is_none() {
        let why = format!(": Luna finds no {} on this PC.", form.interpreter.name());
        return Say::default().strong("Runs nowhere").plain(why);
    }
    let on: Vec<_> = view.covers.iter().filter(|c| comes(c)).map(|c| c.account.clone()).collect();
    let codex = |key: &String| provider_of(key) == Provider::Codex;
    let unasked = match view.codex_asks && on.iter().any(codex) {
        false => ", without asking.",
        true if on.iter().all(codex) => ", once Codex has asked you about it.",
        true => ", without asking in Claude Code.",
    };
    let say = match (on.is_empty(), view.covers.is_empty()) {
        (false, _) => Say::default().plain("Will run on ").strong(list(&on)),
        (true, true) => Say::default().strong("Runs nowhere").plain(" until you tick an account. Then it runs"),
        (true, false) if view.covers.iter().all(|c| c.environment.is_some()) => {
            Say::default().strong("Will run on no account of this PC").plain(". Where it does, it runs")
        }
        (true, false) => Say::default().strong("Will run on no account now").plain(". Where it does later, it runs"),
    };
    when(say, &form.event, &form.matcher).plain(unasked)
}

/// Whether the yes brings the hook to the account at once.
fn comes(c: &Covered) -> bool {
    matches!(c.standing, Some(Standing::Runs | Standing::Asks { .. } | Standing::Waits { out: None, .. }))
}

/// What the yes comes to in the accounts it covers and does not just run on:
/// each by its name, one that is away among them.
pub(super) fn not_just_runs(covers: &[Covered]) -> Vec<String> {
    let told = |c: &Covered| {
        let on = visible(&c.account);
        let because = |why: &str| visible(why.trim_end_matches('.'));
        Some(match c.standing.as_ref()? {
            Standing::Runs | Standing::Asks { .. } | Standing::Waits { out: None, .. } => return None,
            Standing::Away { there: false } => format!("{on} is not here now. It gets this once it is back."),
            Standing::Away { there: true } => {
                format!("{on} is not here now. It gets this once it is back, and until then keeps what it has.")
            }
            Standing::Never { why, now: Now::Runs } => format!("Not on {on} now: {}. The version before goes on there.", because(why)),
            Standing::Never { why, .. } | Standing::Waits { out: Some(why), .. } => format!("Not on {on}: {}.", because(why)),
            Standing::Own { why } => format!("Not on {on}: it keeps its own hook with this script, since {}.", because(why)),
            Standing::Changed { .. } => format!("Not on {on} yet: its entry was changed by hand. You settle that on the hook's page."),
            Standing::Moves { .. } => {
                format!("Not on {on} yet: Codex would change its mind about other hooks there. You settle that on the hook's page.")
            }
            Standing::AllOff => format!("Not on {on} while all its hooks are turned off."),
            Standing::Off => format!("Not on {on} while it is turned off in Codex."),
            Standing::NotLoaded { why } => format!("Not on {on}: Codex does not load its file, since {}.", because(why)),
            Standing::Failed { why } => format!("Not on {on} now: {}.", because(why)),
        })
    };
    let beside = |c: &Covered| {
        let hooks = c.beside.iter().map(|n| format!("{}: {}", event_when(&n.at.event), super::hooks::brief(&n.runs, 200)));
        let hooks = hooks.collect::<Vec<_>>().join("; ");
        (!hooks.is_empty())
            .then(|| format!("{} has the script in another hook too, which stays and runs beside this one: {hooks}.", visible(&c.account)))
    };
    covers.iter().flat_map(|c| told(c).into_iter().chain(beside(c))).collect()
}

/// What a deletion does in each account, those that are away and those that
/// wait for the person included.
pub(super) fn takes_out(covers: &[Covered]) -> Vec<String> {
    let named = |of: &dyn Fn(&Standing) -> bool| {
        covers.iter().filter(|c| c.standing.as_ref().is_some_and(of)).map(|c| c.account.clone()).collect::<Vec<_>>()
    };
    let now = named(&|s| matches!(s, Standing::Waits { .. }));
    let away = named(&|s| matches!(s, Standing::Away { there: true }));
    let waits = named(&|s| matches!(s, Standing::Changed { .. } | Standing::Moves { .. }));
    let failed = named(&|s| matches!(s, Standing::Failed { .. }));
    let codex: Vec<_> = now.iter().filter(|key| provider_of(key) == Provider::Codex).cloned().collect();
    let mut lines = Vec::new();
    let mut say = |on: &[String], line: &dyn Fn(String) -> String| {
        if !on.is_empty() {
            lines.push(line(visible(&list(on))));
        }
    };
    say(&now, &|on| format!("It is taken out of {on} at once."));
    say(&codex, &|on| format!("Codex sessions that already run on {on} keep it until they end."));
    say(&waits, &|on| format!("On {on} an entry stays until you settle it on the hook's page, which goes on being listed."));
    say(&away, &|on| {
        format!("{on}: not here now. The hook stays there and goes on running until the account is back and Luna takes it out.")
    });
    say(&failed, &|on| format!("{on}: its settings cannot be read or changed now, so the hook stays there until they can."));
    lines.extend(away::takes_out_away(covers));
    if lines.is_empty() {
        lines.push("It is in no account.".into());
    }
    lines
}

/// What the yes changes of the version before, by the names the view has it
/// under. None: there was none, or it cannot be read.
pub(super) fn changes(form: &Form, view: &View) -> Option<Vec<&'static str>> {
    let was = view.approved.as_ref()?;
    let old = was.form.as_ref()?;
    let all = [
        ("When", old.event != form.event),
        ("Only for", old.matcher != form.matcher),
        ("Timeout", old.timeout != form.timeout),
        ("Runs with", old.interpreter != form.interpreter || Some(&was.program) != view.program.as_ref()),
        ("the command for Claude Code", !same_command(was, &was.claude, view, &view.claude)),
        ("the command for Codex", !same_command(was, &was.codex, view, &view.codex)),
        ("the script", old.text != form.text),
    ];
    Some(all.into_iter().filter(|(_, changed)| *changed).map(|(name, _)| name).collect())
}

/// Whether a command is as before, but for the folder of its version.
pub(super) fn same_command(was: &Was, old: &Command, view: &View, new: &Command) -> bool {
    let words: Vec<_> = old.words.iter().map(|word| word.replace(&was.digest, &view.digest)).collect();
    words == new.words && old.problem == new.problem
}

/// What of a script's text no line shows: how its lines end.
pub(super) fn ends_text(before: &str, text: &str) -> Vec<String> {
    let ends = |text: &str| {
        let all = text.matches('\n').count();
        match text.matches("\r\n").count() {
            0 => "LF",
            n if n == all => "CRLF",
            _ => "LF and CRLF",
        }
    };
    let mut out = Vec::new();
    let lines = |text: &str| text.contains('\n');
    if lines(before) && lines(text) && ends(before) != ends(text) {
        out.push(format!("Its line endings change from {} to {}.", ends(before), ends(text)));
    }
    match (before.ends_with('\n'), text.ends_with('\n')) {
        (true, false) => out.push("The line break at its end goes.".into()),
        (false, true) => out.push("A line break is added at its end.".into()),
        _ => {}
    }
    out
}

/// Whose own hook gives way to Luna's, and what becomes of its script.
pub(super) fn takes_over(source: &str, accounts: &[String]) -> String {
    let copy = format!("Luna runs its own copy: later edits to {} change nothing.", visible(source));
    match accounts {
        [] => copy,
        some => format!("Luna's hook replaces the one in {}. {copy}", list(some)),
    }
}

pub(super) fn note_text(note: Note, form: &Form) -> String {
    let program = form.interpreter.name();
    match note {
        Note::GitShell => format!("{program} is the one that came with Git, not WSL's."),
        Note::ReadsBesideIt => {
            "The script names its own folder. Luna runs a copy with nothing beside it, so it does not find files it keeps there.".into()
        }
        Note::CodexNoMatcher => "Codex ignores Only for on this event: it runs the hook every time.".into(),
        Note::CodexShell => "In Codex, Bash is its shell tool.".into(),
        Note::CodexEdits => "Codex edits files with apply_patch. Edit and Write take it in, and the script is told that name.".into(),
        Note::CodexNoTool => "No tool of Codex goes by a name in Only for, so it may never run there.".into(),
        Note::CodexShort => "Codex stops the hook after 3 seconds on this event.".into(),
    }
}

/// A command as the CLI gets it, a word with a space in quotes.
pub(super) fn spelled(words: &[String]) -> String {
    // Codex's is one line already, for a shell to read.
    if let [line] = words {
        return show(line);
    }
    let word = |w: &String| if w.is_empty() || w.contains(' ') { format!("\"{}\"", show(w)) } else { show(w) };
    words.iter().map(word).collect::<Vec<_>>().join(" ")
}

/// What runs now is told apart from what is to run by these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Both,
    Gone,
    New,
}

/// Lines of a script that are drawn as one text, and the numbers beside them.
/// Only a script's own line has a number: what a long one goes on with has
/// none, so nothing in a script can pass for another line of it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Block {
    pub side: Side,
    pub numbers: String,
    pub text: String,
    /// Luna's words for a run of blank lines.
    pub told: bool,
}

pub(super) type Lines = Vec<Block>;

/// A line up to this long never wraps, so it can share a text with others.
const SHORT: usize = 40;
/// More blank lines than these in a row are counted: they could push what
/// follows out of sight.
const BLANKS: usize = 3;
/// What a tab is drawn as.
const TAB: usize = 4;

/// A line of a script as it is, but for what shows as nothing. A tab that
/// indents the line is drawn as the room it takes; one further on is spelled
/// out, as spaces there may be another word or pattern. A long gap is said as
/// what it is made of.
fn script_line(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while !rest.is_empty() {
        let end = rest.find([' ', '\t']).unwrap_or(rest.len());
        out.push_str(&show_to(rest, end));
        let gap = &rest[end..];
        let (gap, after) = gap.split_at(gap.find(|c| !matches!(c, ' ' | '\t')).unwrap_or(gap.len()));
        let tabs = gap.matches('\t').count();
        let spaces = gap.len() - tabs;
        let indents = rest.len() == line.len() && end == 0;
        match spaces + tabs * TAB {
            wide if wide <= SPACES && tabs > 0 && !indents => out.push_str(&show(gap)),
            wide if wide <= SPACES => out.extend(std::iter::repeat_n(' ', wide)),
            _ if tabs == 0 => out.push_str(&format!("[{spaces} spaces]")),
            _ if spaces == 0 => out.push_str(&format!("[{tabs} tabs]")),
            _ => out.push_str(&format!("[{tabs} tabs and {spaces} spaces]")),
        }
        rest = after;
    }
    out
}

/// Puts the lines, each with its number where it is one of the new script's,
/// into blocks.
fn blocks(lines: &[(Side, Option<usize>, &str)], marks: bool) -> Lines {
    let width = lines.iter().filter_map(|(_, n, _)| *n).max().unwrap_or(1).to_string().len();
    let gutter = |side: Side, n: Option<usize>| {
        let n = n.map(|n| n.to_string()).unwrap_or_default();
        let mark = match side {
            _ if !marks => "",
            Side::Both => "  ",
            Side::Gone => "− ",
            Side::New => "+ ",
        };
        format!("{mark}{n:>width$}")
    };
    let blank = |line: &str| line.bytes().all(|b| matches!(b, b' ' | b'\t'));
    let mut out: Lines = Vec::new();
    let mut open = false;
    let mut rest = lines;
    while let Some(&(side, n, line)) = rest.first() {
        let run = rest.iter().take_while(|(s, _, line)| *s == side && blank(line)).count();
        if run > BLANKS {
            out.push(Block { side, numbers: gutter(side, n), text: format!("{run} blank lines"), told: true });
            (open, rest) = (false, &rest[run..]);
            continue;
        }
        let text = script_line(line);
        let short = text.is_ascii() && text.len() <= SHORT;
        match out.last_mut().filter(|last| open && short && last.side == side) {
            Some(last) => {
                last.numbers.push_str(&format!("\n{}", gutter(side, n)));
                last.text.push_str(&format!("\n{text}"));
            }
            None => out.push(Block { side, numbers: gutter(side, n), text, told: false }),
        }
        (open, rest) = (short, &rest[1..]);
    }
    out
}

fn split(text: &str) -> Vec<&str> {
    let mut lines: Vec<_> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    // Windows' line ends are no news where every line has one.
    if !lines.is_empty() && lines.iter().all(|l| l.ends_with('\r')) {
        lines.iter_mut().for_each(|l| *l = &l[..l.len() - 1]);
    }
    lines
}

/// `text` with what changed since `before`; without one, it alone.
pub(super) fn script_lines(before: Option<&str>, text: &str) -> Lines {
    let new = split(text);
    let old = before.map(split);
    let mut out = Vec::new();
    let mut number = 0;
    let mut push = |side: Side, line| {
        number += usize::from(side != Side::Gone);
        out.push((side, (side != Side::Gone).then_some(number), line));
    };
    let Some(old) = old else {
        new.iter().for_each(|line| push(Side::Both, *line));
        return blocks(&out, false);
    };
    let mut at = 0;
    for change in line_diff::changes(&old, &new, &mut line_diff::STEPS.clone()) {
        new[at..change.new.start].iter().for_each(|line| push(Side::Both, *line));
        old[change.old].iter().for_each(|line| push(Side::Gone, *line));
        new[change.new.clone()].iter().for_each(|line| push(Side::New, *line));
        at = change.new.end;
    }
    new[at..].iter().for_each(|line| push(Side::Both, *line));
    blocks(&out, true)
}

/// What a row offers besides its tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    /// The tick sent again, as it is.
    Again(&'static str),
    PutBack,
    Keep(&'static str),
    Apply(&'static str),
}

/// How a hook stands on an account, in a word or a few, and what more there
/// is to say.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Told {
    pub word: String,
    /// None: nothing to put right.
    pub tone: Option<Tone>,
    pub runs: bool,
    pub notes: Vec<String>,
    pub ways: Vec<Way>,
}

const OUT_SOON: &str = "Luna takes it out before the next session.";

fn still(now: Now) -> &'static str {
    if now == Now::Runs { "Still runs there" } else { "Still there" }
}

impl On {
    /// The CLI runs an entry that is to change or to go.
    fn runs_before(&self) -> bool {
        let (Standing::Waits { now, .. } | Standing::Moves { now, .. } | Standing::Never { now, .. }) = &self.standing else {
            return false;
        };
        *now == Now::Runs
    }

    fn away(&self) -> bool {
        matches!(self.standing, Standing::Away { .. })
    }

    /// What runs there now, as far as Luna can tell.
    fn does(&self) -> Does {
        match &self.standing {
            // Off, with the entry still to go.
            Standing::Runs if !self.ticked => Does::Before,
            Standing::Runs => Does::Runs,
            _ if self.runs_before() => Does::Before,
            Standing::Changed { named, .. } if !named.is_empty() => Does::ByHand,
            Standing::Own { .. } => Does::Own,
            // One that is off is listed only for the entry it still has.
            Standing::Away { there } if *there || !self.ticked => Does::Away,
            Standing::Failed { .. } => Does::Unknown,
            _ => Does::Nothing,
        }
    }
}

/// What an account that a hook is on, or was, runs of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    Nothing,
    /// The approved version.
    Runs,
    /// An entry of Luna's that is to change or to go.
    Before,
    /// An entry the person changed.
    ByHand,
    /// A hook of the account's own with the same script.
    Own,
    /// It is not here, and goes on with the entry it has.
    Away,
    /// Its settings cannot be read or changed, so an entry may still run.
    Unknown,
}

/// `SharedHook::told` has what the hook itself adds.
fn told(on: &On) -> Told {
    let codex = provider_of(&on.account) == Provider::Codex;
    let say = |word: &str, tone, notes: Vec<String>, ways: Vec<Way>| Told { word: word.into(), tone, runs: false, notes, ways };
    let trouble = Some(Tone::Trouble);
    let look = Some(Tone::Attention);
    match &on.standing {
        Standing::Runs if codex => Told {
            runs: true,
            ..say("Runs in sessions Luna starts", None, vec!["In others Codex asks once: type /hooks there.".into()], vec![])
        },
        Standing::Runs => Told { runs: true, ..say("Runs", None, vec![], vec![]) },
        Standing::Asks { why } => {
            let notes = vec![format!("{}. Type /hooks in a Codex session to approve it there.", cap(&visible(why)))];
            say("Codex asks", look, notes, vec![])
        }
        Standing::Off => say("Off in Codex", None, vec!["Type /hooks in a Codex session to turn it on again.".into()], vec![]),
        Standing::AllOff if codex => {
            say("All hooks turned off", look, vec!["hooks is off under [features] in its config.toml.".into()], vec![])
        }
        Standing::AllOff => say("All hooks turned off", look, vec!["disableAllHooks is on in its settings.json.".into()], vec![]),
        Standing::NotLoaded { why } => say("Codex does not load this file", trouble, vec![format!("{}.", cap(&visible(why)))], vec![]),
        Standing::Waits { out: Some(why), .. } => {
            let notes = vec![format!("{}.", cap(visible(why).trim_end_matches('.'))), OUT_SOON.into()];
            say("Still there", trouble, notes, vec![Way::Again("Take it out now")])
        }
        Standing::Waits { now, .. } if on.ticked => {
            let word = match now {
                Now::Nothing => "Not there yet",
                Now::Entry => "Not updated yet",
                Now::Runs => "Runs the version before",
            };
            let note = "Luna writes it before a session starts there, once no other runs on the account.";
            let note = if *now == Now::Nothing { note.to_owned() } else { note.replace(" it ", " the new version ") };
            say(word, None, vec![note], vec![Way::Again("Write it now")])
        }
        Standing::Waits { now, .. } => say(still(*now), None, vec![OUT_SOON.into()], vec![Way::Again("Take it out now")]),
        Standing::Away { there } => {
            let note = match (on.ticked, there) {
                (true, true) => "As far as Luna knows it has the hook, which goes on as it was when the account was last here.",
                (true, false) => "Luna writes the hook there once the account is back.",
                (false, _) => "The hook is still in it, and goes on running there. Luna takes it out once the account is back.",
            };
            let ways = if *there { vec![Way::Apply("Forget it…")] } else { vec![] };
            say("Not here now", if on.ticked { None } else { look }, vec![note.into()], ways)
        }
        Standing::Never { why, now: Now::Runs } => {
            let notes = vec![format!("The new version waits: {}.", visible(why.trim_end_matches('.')))];
            say("Runs the version before", look, notes, vec![])
        }
        Standing::Never { why, .. } => {
            say("Does not run", if on.ticked { trouble } else { None }, vec![format!("{}.", cap(&visible(why)))], vec![])
        }
        Standing::Changed { file, named, .. } => {
            let gone = named.is_empty();
            let mut notes = vec![match gone {
                true => format!("{} no longer has the entry Luna wrote.", file.name()),
                false => format!("{} no longer has the entry as Luna wrote it. What runs the script now:", file.name()),
            }];
            notes.extend(named.iter().map(|n| format!("• {}: {}", visible(&n.at.event), super::hooks::brief(&n.runs, 400))));
            say("Changed by hand", trouble, notes, vec![Way::PutBack, Way::Keep(if gone { "Leave it out" } else { "Keep as its own" })])
        }
        Standing::Moves { update: true, now, .. } => {
            let until = match now {
                Now::Nothing => "",
                Now::Entry => " The one before is still in the file.",
                Now::Runs => " The one before runs until then.",
            };
            let note = format!("Codex would change its mind about other hooks of the account, so the new version waits.{until}");
            say("Waits for you", look, vec![note], vec![Way::Apply("Update…")])
        }
        Standing::Moves { now, .. } => {
            let runs = if *now == Now::Runs { " and runs" } else { "" };
            let note = format!("Codex would change its mind about other hooks of the account, so it is still there{runs}.");
            say("Waits for you", look, vec![note], vec![Way::Apply("Take it out…")])
        }
        Standing::Own { why } => {
            say("Keeps its own", look, vec![format!("The account has a hook with this script already, and {}.", visible(why))], vec![])
        }
        Standing::Failed { why } => {
            say("Not done", trouble, vec![format!("{}.", cap(visible(why).trim_end_matches('.')))], vec![Way::Again("Try again")])
        }
    }
}

impl SharedHook {
    pub(super) fn on(&self, account: &str) -> Option<&On> {
        self.accounts.iter().find(|on| on.account == account)
    }

    /// Why the approved version runs nowhere at all, in a few words.
    fn stopped(&self) -> Option<String> {
        let a = self.approved.as_ref()?;
        if a.broken.is_some() {
            return Some("its approved copy was changed".into());
        }
        matches!(a.stands, Program::Gone { .. }).then(|| format!("{} is missing", program_name(&a.program)))
    }

    /// How it stands on an account, for its row: an entry that is in place
    /// runs nothing while the hook itself cannot run.
    pub(super) fn told(&self, on: &On) -> Told {
        let told = told(on);
        match self.stopped() {
            Some(why) if told.runs => {
                Told { word: "Does not run".into(), tone: Some(Tone::Trouble), runs: false, notes: vec![format!("{}.", cap(&why))], ..told }
            }
            _ => told,
        }
    }

    /// Where it runs, first what still does though it is to change or to go,
    /// then what keeps the version ticked from running. "Runs nowhere" is said
    /// only where nothing of it runs in any account, as far as Luna can tell.
    pub(super) fn sentence(&self) -> Say {
        let named = |on: &dyn Fn(&On) -> bool| self.accounts.iter().filter(|a| on(a)).map(|a| a.account.clone()).collect::<Vec<_>>();
        let left = named(&|on| !on.ticked && on.does() == Does::Before);
        let by_hand = named(&|on| on.does() == Does::ByHand);
        let own = named(&|on| on.does() == Does::Own);
        let goes_on = named(&|on| !on.ticked && on.does() == Does::Away);
        let there = named(&|on| !on.ticked && matches!(on.does(), Does::Nothing | Does::Unknown));
        // What else runs of it, each a sentence.
        let beside = |mut say: Say| {
            let mut told = |on: &[String], before: &str, after: &str| {
                if !on.is_empty() {
                    let lead = if say.text.is_empty() { "" } else { " " };
                    say = std::mem::take(&mut say).plain(format!("{lead}{before}")).strong(list(on)).plain(after);
                }
            };
            told(&by_hand, "An entry changed by hand still runs the script on ", ": see below.");
            told(&own, "The script runs from the account's own hook on ", ": see below.");
            say
        };
        let and_still = |mut say: Say| {
            if !goes_on.is_empty() {
                let not_here = if goes_on.len() == 1 { ", which is not here now." } else { ", which are not here now." };
                say = say.plain(" It goes on running on ").strong(list(&goes_on)).plain(not_here);
            }
            if there.is_empty() { say } else { say.plain(" It is still in ").strong(list(&there)).plain(".") }
        };
        let Some(approved) = &self.approved else {
            if !self.deleted {
                return Say::default().strong("Runs nowhere").plain(": it is in the Library's folder, and you have not let it run.");
            }
            let say = Say::default().strong("Deleted");
            let runs = !(left.is_empty() && by_hand.is_empty() && own.is_empty() && goes_on.is_empty());
            return match (left.is_empty(), runs) {
                (true, false) => say.plain(", and still in ").strong(list(&there)).plain("."),
                (true, true) => and_still(beside(say.plain(" from the Library."))),
                (false, _) => and_still(beside(say.plain(", but it still runs on ").strong(list(&left)).plain("."))),
            };
        };
        let (event, matcher) = approved.form.as_ref().map_or(("", ""), |f| (&f.event, &f.matcher));
        let runs_when = |say: Say| if event.is_empty() { say } else { when(say, event, matcher) };
        let stopped = self.stopped();
        let ticked = named(&|on| on.ticked);
        let runs = if stopped.is_some() { vec![] } else { named(&|on| on.does() == Does::Runs) };
        let before = named(&|on| on.ticked && on.does() == Does::Before);
        let away = named(&|on| on.ticked && on.away());
        let not = named(&|on| on.ticked && matches!(on.does(), Does::Nothing | Does::Unknown) && !on.away());

        let mut say = Say::default();
        if !runs.is_empty() {
            say = runs_when(say.plain("Runs on ").strong(list(&runs))).plain(", without asking.");
        }
        if !before.is_empty() {
            let lead = if runs.is_empty() { "" } else { " " };
            say = say.plain(lead).strong("The version before").plain(" still runs on ").strong(list(&before)).plain(".");
        }
        if !left.is_empty() {
            let lead = if runs.is_empty() && before.is_empty() { "" } else { " " };
            say = say.plain(lead).plain("It still runs on ").strong(list(&left)).plain(", where it is no longer ticked.");
        }
        say = beside(say);

        // Of this PC alone, where environments have it too: they are told of
        // after it. And of the accounts Luna can tell of.
        let has = |does: Does| self.accounts.iter().any(|on| on.does() == does);
        let (unknown, not_here) = (has(Does::Unknown), has(Does::Away) || !away.is_empty());
        let nowhere = match (self.away.is_empty(), unknown, not_here) {
            (true, true, _) => "nowhere that Luna knows of",
            (true, false, true) => "on no account here",
            (true, false, false) => "nowhere",
            (false, true, _) => "on no account of this PC that Luna knows of",
            (false, false, true) => "on no account of this PC that is here",
            (false, false, false) => "on no account of this PC",
        };
        let other = !(before.is_empty() && by_hand.is_empty() && own.is_empty());
        let old = other || !left.is_empty();
        let version = if other { " The version you approved runs " } else { " As it is now it runs " };
        match stopped {
            Some(why) => {
                say = if old { say.plain(version).strong(nowhere) } else { say.strong(format!("Runs {nowhere}")) };
                say = say.plain(": ").mark(Mark::Bad, why).plain(".");
                if !ticked.is_empty() {
                    say = runs_when(say.plain(" It should run on ").strong(list(&ticked))).plain(".");
                }
            }
            None if ticked.is_empty() => {
                say = match (old, there.is_empty() && goes_on.is_empty()) {
                    (true, _) => say.plain(" No account is ticked."),
                    (false, true) => say.strong(format!("Runs {nowhere}")).plain(". Tick an account to give it the hook."),
                    (false, false) => say.strong(format!("Runs {nowhere}")).plain(": no account is ticked."),
                };
            }
            None => {
                if runs.is_empty() {
                    say = match old {
                        true => say.plain(version).strong(nowhere).plain(" yet."),
                        false if unknown => say.strong(format!("Runs {nowhere}")).plain("."),
                        false => say.strong(format!("Runs {nowhere}")).plain(" now."),
                    };
                }
                if !away.is_empty() {
                    let not_here = if away.len() == 1 { " is not here now." } else { " are not here now." };
                    say = say.plain(" ").strong(list(&away)).plain(not_here);
                }
                if !not.is_empty() {
                    say = say.plain(" Not on ").strong(list(&not)).plain(": ").mark(Mark::Warn, "see below").plain(".");
                }
            }
        }
        and_still(say)
    }

    /// Whether a session on `account` has it, and why.
    pub(super) fn gets(&self, account: &str) -> (bool, String) {
        let event = self.approved.as_ref().and_then(|a| a.form.as_ref()).map(|f| event_when(&f.event)).unwrap_or_default();
        match (self.on(account), self.stopped()) {
            _ if self.approved.is_none() && !self.deleted => (false, "Not approved yet".into()),
            (None, _) => (false, "Not ticked for it".into()),
            (Some(on), _) if on.runs_before() => match on.ticked {
                true => (true, "Runs the version before".into()),
                false => (true, "Still runs, until Luna takes it out".into()),
            },
            (Some(on), _) if on.does() == Does::ByHand => (true, "Runs by an entry changed by hand".into()),
            (Some(_), Some(why)) => (false, cap(&why)),
            (Some(on), None) => match told(on) {
                told if told.runs => (true, format!("Runs {event}")),
                told => (false, told.word),
            },
        }
    }

    pub(super) fn short(&self) -> String {
        let on: Vec<_> = self.accounts.iter().filter(|on| on.ticked || self.deleted).map(|on| on.account.clone()).collect();
        let what = match &self.approved {
            None if self.deleted => "Deleted, and still there".to_owned(),
            None => "Not approved yet".into(),
            Some(_) if self.stopped().is_some() => cap(&self.stopped().unwrap_or_default()),
            Some(_) => match self.badge() {
                Some(_) => "Needs a look".into(),
                None => "Shared".into(),
            },
        };
        if on.is_empty() { format!("{what} · nobody") } else { format!("{what} · {}", list(&on)) }
    }

    pub(super) fn badge(&self) -> Option<Tone> {
        if self.approved.is_none() && !self.deleted {
            return Some(Tone::Attention);
        }
        if self.stopped().is_some() {
            return Some(Tone::Trouble);
        }
        let tones: Vec<_> = self.accounts.iter().filter_map(|on| told(on).tone).collect();
        if tones.contains(&Tone::Trouble) {
            return Some(Tone::Trouble);
        }
        let page = folder_text(self.folder).is_some() || self.approved.as_ref().is_some_and(|a| a.outdated);
        (page || !tones.is_empty()).then_some(Tone::Attention)
    }

    /// What to put right, for the list of it.
    pub(super) fn to_fix(&self) -> Vec<String> {
        let mut out: Vec<_> = self.trouble().into_iter().collect();
        if out.is_empty() {
            let of = |on: &On| {
                let told = told(on);
                told.tone.map(|_| format!("{}: {}. {}", on.account, told.word, told.notes.first().cloned().unwrap_or_default()))
            };
            out.extend(self.accounts.iter().filter_map(of));
        }
        out
    }

    /// Why the approved version runs nowhere, and what helps.
    pub(super) fn trouble(&self) -> Option<String> {
        let a = self.approved.as_ref()?;
        if let Some(why) = &a.broken {
            let still = |on: &&On| matches!(on.standing, Standing::Waits { .. } | Standing::Moves { .. }) || on.does() == Does::Away;
            let still = self.accounts.iter().filter(still);
            let still: Vec<_> = still.map(|on| on.account.clone()).collect();
            let out = match still.is_empty() {
                true => "Luna lets no account run it".to_owned(),
                false => format!("It is still in {}, until Luna takes it out", visible(&list(&still))),
            };
            return Some(format!(
                "Its approved copy in Luna's data was changed: {}. {out}. Look at it and let it run again.",
                visible(why.trim_end_matches('.'))
            ));
        }
        let Program::Gone { found } = &a.stands else { return None };
        let (name, was) = (program_name(&a.program), visible(&a.program));
        let runs = |on: &On| !matches!(on.does(), Does::Nothing | Does::Runs);
        let what = if self.accounts.iter().any(runs) { "This version" } else { "This hook" };
        Some(match found {
            Some(found) => format!("{name} is no longer at {was}, found at {}. {what} runs nothing until you approve.", visible(found)),
            None => format!("{name} is no longer at {was}, and Luna finds none. {what} runs nothing until it is back."),
        })
    }
}

fn program_name(path: &str) -> String {
    let leaf = path.rsplit(['/', '\\']).next().unwrap_or(path);
    visible(leaf.strip_suffix(".exe").unwrap_or(leaf))
}

/// One of the accounts' own hooks that the form was filled in from.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Taken {
    pub replaces: Replaced,
    pub equal: Vec<String>,
    pub other: Vec<OtherOwn>,
}

/// The fields as they are typed.
#[derive(Clone, Debug, PartialEq)]
struct Typed {
    name: String,
    event: String,
    matcher: String,
    timeout: String,
    interpreter: Interpreter,
    script: String,
    text: String,
}

pub(super) struct Editing {
    /// The hook it changes; None: a new one.
    pub was: Option<String>,
    pub name: Entity<InputState>,
    pub event: String,
    pub matcher: Entity<InputState>,
    pub timeout: Entity<InputState>,
    pub interpreter: Interpreter,
    /// The script's file name.
    pub script: Entity<InputState>,
    pub text: Entity<EditorState>,
    /// The accounts ticked for a new one.
    pub on: BTreeSet<String>,
    pub taken: Option<Taken>,
    opened: Typed,
    _subs: Vec<Subscription>,
}

impl Editing {
    fn typed(&self, cx: &App) -> Typed {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        Typed {
            name: text(&self.name).trim().to_owned(),
            event: self.event.clone(),
            matcher: text(&self.matcher).trim().to_owned(),
            timeout: text(&self.timeout).trim().to_owned(),
            interpreter: self.interpreter,
            script: text(&self.script).trim().to_owned(),
            text: self.text.read(cx).value().to_string(),
        }
    }

    fn changed(&self, cx: &App) -> bool {
        self.typed(cx) != self.opened
    }

    /// What is still to be filled in or is not right, as a person types it.
    pub fn lacks(&self, cx: &App) -> Option<&'static str> {
        let t = self.typed(cx);
        let seconds = || t.timeout.parse::<u32>().is_ok_and(|n| n > 0);
        match () {
            _ if t.name.is_empty() => Some("Give it a name."),
            _ if t.event.is_empty() => Some("Choose when it runs."),
            _ if !t.timeout.is_empty() && !seconds() => Some("The timeout is a whole number of seconds."),
            _ if t.script.is_empty() => Some("Give the script a file name."),
            _ if t.text.trim().is_empty() => Some("Write the script, or choose its file."),
            _ => None,
        }
    }

    fn form(&self, cx: &App) -> Form {
        let t = self.typed(cx);
        Form {
            event: t.event,
            matcher: t.matcher,
            timeout: t.timeout.parse().ok(),
            interpreter: t.interpreter,
            script: t.script,
            text: t.text,
        }
    }
}

/// What the yes is asked for: all of it as the core read it.
pub(super) struct Approval {
    /// The one that a timer started for.
    id: u64,
    /// A dialog lies over it.
    covered: bool,
    /// Its keyboard, which it has from the start.
    pub keys: Entity<Keys>,
    pub to_focus: bool,
    pub name: String,
    pub form: Form,
    pub view: View,
    pub new: bool,
    /// The accounts ticked with it, besides those that have it.
    pub adds: Vec<String>,
    pub taken: Option<Taken>,
    pub lines: Lines,
    pub scroll: ScrollHandle,
    /// Where the script ends.
    pub end: End,
    armed: bool,
    /// The script's end has been in view, so that all of it could be read.
    read: bool,
}

impl Approval {
    pub fn look(&mut self) {
        self.read |= end_seen(&self.end, &self.scroll);
    }

    /// The end is still to be scrolled to. Not said before the first layout
    /// has told whether it is in view.
    pub fn unread(&self) -> bool {
        self.armed && !self.read
    }

    #[cfg(any(test, feature = "shots"))]
    pub fn arm(&mut self) {
        (self.armed, self.read) = (true, true);
    }

    pub fn open(&self) -> bool {
        self.armed && self.read && self.view.program.is_some()
    }
}

/// A question over the page.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Question {
    /// With what it does in each account, as the core just said.
    Delete(String, Vec<Covered>),
    /// The form goes, with what was typed.
    Drop,
    /// Luna's entry again; `remove`: which of `named` go.
    PutBack {
        name: String,
        account: String,
        file: HookFile,
        revision: Option<String>,
        named: Vec<Named>,
        remove: Vec<bool>,
        effects: Option<Effects>,
    },
    Moves {
        name: String,
        account: String,
        effects: Effects,
        update: bool,
    },
    /// Luna lets go of an account that is not here.
    Forget {
        name: String,
        account: String,
    },
}

/// An answer that may have changed the accounts; the hook to go to, if any.
pub(super) struct Settled {
    pub to: Option<String>,
}

/// Where what a click came to is said: beside what was clicked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum At {
    /// At the head of the hook's page, by its menu.
    Page,
    /// By the box of an account.
    Row(String),
    /// By **Share…** on the page of an account's own hook.
    Share,
    /// By the buttons of what is over the page.
    Over,
}

pub(super) struct SharedHooks {
    host: Attachment,
    pub listing: Option<Listing>,
    /// Why the hooks could not be read.
    pub unread: Option<String>,
    /// What is on its way: one at a time.
    pub busy: Option<&'static str>,
    pub error: Option<(At, String)>,
    /// What a cleared box leaves behind for a while, by its account.
    pub said: Option<(String, String)>,
    pub editing: Option<Editing>,
    pub approval: Option<Approval>,
    pub asked: Option<Question>,
    /// The hook in the rename dialog, and its field.
    pub renaming: Option<(String, Entity<InputState>)>,
    asks: u64,
    shown: u64,
    approvals: u64,
}

impl EventEmitter<Settled> for SharedHooks {}

impl SharedHooks {
    pub fn new(host: Attachment) -> Self {
        SharedHooks {
            host,
            listing: None,
            unread: None,
            busy: None,
            error: None,
            said: None,
            editing: None,
            approval: None,
            asked: None,
            renaming: None,
            asks: 0,
            shown: 0,
            approvals: 0,
        }
    }

    /// Another core: what was read and asked was the last one's. What is
    /// typed stays.
    pub fn connect(&mut self, host: Attachment, cx: &mut Context<Self>) {
        let editing = self.editing.take();
        let shown = self.asks;
        *self = SharedHooks { editing, asks: shown, shown, ..SharedHooks::new(host) };
        cx.notify();
    }

    /// Only This PC's core keeps hooks.
    pub fn here(&self) -> bool {
        !self.host.session_paths().is_guest()
    }

    pub fn error_at(&self, at: &At) -> Option<&String> {
        self.error.as_ref().filter(|(of, _)| of == at).map(|(_, why)| why)
    }

    fn fail(&mut self, at: At, why: String, cx: &mut Context<Self>) {
        self.error = Some((at, why));
        cx.notify();
    }

    /// The person went on to another page.
    pub fn gone_on(&mut self) {
        (self.error, self.said) = (None, None);
    }

    pub fn hooks(&self) -> &[SharedHook] {
        self.listing.as_ref().map_or(&[], |l| &l.hooks)
    }

    pub fn hook(&self, name: &str) -> Option<&SharedHook> {
        self.hooks().iter().find(|h| h.name == name)
    }

    /// Whether a CLI runs on the account now.
    pub fn running(&self, account: &str) -> bool {
        self.listing.iter().flat_map(|l| &l.running).any(|on| on == account)
    }

    /// The form is up and nothing over it.
    pub fn ready_to_type(&self) -> bool {
        self.editing.is_some() && self.approval.is_none() && self.asked.is_none()
    }

    /// Nothing is on its way or over the page.
    pub fn ready(&self) -> bool {
        self.busy.is_none() && self.asked.is_none() && self.editing.is_none() && self.approval.is_none() && self.renaming.is_none()
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        if !self.here() {
            return;
        }
        self.asks += 1;
        let (mine, host) = (self.asks, self.host.clone());
        let answer = ask::<Listing>(&host, cmd::LIBRARY_HOOKS, json!({}));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                // An answer older than the one shown is dropped.
                if mine <= v.shown || !v.host.same(&host) {
                    return;
                }
                v.shown = mine;
                match got {
                    Ok(listing) => (v.listing, v.unread) = (Some(listing), None),
                    Err(why) => v.unread = Some(why),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks for one thing, nothing else meanwhile, and hands `then` the
    /// answer. A refusal is kept to be shown at `at`.
    fn call<T: DeserializeOwned + 'static>(
        &mut self,
        at: At,
        command: &str,
        args: Value,
        busy: &'static str,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(busy);
        (self.error, self.said) = (None, None);
        self.asks += 1;
        let (mine, host) = (self.asks, self.host.clone());
        let answer = ask::<T>(&host, command, args);
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if !v.host.same(&host) {
                    return;
                }
                v.busy = None;
                v.shown = v.shown.max(mine);
                match got {
                    Ok(got) => then(v, got, cx),
                    Err(why) => {
                        v.error = Some((at, why));
                        // It may have been refused for what is no longer so.
                        v.load(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn change(&mut self, command: &str, args: Value, busy: &'static str, cx: &mut Context<Self>) {
        self.call(At::Page, command, args, busy, cx, |v, listing: Listing, cx| {
            v.listing = Some(listing);
            cx.emit(Settled { to: None });
        });
    }

    pub fn tick(&mut self, name: &str, account: &str, on: bool, cx: &mut Context<Self>) {
        if self.ready() {
            let (tick, untick) = if on { (vec![account], vec![]) } else { (vec![], vec![account]) };
            let args = json!({ "name": name, "tick": tick, "untick": untick });
            let (name, account) = (name.to_owned(), account.to_owned());
            self.call(At::Row(account.clone()), cmd::LIBRARY_HOOK_ACCOUNTS, args, "Saving…", cx, move |v, listing: Listing, cx| {
                v.listing = Some(listing);
                v.say_gone(&name, &account);
                cx.emit(Settled { to: None });
            });
        }
    }

    /// Codex goes by the hooks it started with, so a hook that came out of an
    /// account may run on: its row is gone, and this is said in its place.
    fn say_gone(&mut self, name: &str, account: &str) {
        if provider_of(account) == Provider::Codex && self.hook(name).is_none_or(|h| h.on(account).is_none()) {
            let text = format!("Taken out of {}. Codex sessions that already run there keep it until they end.", visible(account));
            self.said = Some((account.into(), text));
        }
    }

    fn settle(&mut self, name: String, account: String, choice: Choice, cx: &mut Context<Self>) {
        let args = json!({ "name": name, "account": account, "choice": choice });
        self.call(At::Row(account.clone()), cmd::LIBRARY_HOOK_SETTLE, args, "Saving…", cx, move |v, listing: Listing, cx| {
            // Putting it back moves other hooks: the same choice again, with
            // that said.
            let standing = listing.hooks.iter().find(|h| h.name == name).and_then(|h| h.on(&account)).map(|on| &on.standing);
            if let (Choice::PutBack { remove, revision, .. }, Some(Standing::Moves { effects, .. })) = (&choice, standing) {
                let named = remove.iter().map(|at| Named { at: at.clone(), runs: String::new() }).collect::<Vec<_>>();
                v.asked = Some(Question::PutBack {
                    file: HookFile::Settings,
                    revision: revision.clone(),
                    remove: vec![true; named.len()],
                    named,
                    effects: Some(effects.clone()),
                    name: name.clone(),
                    account: account.clone(),
                });
            }
            v.listing = Some(listing);
            if matches!(choice, Choice::TakeOut { .. }) {
                v.say_gone(&name, &account);
            }
            cx.emit(Settled { to: None });
        });
    }

    pub fn keep(&mut self, name: &str, account: &str, cx: &mut Context<Self>) {
        if self.ready() {
            self.settle(name.into(), account.into(), Choice::Keep, cx);
        }
    }

    /// What a row's button asks before anything is done.
    pub fn ask_row(&mut self, name: &str, account: &str, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let (name, account) = (name.to_owned(), account.to_owned());
        let standing = self.hook(&name).and_then(|h| h.on(&account)).map(|on| on.standing.clone());
        self.asked = match standing {
            Some(Standing::Changed { file, revision, named }) => {
                Some(Question::PutBack { name, account, file, revision, remove: vec![true; named.len()], named, effects: None })
            }
            Some(Standing::Moves { effects, update, .. }) => Some(Question::Moves { name, account, effects, update }),
            Some(Standing::Away { there: true }) => Some(Question::Forget { name, account }),
            _ => return,
        };
        self.error = None;
        cx.notify();
    }

    /// The accounts it names are asked for now: what the page has may be old.
    pub fn ask_delete(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.ready() {
            let name = name.to_owned();
            let args = json!({ "name": name });
            self.call(At::Page, cmd::LIBRARY_HOOK_REACH, args, "Looking at the accounts…", cx, |v, covers: Vec<Covered>, _| {
                v.asked = Some(Question::Delete(name, covers));
            });
        }
    }

    pub fn toggle_removed(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(Question::PutBack { remove, .. }) = &mut self.asked
            && let Some(on) = remove.get_mut(i)
        {
            *on = !*on;
            cx.notify();
        }
    }

    /// The question answered yes.
    pub fn yes(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        match self.asked.take() {
            Some(Question::Delete(name, covers)) => {
                self.change(cmd::LIBRARY_HOOK_DELETE, json!({ "name": name, "covers": covers }), "Deleting…", cx);
            }
            Some(Question::Drop) => self.editing = None,
            Some(Question::PutBack { name, account, revision, named, remove, effects, .. }) => {
                let remove = named.into_iter().zip(remove).filter(|(_, on)| *on).map(|(named, _)| named.at).collect::<Vec<Place>>();
                self.settle(name, account, Choice::PutBack { remove, revision, effects }, cx);
            }
            Some(Question::Moves { name, account, effects, update }) => {
                let choice = if update { Choice::Update { effects } } else { Choice::TakeOut { effects } };
                self.settle(name, account, choice, cx);
            }
            Some(Question::Forget { name, account }) => self.settle(name, account, Choice::Keep, cx),
            None => {}
        }
        cx.notify();
    }

    /// Leaves what is uppermost. Says whether there was anything.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        if self.renaming.is_some() {
            // One on its way is answered in its dialog.
            if self.busy.is_none() {
                (self.renaming, self.error) = (None, None);
            }
            return true;
        }
        if self.asked.take().is_some() {
            return true;
        }
        if self.approval.is_none() && self.editing.is_none() {
            return false;
        }
        if self.busy.is_some() {
            return true;
        }
        self.error = None;
        if self.approval.take().is_some() {
            return true;
        }
        if self.editing.as_ref().is_some_and(|e| e.changed(cx)) {
            self.asked = Some(Question::Drop);
        } else {
            self.editing = None;
        }
        true
    }

    pub fn put_back_folder(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.ready() {
            self.change(cmd::LIBRARY_HOOK_PUT_BACK, json!({ "name": name }), "Saving…", cx);
        }
    }

    pub fn start_rename(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let field = cx.new(|cx| InputState::new(window, cx).default_value(name.to_owned()));
        cx.subscribe(&field, |v: &mut Self, _, e: &InputEvent, cx| {
            match e {
                InputEvent::PressEnter { .. } => v.rename(cx),
                InputEvent::Change => v.error = None,
                _ => {}
            }
            cx.notify();
        })
        .detach();
        field.update(cx, |f, cx| f.focus(window, cx));
        self.error = None;
        self.renaming = Some((name.into(), field));
        cx.notify();
    }

    pub fn rename(&mut self, cx: &mut Context<Self>) {
        let Some((name, field)) = &self.renaming else { return };
        let to = field.read(cx).value().trim().to_owned();
        if self.busy.is_some() || to.is_empty() || to == *name {
            return;
        }
        let args = json!({ "name": name, "to": to });
        self.call(At::Over, cmd::LIBRARY_HOOK_RENAME, args, "Saving…", cx, |v, listing: Listing, cx| {
            v.listing = Some(listing);
            v.renaming = None;
            cx.emit(Settled { to: Some(to) });
        });
    }

    /// The form for a new hook; `account`: ticked from the start.
    pub fn start(&mut self, account: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.ready() && self.here() {
            let form = Form {
                event: String::new(),
                matcher: String::new(),
                timeout: None,
                interpreter: if cfg!(windows) { Interpreter::Pwsh } else { Interpreter::Bash },
                script: String::new(),
                text: String::new(),
            };
            self.open(None, "", form, account.into_iter().collect(), None, window, cx);
        }
    }

    pub fn edit(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let form = self.hook(name).and_then(|h| h.approved.as_ref()?.form.clone());
        if let Some(form) = form.filter(|_| self.ready()) {
            self.open(Some(name.into()), name, form, BTreeSet::new(), None, window, cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open(
        &mut self,
        was: Option<String>,
        name: &str,
        form: Form,
        on: BTreeSet<String>,
        taken: Option<Taken>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut subs = Vec::new();
        let mut field = |text: String, hint: &'static str, cx: &mut Context<Self>| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text));
            subs.push(cx.subscribe(&field, Self::typed));
            field
        };
        let name = field(name.into(), "guard-main", cx);
        let matcher = field(form.matcher, "Every one. Or a matcher, such as Bash|Edit", cx);
        let timeout = field(form.timeout.map(|t| t.to_string()).unwrap_or_default(), "Default", cx);
        let script = field(form.script, "guard-main.sh", cx);
        let text = cx.new(|cx| EditorState::new(window, cx).soft_wrap(true).line_number(true).default_value(form.text));
        subs.push(cx.subscribe(&text, Self::typed));
        if was.is_none() {
            name.update(cx, |f, cx| f.focus(window, cx));
        } else {
            text.update(cx, |f, cx| f.focus(window, cx));
        }
        self.error = None;
        let opened = Typed {
            name: String::new(),
            event: String::new(),
            matcher: String::new(),
            timeout: String::new(),
            interpreter: form.interpreter,
            script: String::new(),
            text: String::new(),
        };
        let mut editing = Editing {
            was,
            name,
            event: form.event,
            matcher,
            timeout,
            interpreter: form.interpreter,
            script,
            text,
            on,
            taken,
            opened,
            _subs: subs,
        };
        editing.opened = editing.typed(cx);
        self.editing = Some(editing);
        cx.notify();
    }

    fn typed<T>(&mut self, _: Entity<T>, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) {
            self.error = None;
            cx.notify();
        }
    }

    pub fn set(&mut self, f: impl FnOnce(&mut Editing), cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.as_mut().filter(|_| self.busy.is_none()) {
            f(editing);
            let event = editing.event.clone();
            if !event.is_empty() {
                editing.on.retain(|key| has_event(provider_of(key), &event));
            }
            self.error = None;
            cx.notify();
        }
    }

    /// The script from a file the person picked, with its name.
    pub fn take_script(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_none() || self.busy.is_some() {
            return;
        }
        let handle = window.window_handle();
        self.call(At::Over, cmd::LIBRARY_HOOK_SCRIPT, json!({ "path": path }), "Reading the file…", cx, move |v, picked: Picked, cx| {
            let Some(editing) = &mut v.editing else { return };
            let (script, text) = (editing.script.clone(), editing.text.clone());
            if let Some(runs) = by_ending(&picked.script) {
                editing.interpreter = runs;
            }
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    script.update(cx, |f, cx| f.set_value(picked.script, window, cx));
                    text.update(cx, |f, cx| f.set_value(picked.text, window, cx));
                });
            });
        });
    }

    /// The dialog that picks a file did not come up.
    pub fn no_picker(&mut self, why: &str, cx: &mut Context<Self>) {
        self.fail(At::Over, format!("The window to choose a file did not open: {why}"), cx);
    }

    /// An account's own hook as the form for one of the Library's.
    pub fn share(&mut self, account: super::AccountRef, file: HookFile, at: Place, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() || !self.here() {
            return;
        }
        self.busy = Some("Reading the script…");
        (self.error, self.said) = (None, None);
        let host = self.host.clone();
        cx.spawn_in(window, async move |this, cx| {
            let got = async {
                let args = json!({ "provider": account.provider, "name": account.name });
                let identity = ask::<Identity>(&host, cmd::EDIT_ACCOUNT_IDENTITY, args).await?;
                let args = json!({ "provider": account.provider, "name": account.name, "accountId": identity.id, "file": file, "at": at });
                ask::<Shared>(&host, cmd::LIBRARY_HOOK_SHARE, args).await
            }
            .await;
            let _ = this.update_in(cx, |v, window, cx| {
                if !v.host.same(&host) {
                    return;
                }
                v.busy = None;
                match got {
                    Ok(Shared { form, replaces, equal, other }) => {
                        let name = name_for(&form.script);
                        let on = equal.iter().cloned().collect();
                        v.open(None, &name, form, on, Some(Taken { replaces, equal, other }), window, cx);
                    }
                    Err(why) => v.error = Some((At::Share, why)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The approval of what the form says.
    pub fn look(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_ref().filter(|e| self.approval.is_none() && self.asked.is_none() && e.lacks(cx).is_none())
        else {
            return;
        };
        let (name, new) = (editing.typed(cx).name, editing.was.is_none());
        if new && self.hook(&name).is_some() {
            self.fail(At::Over, format!("There is already a hook called {}.", visible(&name)), cx);
            return;
        }
        let (form, adds, taken) = (editing.form(cx), editing.on.iter().cloned().collect(), editing.taken.clone());
        self.view(At::Over, name, form, new, adds, taken, cx);
    }

    /// The approval of the version there is, for a program that moved or for
    /// flags of a newer Luna.
    pub fn look_again(&mut self, name: &str, cx: &mut Context<Self>) {
        let form = self.hook(name).and_then(|h| h.approved.as_ref()?.form.clone());
        if let Some(form) = form.filter(|_| self.ready()) {
            self.view(At::Page, name.into(), form, false, Vec::new(), None, cx);
        }
    }

    /// The approval of what the Library's folder has.
    pub fn look_at_folder(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.ready() {
            let name = name.to_owned();
            self.call(At::Page, cmd::LIBRARY_HOOK_LOOK, json!({ "name": name }), "Reading the folder…", cx, |v, form: Form, cx| {
                v.view(At::Page, name, form, false, Vec::new(), None, cx);
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn view(&mut self, at: At, name: String, form: Form, new: bool, adds: Vec<String>, taken: Option<Taken>, cx: &mut Context<Self>) {
        let replaces = taken.as_ref().map(|t| &t.replaces);
        let args = json!({ "name": name, "form": form, "accounts": adds, "replaces": replaces });
        self.call(at, cmd::LIBRARY_HOOK_VIEW, args, "Reading the hook…", cx, move |v, view: View, cx| {
            let scroll = ScrollHandle::new();
            let before = view.approved.as_ref().and_then(|was| was.form.as_ref()).map(|was| was.text.as_str());
            v.approval = Some(Approval {
                id: 0,
                covered: false,
                keys: Keys::new(cx.focus_handle(), scroll.clone(), cx),
                to_focus: true,
                lines: script_lines(before.filter(|was| *was != form.text), &form.text),
                name,
                form,
                view,
                new,
                adds,
                taken,
                scroll,
                end: End::default(),
                armed: false,
                read: false,
            });
            v.arm(cx);
        });
    }

    /// The approval takes a yes once it has been up for `ARM` from now.
    fn arm(&mut self, cx: &mut Context<Self>) {
        let Some(a) = &mut self.approval else { return };
        self.approvals += 1;
        let id = self.approvals;
        (a.id, a.armed) = (id, false);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ARM).await;
            let _ = this.update(cx, |v, cx| {
                if let Some(a) = v.approval.as_mut().filter(|a| a.id == id) {
                    a.armed = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Whether a dialog lies over the approval. Nobody saw it under one, and a
    /// second click there would be for that dialog: it is up anew after it.
    pub fn cover(&mut self, covered: bool, cx: &mut Context<Self>) {
        let Some(a) = self.approval.as_mut().filter(|a| a.covered != covered) else { return };
        a.covered = covered;
        self.arm(cx);
    }

    /// The person's yes.
    pub fn approve(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(a) = &mut self.approval else { return };
        a.look();
        if !a.open() {
            return;
        }
        let args = json!({
            "name": a.name, "form": a.form, "digest": a.view.digest, "program": a.view.program, "accounts": a.adds,
            "replaces": a.taken.as_ref().map(|t| &t.replaces), "new": a.new, "covers": a.view.covers,
        });
        let name = a.name.clone();
        self.call(At::Over, cmd::LIBRARY_HOOK_APPROVE, args, "Saving…", cx, move |v, listing: Listing, cx| {
            v.listing = Some(listing);
            (v.approval, v.editing) = (None, None);
            cx.emit(Settled { to: Some(name) });
        });
    }
}

/// What usually runs a file of this name.
fn by_ending(script: &str) -> Option<Interpreter> {
    let (_, ending) = script.rsplit_once('.')?;
    Some(match ending.to_ascii_lowercase().as_str() {
        "sh" | "bash" => Interpreter::Bash,
        "ps1" => Interpreter::Pwsh,
        "py" => Interpreter::Python,
        "js" | "cjs" | "mjs" => Interpreter::Node,
        _ => return None,
    })
}

/// A hook's name from its script's.
fn name_for(script: &str) -> String {
    let stem = script.rsplit_once('.').map_or(script, |(stem, _)| stem);
    let name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    name.trim_matches('-').to_owned()
}

/// Whether the Library's folder says something else than what is approved.
pub(super) fn folder_text(folder: Option<Folder>) -> Option<&'static str> {
    match folder? {
        Folder::Same => None,
        Folder::Changed => Some("Changed in the library folder. What you approved goes on running."),
        Folder::Gone => Some("Gone from the library folder. What you approved goes on running."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_hooks::{Effect, Fate};
    use crate::shared_hooks::{Approved, Code, OnAway, There};

    fn keys(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| k.to_string()).collect()
    }

    fn form() -> Form {
        Form {
            event: "PreToolUse".into(),
            matcher: "Bash|PowerShell".into(),
            timeout: Some(10),
            interpreter: Interpreter::Bash,
            script: "guard.sh".into(),
            text: "exit 2\n".into(),
        }
    }

    fn hook(accounts: Vec<(&str, bool, Standing)>) -> SharedHook {
        let command = Command { words: keys(&["bash", "guard.sh"]), problem: None };
        SharedHook {
            name: "guard".into(),
            approved: Some(Approved {
                form: Some(form()),
                digest: "d".into(),
                program: "/usr/bin/bash".into(),
                stands: Program::There,
                claude: command.clone(),
                codex: command,
                broken: None,
                outdated: false,
            }),
            deleted: false,
            folder: Some(Folder::Same),
            accounts: accounts.into_iter().map(|(account, ticked, standing)| On { account: account.into(), ticked, standing }).collect(),
            away: vec![],
        }
    }

    #[test]
    fn what_a_hook_is_is_said_of_the_event_and_the_clis_that_have_it() {
        let both = "A script Claude Code and Codex run by themselves, outside their sandbox,";
        assert_eq!(what_it_is("PreToolUse", "Bash|PowerShell|Monitor"), format!("{both} before each command."));
        assert_eq!(what_it_is("PreToolUse", ""), format!("{both} before each tool call."));
        assert_eq!(what_it_is("PostToolUse", "Bash|Edit"), format!("{both} after each tool call."));
        assert_eq!(what_it_is("Stop", ""), format!("{both} when a turn ends."));
        assert_eq!(what_it_is("Notification", ""), "A script Claude Code runs by itself, outside its sandbox, when the CLI notifies you.");
        assert!(what_it_is("PreModelRequest", "").starts_with("A script Codex runs by itself, outside its sandbox, "));
    }

    #[test]
    fn the_sentence_has_the_matcher_as_it_is_written() {
        let on = |keys: &[&str]| View { covers: keys.iter().map(|key| covered(key, Some(ADDS))).collect(), ..view() };
        let both = on(&["claude/work", "codex/main"]);
        let said = will_run(&form(), &both);
        assert_eq!(said.text, "Will run on claude/work and codex/main before a tool runs, only for Bash|PowerShell, without asking.");
        assert!(will_run(&form(), &on(&[])).text.starts_with("Runs nowhere until you tick an account."));
        let odd = Form { matcher: "Ba\u{200b}sh".into(), ..form() };
        assert!(will_run(&odd, &on(&["claude/work"])).text.contains("Ba\\u{200b}sh"));
        let asks = |of: View| will_run(&form(), &View { codex_asks: true, ..of }).text;
        assert!(asks(both.clone()).ends_with(", without asking in Claude Code."));
        assert!(asks(on(&["codex/main"])).ends_with(", once Codex has asked you about it."));
        let none = View { program: None, covers: vec![covered("claude/work", None)], ..view() };
        assert_eq!(will_run(&form(), &none).text, "Runs nowhere: Luna finds no bash on this PC.");
        assert_eq!(
            takes_over("/srv/hooks/guard.sh", &keys(&["claude/a", "claude/b", "claude/c"])),
            "Luna's hook replaces the one in claude/a, claude/b and claude/c. \
             Luna runs its own copy: later edits to /srv/hooks/guard.sh change nothing."
        );
    }

    const ADDS: Standing = Standing::Waits { now: Now::Nothing, out: None };

    fn covered(account: &str, standing: Option<Standing>) -> Covered {
        Covered { account: account.into(), running: false, standing, replaces: false, beside: vec![], environment: None, stays: None }
    }

    fn view() -> View {
        let command = Command { words: keys(&["bash", "/srv/d2/guard.sh"]), problem: None };
        View {
            digest: "d2".into(),
            program: Some("bash".into()),
            claude: command.clone(),
            codex: command,
            notes: vec![],
            codex_asks: false,
            approved: None,
            covers: vec![],
        }
    }

    /// Whatever the core says of an account that the yes or a deletion covers,
    /// the account is named.
    #[test]
    fn every_account_a_yes_or_a_deletion_covers_is_named() {
        let effects = Effects::default();
        let why = "x".to_owned();
        let moves = |update| Standing::Moves { effects: effects.clone(), update, now: Now::Runs };
        let other = [
            Standing::Away { there: true },
            Standing::Away { there: false },
            Standing::Never { why: why.clone(), now: Now::Nothing },
            Standing::Never { why: why.clone(), now: Now::Runs },
            Standing::Waits { now: Now::Entry, out: Some(why.clone()) },
            Standing::Own { why: why.clone() },
            Standing::Changed { file: HookFile::Settings, revision: None, named: vec![] },
            moves(true),
            Standing::AllOff,
            Standing::Off,
            Standing::NotLoaded { why: why.clone() },
            Standing::Failed { why: why.clone() },
        ];
        for standing in other {
            let of = View { covers: vec![covered("claude/one", Some(ADDS)), covered("codex/two", Some(standing.clone()))], ..view() };
            assert!(!will_run(&form(), &of).text.contains("codex/two"), "{standing:?}");
            let said = not_just_runs(&of.covers);
            assert!(said.len() == 1 && said[0].contains("codex/two"), "{standing:?}: {said:?}");
        }
        let at = Place { event: "Stop".into(), group: 0, handler: 0 };
        let beside = Covered { beside: vec![Named { at, runs: "bash /srv/guard.sh".into() }], ..covered("claude/one", Some(ADDS)) };
        assert_eq!(
            not_just_runs(&[beside]),
            ["claude/one has the script in another hook too, which stays and runs beside this one: when a turn ends: bash /srv/guard.sh."]
        );

        let covers = [
            covered("claude/one", Some(Standing::Waits { now: Now::Runs, out: None })),
            covered("codex/two", Some(Standing::Waits { now: Now::Runs, out: None })),
            covered("codex/three", Some(moves(false))),
            covered("claude/old", Some(Standing::Away { there: true })),
            covered("claude/bad", Some(Standing::Failed { why })),
        ];
        let said = takes_out(&covers);
        assert_eq!(said[0], "It is taken out of claude/one and codex/two at once.");
        assert_eq!(said[1], "Codex sessions that already run on codex/two keep it until they end.");
        assert!(said[2].contains("codex/three") && said[3].contains("claude/old") && said[4].contains("claude/bad"), "{said:?}");
        assert_eq!(takes_out(&[covered("claude/one", None)]), ["It is in no account."]);
    }

    #[test]
    fn whatever_differs_from_the_approved_version_is_named() {
        let command = Command { words: keys(&["bash", "/srv/d1/guard.sh"]), problem: None };
        let was =
            Was { digest: "d1".into(), form: Some(form()), program: "bash".into(), there: true, claude: command.clone(), codex: command };
        let of = |was: Was| View { approved: Some(was), ..view() };
        assert_eq!(changes(&form(), &of(was.clone())), Some(vec![]), "its folder's name alone is no news");
        let edits: [(fn(&mut Form), &str); 5] = [
            (|f| f.matcher = "Bask".into(), "Only for"),
            (|f| f.event = "PostToolUse".into(), "When"),
            (|f| f.timeout = None, "Timeout"),
            (|f| f.interpreter = Interpreter::Sh, "Runs with"),
            (|f| f.text.push('#'), "the script"),
        ];
        for (edit, name) in edits {
            let mut new = form();
            edit(&mut new);
            assert_eq!(changes(&new, &of(was.clone())), Some(vec![name]));
        }
        assert_eq!(changes(&form(), &of(Was { program: "/old/bash".into(), ..was.clone() })), Some(vec!["Runs with"]));
        let flags = Command { words: keys(&["bash", "-x", "/srv/d1/guard.sh"]), problem: None };
        assert_eq!(changes(&form(), &of(Was { codex: flags, ..was.clone() })), Some(vec!["the command for Codex"]));
        assert_eq!(changes(&form(), &of(Was { form: None, ..was })), None);

        assert_eq!(ends_text("a\nb\n", "a\r\nb\r\n"), ["Its line endings change from LF to CRLF."]);
        assert_eq!(ends_text("a\r\nb\r\n", "a\nb\r\n"), ["Its line endings change from CRLF to LF and CRLF."]);
        assert_eq!(ends_text("a\nb\n", "a\nb"), ["The line break at its end goes."]);
        assert_eq!(ends_text("a", "a\n"), ["A line break is added at its end."]);
        assert_eq!(ends_text("a\nb\n", "c\n"), Vec::<String>::new());
    }

    /// No word on the page is false while the file is not yet what it is to be.
    #[test]
    fn an_entry_still_there_is_never_said_to_be_gone() {
        let waits = |now, out: Option<&str>| Standing::Waits { now, out: out.map(str::to_owned) };
        let said = |ticked, standing| {
            let hook = hook(vec![("claude/work", ticked, standing)]);
            (told(&hook.accounts[0]).word, hook.sentence().text, hook.gets("claude/work"))
        };
        let (word, sentence, gets) = said(true, waits(Now::Runs, None));
        assert_eq!((word.as_str(), gets.0), ("Runs the version before", true));
        assert_eq!(sentence, "The version before still runs on claude/work. The version you approved runs nowhere yet.");
        let (word, sentence, gets) = said(false, waits(Now::Runs, None));
        assert_eq!((word.as_str(), gets.0), ("Still runs there", true));
        assert_eq!(sentence, "It still runs on claude/work, where it is no longer ticked. No account is ticked.");
        let (word, sentence, _) = said(true, waits(Now::Entry, Some("the copy was changed")));
        assert_eq!(word, "Still there");
        assert!(sentence.ends_with("Not on claude/work: see below."), "{sentence}");
        let (word, sentence, gets) = said(true, Standing::Away { there: true });
        assert_eq!((word.as_str(), gets.0), ("Not here now", false));
        assert_eq!(sentence, "Runs on no account here now. claude/work is not here now.");
        assert_eq!(said(true, waits(Now::Nothing, None)).0, "Not there yet");
        let held = Standing::Never { why: "bash is no longer there".into(), now: Now::Runs };
        let (word, sentence, gets) = said(true, held.clone());
        assert_eq!((word.as_str(), gets.0), ("Runs the version before", true));
        assert!(sentence.starts_with("The version before still runs on claude/work."), "{sentence}");
        let mut gone = hook(vec![("claude/work", true, held)]);
        gone.approved.as_mut().unwrap().stands = Program::Gone { found: None };
        assert_eq!(
            gone.sentence().text,
            "The version before still runs on claude/work. The version you approved runs nowhere: bash is missing. It should run on \
             claude/work before a tool runs, only for Bash|PowerShell."
        );
        assert!(gone.trouble().unwrap().ends_with("This version runs nothing until it is back."));
        assert_eq!(gone.told(&gone.accounts[0]).word, "Runs the version before");

        let mut broken = hook(vec![("claude/work", true, waits(Now::Entry, Some("guard.sh was changed")))]);
        broken.approved.as_mut().unwrap().broken = Some("guard.sh was changed".into());
        assert!(broken.trouble().unwrap().contains("It is still in claude/work, until Luna takes it out."));
        broken.accounts[0].standing = Standing::Never { why: "guard.sh was changed".into(), now: Now::Nothing };
        assert!(broken.trouble().unwrap().contains("Luna lets no account run it."));
    }

    /// Whatever mix of accounts it is on: what runs is said first, and nothing
    /// says that it runs nowhere while an account still runs it.
    /// Each way an account can stand, ticked and not, alone and beside each
    /// other: what runs is said first and by its account, and "nowhere" only
    /// of what Luna can tell.
    #[test]
    fn what_still_runs_comes_first_and_nothing_contradicts_it() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Is {
            Runs,
            /// Runs whatever keeps the approved version from running.
            Old,
            /// Not here, with the hook.
            Away,
            Unknown,
            Not,
        }
        let effects = || Effects { hooks: vec![] };
        let why = || "it is so".to_owned();
        let named = || vec![Named { at: Place { event: "Stop".into(), group: 0, handler: 0 }, runs: "bash guard.sh".into() }];
        let changed = |named| Standing::Changed { file: HookFile::Settings, revision: None, named };
        let mut table = vec![
            (Standing::Runs, [Is::Runs, Is::Old]),
            (Standing::Asks { why: why() }, [Is::Not; 2]),
            (Standing::Off, [Is::Not; 2]),
            (Standing::AllOff, [Is::Not; 2]),
            (Standing::NotLoaded { why: why() }, [Is::Not; 2]),
            (Standing::Waits { now: Now::Runs, out: Some(why()) }, [Is::Old; 2]),
            (changed(vec![]), [Is::Not; 2]),
            (changed(named()), [Is::Old; 2]),
            (Standing::Own { why: why() }, [Is::Old; 2]),
            (Standing::Failed { why: why() }, [Is::Unknown; 2]),
            (Standing::Away { there: true }, [Is::Away; 2]),
            // Off, it is listed for what it has.
            (Standing::Away { there: false }, [Is::Not, Is::Away]),
        ];
        for (now, is) in [(Now::Nothing, Is::Not), (Now::Entry, Is::Not), (Now::Runs, Is::Old)] {
            table.push((Standing::Waits { now, out: None }, [is; 2]));
            table.push((Standing::Never { why: why(), now }, [is; 2]));
            table.push((Standing::Moves { effects: effects(), update: true, now }, [is; 2]));
            table.push((Standing::Moves { effects: effects(), update: false, now }, [is; 2]));
        }
        let each: Vec<_> = table.iter().flat_map(|(s, is)| [(true, s.clone(), is[0]), (false, s.clone(), is[1])]).collect();
        let away = OnAway { environment: "e".into(), account: "claude/box".into(), ticked: true, there: There::Told { code: Code::Runs } };
        let look = |on: &[&(bool, Standing, Is)], stopped: bool, in_box: bool| {
            let names = ["claude/one", "claude/two"];
            let mut hook = hook(names.iter().zip(on).map(|(name, (ticked, standing, _))| (*name, *ticked, standing.clone())).collect());
            if stopped {
                hook.approved.as_mut().unwrap().stands = Program::Gone { found: None };
            }
            if in_box {
                hook.away.push(away.clone());
            }
            let deleted = SharedHook { approved: None, deleted: true, ..hook.clone() }.sentence().text;
            let said = hook.sentence().text;
            let case = format!("{on:?}, stopped {stopped}, box {in_box}: {said} | {deleted}");
            let has = |is: Is| on.iter().any(|(.., i)| *i == is);
            let running = |is: Is| is == Is::Old || is == Is::Runs && !stopped;
            let first = said.split_inclusive(". ").next().unwrap();
            // The account is one here, or the box: what is true of "nowhere".
            let bare = said.contains("nowhere") && !said.contains("nowhere that Luna knows of");
            if on.iter().any(|(.., is)| running(*is)) {
                assert!(first.contains("uns ") && !first.contains("nowhere") && !first.contains("on no account"), "{case}");
                assert!(names.iter().zip(on).any(|(name, (.., is))| running(*is) && first.contains(name)), "{case}");
                assert!(!said.contains("Runs nowhere") && !said.contains("Runs on no"), "{case}");
            } else {
                assert!(first.starts_with("Runs nowhere") || first.starts_with("Runs on no account"), "{case}");
            }
            assert!(!bare || !in_box && !has(Is::Away) && !has(Is::Unknown), "{case}");
            assert!(
                !said.contains("of this PC") || in_box && (!has(Is::Away) || said.contains("that is here") || has(Is::Unknown)),
                "{case}"
            );
            // A deleted hook has no tick anywhere.
            let deleted = on.iter().all(|(ticked, ..)| !ticked).then_some(deleted);
            for (name, (ticked, _, is)) in names.iter().zip(on) {
                assert!(said.contains(name), "{case}");
                assert!(*ticked || *is != Is::Away || said.contains("goes on running on "), "{case}");
                let Some(deleted) = &deleted else { continue };
                assert!(deleted.contains(name) && (*is != Is::Away || deleted.contains("goes on running on ")), "{case}");
                if *is == Is::Old {
                    let first = deleted.split(&[',', '.']).nth(1).unwrap();
                    assert!(first.contains("still runs") || first.contains("runs from"), "{case}");
                }
            }
            for text in [Some(&said), deleted.as_ref()].into_iter().flatten() {
                assert!(!text.contains("..") && !text.contains("  ") && !text.starts_with(' ') && text.ends_with('.'), "{case}");
            }
        };
        for one in &each {
            for (stopped, in_box) in [(false, false), (true, false), (false, true), (true, true)] {
                look(&[one], stopped, in_box);
                each.iter().for_each(|two| look(&[one, two], stopped, in_box));
            }
        }

        let said = |on| hook(on).sentence().text;
        assert_eq!(
            said(vec![("claude/home", false, Standing::Away { there: true })]),
            "Runs on no account here: no account is ticked. It goes on running on claude/home, which is not here now."
        );
        assert_eq!(
            said(vec![("claude/home", true, changed(named()))]),
            "An entry changed by hand still runs the script on claude/home: see below. The version you approved runs nowhere yet."
        );
        assert_eq!(
            said(vec![("claude/home", true, Standing::Failed { why: why() })]),
            "Runs nowhere that Luna knows of. Not on claude/home: see below."
        );
        let deleted = |on| SharedHook { approved: None, deleted: true, ..hook(on) }.sentence().text;
        let left = ("claude/left", false, Standing::Waits { now: Now::Runs, out: None });
        let there = ("claude/there", false, Standing::Waits { now: Now::Entry, out: None });
        assert_eq!(deleted(vec![left.clone()]), "Deleted, but it still runs on claude/left.");
        assert_eq!(deleted(vec![left, there]), "Deleted, but it still runs on claude/left. It is still in claude/there.");
        assert_eq!(
            deleted(vec![("claude/home", false, Standing::Away { there: true })]),
            "Deleted from the Library. It goes on running on claude/home, which is not here now."
        );
    }

    /// Every way a hook can stand, on the page, in the list and among what is
    /// to be fixed.
    #[test]
    fn a_hook_says_where_it_runs_and_what_keeps_it_from_running() {
        let runs = hook(vec![("claude/work", true, Standing::Runs), ("codex/main", true, Standing::Runs)]);
        assert_eq!(
            runs.sentence().text,
            "Runs on claude/work and codex/main before a tool runs, only for Bash|PowerShell, without asking."
        );
        assert_eq!((runs.short().as_str(), runs.badge(), runs.to_fix().len()), ("Shared · claude/work and codex/main", None, 0));
        assert_eq!(hook(vec![]).short(), "Shared · nobody");

        let changed = Standing::Changed { file: HookFile::Settings, revision: None, named: vec![] };
        let some = hook(vec![("claude/work", true, Standing::Runs), ("claude/home", true, changed.clone())]);
        assert!(some.sentence().text.ends_with("without asking. Not on claude/home: see below."), "{}", some.sentence().text);
        assert_eq!((some.short().as_str(), some.badge()), ("Needs a look · claude/work and claude/home", Some(Tone::Trouble)));
        assert_eq!(some.to_fix(), ["claude/home: Changed by hand. settings.json no longer has the entry Luna wrote."]);
        assert_eq!(told(&some.accounts[1]).ways, [Way::PutBack, Way::Keep("Leave it out")]);

        let effects = Effects { hooks: vec![Effect { event: "Stop".into(), runs: "x".into(), own: false, fate: Fate::NeedsReview }] };
        let left = hook(vec![("codex/main", false, Standing::Moves { effects, update: false, now: Now::Runs })]);
        assert_eq!(left.sentence().text, "It still runs on codex/main, where it is no longer ticked. No account is ticked.");
        assert_eq!(left.badge(), Some(Tone::Attention));

        let mut gone = hook(vec![("claude/work", true, Standing::Runs)]);
        gone.approved.as_mut().unwrap().stands = Program::Gone { found: Some("/opt/bin/bash".into()) };
        assert_eq!(
            gone.sentence().text,
            "Runs nowhere: bash is missing. It should run on claude/work before a tool runs, only for Bash|PowerShell."
        );
        let row = gone.told(&gone.accounts[0]);
        assert_eq!((row.word.as_str(), row.runs, row.notes), ("Does not run", false, vec!["Bash is missing.".to_owned()]));

        let why = "settings.json does not parse (line 3)".to_owned();
        let failed = hook(vec![("claude/work", true, Standing::Failed { why })]);
        assert_eq!(told(&failed.accounts[0]).notes, ["settings.json does not parse (line 3)."], "a file's name as it is written");

        let mut broken = hook(vec![]);
        broken.approved.as_mut().unwrap().broken = Some("guard.sh is not what was approved".into());
        assert_eq!(broken.sentence().text, "Runs nowhere: its approved copy was changed.");
        assert_eq!(broken.badge(), Some(Tone::Trouble));

        let edited = SharedHook { folder: Some(Folder::Changed), ..hook(vec![("claude/work", true, Standing::Runs)]) };
        assert!(edited.sentence().text.ends_with("without asking."), "what was approved goes on");
        assert_eq!((edited.short().as_str(), edited.badge()), ("Needs a look · claude/work", Some(Tone::Attention)));
        assert_eq!(
            gone.to_fix(),
            ["bash is no longer at /usr/bin/bash, found at /opt/bin/bash. This hook runs nothing until you approve."]
        );
        assert_eq!((gone.short().as_str(), gone.badge()), ("Bash is missing · claude/work", Some(Tone::Trouble)));

        let new = SharedHook { approved: None, folder: None, ..hook(vec![]) };
        assert_eq!((new.short().as_str(), new.badge()), ("Not approved yet · nobody", Some(Tone::Attention)));
        let deleted = SharedHook { approved: None, deleted: true, ..hook(vec![("claude/work", false, changed)]) };
        assert_eq!(deleted.sentence().text, "Deleted, and still in claude/work.");
    }

    #[test]
    fn a_script_shows_what_hides_and_marks_what_changed() {
        let block = |side, numbers: &str, text: &str| Block { side, numbers: numbers.into(), text: text.into(), told: false };
        let plain = |text: &str| script_lines(None, text);
        assert_eq!(plain("a\n\tb\u{202e}\n"), [block(Side::Both, "1\n2", "a\n    b\\u{202e}")]);
        assert_eq!(plain("a\r\nb\r\n"), [block(Side::Both, "1\n2", "a\nb")], "Windows' line ends");
        assert_eq!(plain("a\r\nb\n"), [block(Side::Both, "1\n2", "a\\u{d}\nb")], "one that stands out");
        assert_eq!(
            script_lines(Some("one\ntwo\nthree\nfour\n"), "one\n2\nthree\nand\nfour\n"),
            [
                block(Side::Both, "  1", "one"),
                block(Side::Gone, "−  ", "two"),
                block(Side::New, "+ 2", "2"),
                block(Side::Both, "  3", "three"),
                block(Side::New, "+ 4", "and"),
                block(Side::Both, "  5", "four"),
            ]
        );
        // One that may wrap stands alone, so that its number is by its start.
        let long = format!("# {}", "word ".repeat(30));
        let wraps = plain(&format!("a\n{long}\nexit 2\n"));
        assert_eq!(wraps.iter().map(|b| b.numbers.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
        // What could push the rest out of sight is counted.
        assert_eq!(plain(&format!("a{}b", "\n".repeat(4)))[0].text, "a\n\n\n\nb", "a few are as they are");
        let gap = plain(&format!("a\n{}b\n", " \t\n".repeat(200)));
        assert_eq!((gap[1].text.as_str(), gap[1].told, gap[1].numbers.as_str()), ("200 blank lines", true, "  2"));
        assert_eq!((gap[2].text.as_str(), gap[2].numbers.as_str()), ("b", "202"));
        assert_eq!(plain("200 blank lines")[0], block(Side::Both, "1", "200 blank lines"), "a script's own words");
        assert_eq!(plain(&format!("a{}b", "\t".repeat(90)))[0].text, "a[90 tabs]b");
        assert_eq!(plain(&format!("a{}b", " \t".repeat(90)))[0].text, "a[90 tabs and 90 spaces]b");
        assert_eq!(plain(&format!("a{}b", " ".repeat(90)))[0].text, "a[90 spaces]b");
        // A tab that is no indentation is not drawn as the spaces it is not.
        assert_eq!(plain("\t\tif grep -q 'a\tb' x;\t# c\t")[0].text, "        if grep -q 'a\\u{9}b' x;\\u{9}# c\\u{9}");
        assert_eq!(plain("a \t b")[0].text, "a \\u{9} b");
        assert_ne!(plain("'a\tb'"), plain("'a    b'"));
        for typed in ["[90 spaces]", "[90 tabs]", "[90 tabs and 90 spaces]"] {
            assert_eq!(plain(&format!("a{typed}b"))[0].text, format!("a{}b", typed.replace('[', "\\u{5b}")), "a script's own words");
        }
        // As many lines as a script can have, all of them others.
        let lines = |word: &str| format!("{word}\n").repeat(crate::shared_hooks::MAX_SCRIPT / 2);
        assert_eq!(script_lines(Some(&lines("a")), &lines("b")).len(), 2);
        assert_eq!(script_lines(None, &lines("a")).len(), 1, "one text, however many lines");
    }

    #[test]
    fn a_command_is_spelled_word_for_word() {
        assert_eq!(
            spelled(&keys(&["C:/Program Files/Git/bin/bash.exe", "C:/a/guard.sh"])),
            "\"C:/Program Files/Git/bin/bash.exe\" C:/a/guard.sh"
        );
        let line = "& \"C:/a b/pwsh.exe\" -File \"C:/a/guard.ps1\"; exit $LASTEXITCODE";
        assert_eq!(spelled(&keys(&[line])), line);
    }

    #[test]
    fn a_hook_shared_from_a_script_starts_with_its_name() {
        for (script, name) in [("Check_Paths.sh", "check-paths"), ("guard", "guard"), ("-x-.py", "x")] {
            assert_eq!(name_for(script), name);
        }
        assert_eq!((by_ending("a.PS1"), by_ending("a.txt"), by_ending("a")), (Some(Interpreter::Pwsh), None, None));
    }
}
