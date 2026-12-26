//! What the dialog says in words: the sentence that follows every choice, how
//! full an account's limits are, and when they start over. Plain data, drawn
//! in view.rs.

use super::super::choice::{FULL_ACCESS, READ_ONLY, Setting, WorkspaceWrite};
use crate::status::usage::{self, Usage, Window as Limit};
use crate::term::paste::Provider;
use crate::workspace::provider_label;

/// The sentence in parts, each said in bold or not.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sentence(pub Vec<(String, bool)>);

impl Sentence {
    fn plain(mut self, words: impl Into<String>) -> Self {
        self.0.push((words.into(), false));
        self
    }

    fn bold(mut self, words: impl Into<String>) -> Self {
        self.0.push((words.into(), true));
        self
    }

    /// The whole, and where the bold parts stand in it.
    pub(crate) fn text(&self) -> (String, Vec<std::ops::Range<usize>>) {
        let (mut text, mut bold) = (String::new(), Vec::new());
        for (words, strong) in &self.0 {
            let from = text.len();
            text.push_str(words);
            if *strong {
                bold.push(from..text.len());
            }
        }
        (text, bold)
    }
}

/// The model the chat is started on, as far as Luna can tell.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Model {
    Runs(String),
    /// One the CLI does not list: it may run another in its place.
    Asks(String),
    /// The CLI picks, and does not say which.
    Unsaid,
}

/// How a chat's work is held, as its CLI has it. Each None where no file
/// says, or Luna cannot tell. The words for it never hold the chat tighter
/// than the CLI will: what may let it go further is said, and what only the
/// CLI's own file knows is said to be that file's.
pub(super) enum Modes<'a> {
    Claude {
        mode: Option<&'a str>,
        /// Its rules let something go unasked, or may.
        allows: bool,
    },
    Codex {
        sandbox: Option<Sandbox<'a>>,
        approval: Option<&'a str>,
        reviewer: Option<&'a str>,
        /// Its command rules let something go unasked and outside the
        /// sandbox, or may.
        allows: bool,
        /// Codex asks in the chat whether the folder is trusted, and a yes
        /// brings in settings and rules the sentence knows nothing of.
        trust_open: bool,
        /// Docker blocks the sandbox the chat would run in.
        blocked: bool,
    },
}

/// What a Codex chat's commands are kept to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Sandbox<'a> {
    Reads {
        network: bool,
    },
    /// With what `[sandbox_workspace_write]` adds: None where Luna cannot tell.
    Writes(Option<WorkspaceWrite>),
    Off,
    /// A permission profile of the config's own, which may hold anything.
    Profile(&'a str),
    /// A word Luna does not know.
    Other(&'a str),
}

impl<'a> Sandbox<'a> {
    /// `sandbox_mode`, or the `default_permissions` in its place; `network`
    /// is the one picked with `read-only`.
    pub(super) fn of(set: &'a Setting, network: bool, adds: Option<WorkspaceWrite>) -> Sandbox<'a> {
        match (set.value.as_str(), set.key.is_some()) {
            (READ_ONLY, false) => Sandbox::Reads { network },
            ("workspace-write", false) => Sandbox::Writes(adds),
            (FULL_ACCESS, false) | (":danger-full-access", true) => Sandbox::Off,
            (":read-only", true) => Sandbox::Reads { network: false },
            // The profile leaves out what the config adds to the mode.
            (":workspace", true) => Sandbox::Writes(Some(WorkspaceWrite::default())),
            (name, true) => Sandbox::Profile(name),
            (word, false) => Sandbox::Other(word),
        }
    }

    fn says(self) -> String {
        match self {
            Sandbox::Reads { network: false } => "only reads files".into(),
            Sandbox::Reads { network: true } => "only reads files but reaches the network".into(),
            Sandbox::Writes(None) => "writes inside its folder and temp and whatever its settings add".into(),
            Sandbox::Writes(Some(WorkspaceWrite { folders, network })) => {
                let more = match folders {
                    0 => String::new(),
                    1 => " and in 1 more folder".into(),
                    n => format!(" and in {n} more folders"),
                };
                format!("writes inside its folder and temp{more}{}", if network { " and reaches the network" } else { "" })
            }
            Sandbox::Off => "has no sandbox".into(),
            Sandbox::Profile(name) => format!("goes by Codex's profile {name}"),
            Sandbox::Other(word) => format!("goes by the sandbox of {word}"),
        }
    }
}

pub(super) struct Facts<'a> {
    pub account: &'a str,
    /// The folder's name, and the environment it is in.
    pub folder: Option<&'a str>,
    pub place: Option<&'a str>,
    pub worktree: bool,
    /// None while the CLI's files are being read.
    pub runs: Option<(Model, Option<&'a str>, Modes<'a>)>,
    /// A file did not read, and may set what is not picked here.
    pub unread: bool,
    pub cli: Provider,
}

pub(super) fn sentence(f: &Facts<'_>) -> Sentence {
    let start = Sentence::default();
    let Some(folder) = f.folder else {
        return start.plain("Choose a folder for the chat on ").bold(f.account).plain(".");
    };
    let mut s = start.plain("A chat on ").bold(f.account).plain(" in ").bold(folder);
    if let Some(place) = f.place {
        s = s.plain(format!(" of {place}"));
    }
    if f.worktree {
        s = s.plain(", in a git worktree of its own");
    }
    let Some((model, effort, modes)) = &f.runs else { return s.plain(".") };
    s = match model {
        Model::Runs(model) => s.plain(". It runs ").bold(model.as_str()),
        Model::Asks(model) => s.plain(". It asks for ").bold(model.as_str()),
        Model::Unsaid => s.plain(format!(". It runs the model {} picks", provider_label(f.cli))),
    };
    if let Some(effort) = effort {
        s = s.plain(" at ").bold(*effort).plain(" effort");
    }
    s = s.plain(" and ").bold(does(modes, f)).plain(".");
    match modes {
        // There is nothing left that trust could loosen without a sandbox.
        Modes::Codex { trust_open: true, sandbox, .. } if *sandbox != Some(Sandbox::Off) => {
            s.plain(" This holds until the folder is trusted in the chat.")
        }
        _ => s,
    }
}

fn does(modes: &Modes<'_>, f: &Facts<'_>) -> String {
    let own = |what: &str| {
        if f.unread { format!("goes by {what} Luna could not read") } else { format!("goes by {}'s own {what}", provider_label(f.cli)) }
    };
    match *modes {
        Modes::Claude { mode, allows } => {
            let but = |held: &str, comma: &str| {
                format!("{held}{}", if allows { format!("{comma} except what its rules allow") } else { String::new() })
            };
            match mode {
                // `manual` is Claude Code's other name for it. Commands that
                // only read run unasked in every mode, and under
                // `acceptEdits` so do those that make, move and delete files.
                Some("default" | "manual") => but("asks before edits and commands that do more than read", ","),
                Some("acceptEdits") => but("changes files by itself and asks before commands that do more", ","),
                Some("plan") => but("reads and plans, and changes nothing", ""),
                Some("auto") => "has Claude Code review risky actions".into(),
                Some("dontAsk") => "never asks: what is not allowed already is refused".into(),
                Some("bypassPermissions") => "skips every permission check".into(),
                Some(other) => format!("goes by the permissions of {other}"),
                None => own("permissions"),
            }
        }
        Modes::Codex { blocked: true, .. } => "has a sandbox that Docker blocks".into(),
        Modes::Codex { sandbox, approval, reviewer, allows, .. } => {
            let held = sandbox.map_or_else(|| own("sandbox settings"), Sandbox::says);
            // An allowed command leaves the sandbox too. Without one there is
            // nothing to leave.
            let but = |held: String, comma: &str| {
                if allows && sandbox != Some(Sandbox::Off) { format!("{held}{comma} except what its rules allow") } else { held }
            };
            // Settings it only points to claim nothing to except from.
            let alone = |held: String| if sandbox.is_some() { but(held, "") } else { held };
            // Codex reads its older word `on-failure` as `on-request`.
            match (approval, reviewer) {
                (Some("never"), _) => alone(held) + ", and never asks",
                // With no sandbox there is nothing to ask more of.
                (Some("on-request" | "on-failure"), _) if sandbox == Some(Sandbox::Off) => held,
                (Some("on-request" | "on-failure"), Some("auto_review" | "guardian_subagent")) => {
                    but(held + ", and asks a reviewer model for more", ",")
                }
                (Some("on-request" | "on-failure"), Some("user")) => but(held + ", and asks you for more", ","),
                (Some("on-request" | "on-failure"), _) => but(held + ", and asks for more", ","),
                _ => alone(held),
            }
        }
    }
}

/// A limit by its name: "5-hour limit", "weekly limit", "Fable weekly limit".
fn limit_name(label: &str) -> String {
    let window = |w: &str| match w {
        "5 hours" => "5-hour limit".to_owned(),
        "week" => "weekly limit".to_owned(),
        other => format!("{other} limit"),
    };
    match label.split_once(" · ") {
        Some((of, w)) => format!("{of} {}", window(w)),
        None => window(label),
    }
}

/// How an account stands with its limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
    Quiet,
    Near,
    Out,
}

/// The end of an account's row: its fullest limit, `short` where the row
/// would have no room left for the account's name.
pub(super) fn used(u: Option<&Usage>, now_ms: u64, short: bool) -> (Level, String) {
    let Some(u) = u else { return (Level::Quiet, String::new()) };
    if u.signed_out() {
        return (Level::Out, "not signed in".into());
    }
    let refused = u.refused;
    let Some(w) = fullest(u, now_ms) else {
        let words = match u.sync {
            usage::Standing::Loading => "",
            _ if refused && short => "refused",
            _ if refused => "usage refused",
            _ if short => "not known",
            _ => "limits not known",
        };
        return (if refused { Level::Near } else { Level::Quiet }, words.into());
    };
    // Refused since it was read: said to be old, and marked.
    let old = match (refused, short) {
        (false, _) => "",
        (true, true) => ", old",
        (true, false) => ", old figure",
    };
    let percent = usage::percent(w);
    if percent >= 100 {
        let words = if short { "used up".into() } else { format!("{} used up", limit_name(&w.label)) };
        return (Level::Out, words + old);
    }
    let level = match percent {
        90.. => Level::Out,
        70.. => Level::Near,
        _ if refused => Level::Near,
        _ => Level::Quiet,
    };
    let words = if short { format!("{percent}% used") } else { format!("{percent}% of its {} used", w.label.replace(" · ", " ")) };
    (level, words + old)
}

/// The fullest limit, past none that has started over since it was read.
fn fullest(u: &Usage, now_ms: u64) -> Option<&Limit> {
    u.meter_window().filter(|w| w.reset_at.as_deref().and_then(usage::parse_instant).is_none_or(|at| at > now_ms as i64))
}

/// "at 14:20", or "Sat 26 Dec 09:00" on another day.
fn when(w: &Limit) -> Option<String> {
    let at = crate::panels::local_reset(w.reset_at.as_deref()?)?;
    Some(if at.contains(' ') { at } else { format!("at {at}") })
}

/// Under the accounts: when the chosen one's fullest limit starts over, in
/// full and as it fits a narrow list, whose row says how full it is.
pub(super) fn starts_over(u: &Usage, now_ms: u64) -> Option<(String, String)> {
    let w = fullest(u, now_ms)?;
    let when = when(w)?;
    Some((format!("Its {} starts over {when}.", limit_name(&w.label)), format!("Starts over {when}.")))
}

/// The limit that keeps a chat on the account from working now: one of the
/// whole account, not of a single model.
pub(super) fn spent(u: &Usage, now_ms: u64) -> Option<String> {
    let live = |w: &&Limit| w.reset_at.as_deref().and_then(usage::parse_instant).is_none_or(|at| at > now_ms as i64);
    let out = |w: &&Limit| matches!(w.label.as_str(), "5 hours" | "week") && usage::percent(w) >= 100;
    // The one that starts over last is the one waited for.
    let w = u
        .windows
        .iter()
        .filter(|_| u.signed_in && u.have_usage)
        .filter(live)
        .filter(out)
        .max_by_key(|w| w.reset_at.as_deref().and_then(usage::parse_instant))?;
    let again = when(w).map_or_else(String::new, |at| format!(" A chat on it can work again {at}."));
    Some(format!("has used up its {}.{again}", limit_name(&w.label)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(f: &Facts<'_>) -> String {
        sentence(f).text().0
    }

    fn claude(mode: Option<&'static str>) -> Facts<'static> {
        Facts {
            account: "claude/work",
            folder: Some("shop"),
            place: None,
            worktree: false,
            runs: Some((Model::Runs("Opus 5.6".into()), Some("high"), Modes::Claude { mode, allows: false })),
            unread: false,
            cli: Provider::Claude,
        }
    }

    #[test]
    fn the_sentence_says_every_choice() {
        let f = claude(Some("default"));
        assert_eq!(
            said(&f),
            "A chat on claude/work in shop. It runs Opus 5.6 at high effort and asks before edits and commands that do more than read."
        );
        let (text, bold) = sentence(&f).text();
        assert_eq!(
            bold.into_iter().map(|r| &text[r]).collect::<Vec<_>>(),
            ["claude/work", "shop", "Opus 5.6", "high", "asks before edits and commands that do more than read"]
        );
        let away = Facts { place: Some("dev-box"), worktree: true, ..claude(Some("plan")) };
        assert_eq!(
            said(&away),
            "A chat on claude/work in shop of dev-box, in a git worktree of its own. It runs Opus 5.6 at high effort and reads and plans, \
             and changes nothing."
        );
        assert_eq!(said(&Facts { folder: None, ..claude(None) }), "Choose a folder for the chat on claude/work.");
        assert_eq!(said(&Facts { runs: None, ..claude(None) }), "A chat on claude/work in shop.", "nothing yet of what is being read");
    }

    /// What no file says is the CLI's, what one Luna could not read may say
    /// is not known, and a model the CLI does not list is only asked for.
    #[test]
    fn the_sentence_claims_nothing_luna_does_not_know() {
        let runs = |model| Some((model, None, Modes::Claude { mode: None, allows: false }));
        let unsaid = Facts { runs: runs(Model::Unsaid), ..claude(None) };
        assert_eq!(
            said(&unsaid),
            "A chat on claude/work in shop. It runs the model Claude Code picks and goes by Claude Code's own permissions."
        );
        assert!(
            said(&Facts { unread: true, runs: runs(Model::Unsaid), ..claude(None) }).ends_with("goes by permissions Luna could not read.")
        );
        assert!(said(&Facts { runs: runs(Model::Asks("gpt-5.4".into())), ..claude(None) }).contains("It asks for gpt-5.4 and"));
    }

    #[test]
    fn a_claude_chat_says_that_rules_may_let_things_go() {
        let says = |mode, allows| does(&Modes::Claude { mode: Some(mode), allows }, &claude(None));
        assert_eq!(says("default", true), "asks before edits and commands that do more than read, except what its rules allow");
        assert_eq!(says("manual", false), "asks before edits and commands that do more than read", "another name of the same");
        assert_eq!(says("acceptEdits", true), "changes files by itself and asks before commands that do more, except what its rules allow");
        assert_eq!(says("plan", true), "reads and plans, and changes nothing except what its rules allow");
        assert_eq!(says("bypassPermissions", true), "skips every permission check");
    }

    /// Each value of `sandbox_mode` and `default_permissions` as what it is,
    /// with what the config adds to it.
    #[test]
    fn a_codex_sandbox_is_never_said_to_hold_more_than_it_does() {
        let set = |value: &str, key: Option<&str>| Setting { value: value.into(), source: "account".into(), key: key.map(Into::into) };
        let mode = |value, adds| Sandbox::of(&set(value, None), false, adds).says();
        let adds = |folders, network| Some(WorkspaceWrite { folders, network });
        assert_eq!(mode("workspace-write", adds(0, false)), "writes inside its folder and temp");
        assert_eq!(mode("workspace-write", adds(1, false)), "writes inside its folder and temp and in 1 more folder");
        assert_eq!(
            mode("workspace-write", adds(2, true)),
            "writes inside its folder and temp and in 2 more folders and reaches the network"
        );
        assert_eq!(mode("workspace-write", None), "writes inside its folder and temp and whatever its settings add");
        assert_eq!(mode("read-only", adds(2, true)), "only reads files", "they are added to workspace-write alone");
        let profile = |name| Sandbox::of(&set(name, Some("default_permissions")), false, adds(2, true)).says();
        assert_eq!(profile(":danger-full-access"), "has no sandbox");
        assert_eq!(profile(":read-only"), "only reads files");
        assert_eq!(profile(":workspace"), "writes inside its folder and temp");
        assert_eq!(profile("web-build"), "goes by Codex's profile web-build");
        assert_eq!(profile("danger-full-access"), "goes by Codex's profile danger-full-access", "a name of the config's own");
    }

    #[test]
    fn a_codex_chat_says_its_sandbox_and_who_is_asked() {
        let codex = |sandbox, approval, reviewer, blocked| {
            does(
                &Modes::Codex { sandbox, approval, reviewer, allows: false, trust_open: false, blocked },
                &Facts { cli: Provider::Codex, ..claude(None) },
            )
        };
        let (read, ask) = (Some(Sandbox::Reads { network: false }), Some("on-request"));
        assert_eq!(codex(read, ask, Some("user"), false), "only reads files, and asks you for more");
        assert_eq!(codex(read, ask, Some("auto_review"), false), "only reads files, and asks a reviewer model for more");
        assert_eq!(codex(read, ask, None, false), "only reads files, and asks for more");
        assert_eq!(codex(read, Some("on-failure"), None, false), "only reads files, and asks for more", "an older word for the same");
        assert_eq!(codex(read, Some("never"), None, false), "only reads files, and never asks");
        assert_eq!(codex(Some(Sandbox::Off), ask, Some("user"), false), "has no sandbox");
        assert_eq!(codex(None, None, None, false), "goes by Codex's own sandbox settings");
        assert_eq!(codex(None, None, None, true), "has a sandbox that Docker blocks");
        assert_eq!(Sandbox::Reads { network: true }.says(), "only reads files but reaches the network");
    }

    /// A command a rule allows runs outside the sandbox and unasked, also
    /// where Codex never asks. What a trusted project may add is said to be
    /// still to come.
    #[test]
    fn a_codex_chat_says_that_rules_and_trust_may_let_things_go() {
        let codex = |sandbox, approval, trust_open| {
            let modes = Modes::Codex { sandbox, approval, reviewer: Some("user"), allows: true, trust_open, blocked: false };
            let says = does(&modes, &Facts { cli: Provider::Codex, ..claude(None) });
            let whole = said(&Facts { cli: Provider::Codex, runs: Some((Model::Unsaid, None, modes)), ..claude(None) });
            (says, whole)
        };
        let (read, ask) = (Some(Sandbox::Reads { network: false }), Some("on-request"));
        assert_eq!(codex(read, ask, false).0, "only reads files, and asks you for more, except what its rules allow");
        assert_eq!(codex(read, Some("never"), false).0, "only reads files except what its rules allow, and never asks");
        assert_eq!(codex(read, None, false).0, "only reads files except what its rules allow");
        for approval in [None, Some("never")] {
            assert!(!codex(None, approval, false).0.contains("rules allow"), "nothing is said that they go over");
        }
        assert_eq!(codex(Some(Sandbox::Off), ask, true), codex(Some(Sandbox::Off), ask, false), "nothing holds it");
        let until = " This holds until the folder is trusted in the chat.";
        assert!(codex(read, ask, true).1.ends_with(&format!(" allow.{until}")));
        assert!(!codex(read, ask, false).1.contains(until));
    }

    fn account(windows: &[(&str, f64, &str)]) -> Usage {
        let mut u = Usage::new(Provider::Claude, "work".into(), "/accounts/work".into());
        (u.signed_in, u.answered, u.have_usage, u.sync) = (true, true, true, usage::Standing::Ready);
        u.windows = windows
            .iter()
            .map(|(label, used, at)| Limit { label: (*label).into(), short: "W".into(), used: *used, reset_at: Some((*at).into()) })
            .collect();
        u
    }

    #[test]
    fn an_accounts_row_says_its_fullest_limit() {
        let (later, now) = ("2026-12-26T09:00:00Z", usage::parse_instant("2026-12-24T09:00:00Z").unwrap() as u64);
        let row = |w: &[(&str, f64, &str)]| used(Some(&account(w)), now, false);
        assert_eq!(row(&[("5 hours", 0.2, later), ("week", 0.52, later)]), (Level::Quiet, "52% of its week used".into()));
        assert_eq!(row(&[("5 hours", 0.76, later), ("week", 0.52, later)]), (Level::Near, "76% of its 5 hours used".into()));
        assert_eq!(row(&[("Fable · week", 1., later)]), (Level::Out, "Fable weekly limit used up".into()));
        // Short, the limit's name gives way to the account's.
        let short = |w: &[(&str, f64, &str)]| used(Some(&account(w)), now, true);
        assert_eq!(short(&[("Fable · week", 0.88, later)]), (Level::Near, "88% used".into()));
        assert_eq!(short(&[("5 hours", 1., later)]), (Level::Out, "used up".into()));
        // Refused since: the figure is said to be old, and marked.
        let mut old = account(&[("week", 0.52, later)]);
        old.refused = true;
        assert_eq!(used(Some(&old), now, false), (Level::Near, "52% of its week used, old figure".into()));
        old.sync = usage::Standing::Throttled;
        assert_eq!(used(Some(&old), now, true), (Level::Near, "52% used, old".into()));
        old.windows.clear();
        assert_eq!(used(Some(&old), now, false), (Level::Near, "usage refused".into()));
        // One that has started over since says nothing of now.
        assert_eq!(row(&[("5 hours", 1., "2026-12-24T08:00:00Z")]), (Level::Quiet, "limits not known".into()));
        assert_eq!(used(None, now, false), (Level::Quiet, String::new()));
        let mut out = account(&[]);
        out.signed_in = false;
        assert_eq!(used(Some(&out), now, false), (Level::Out, "not signed in".into()));
        // One model's limit does not keep the account from working.
        assert_eq!(spent(&account(&[("Fable · week", 1., later)]), now), None);
        assert!(
            spent(&account(&[("week", 1., later)]), now).unwrap().starts_with("has used up its weekly limit. A chat on it can work again ")
        );
    }
}
