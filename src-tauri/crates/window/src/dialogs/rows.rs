//! The background helpers a chat's agent runs, as the window lists them and
//! as a delete of the chat weighs them: the core's rows (`background_helpers`,
//! background/rows.rs), which chat each hangs from, what a person reads of
//! its state, and what deleting the chat does to each. Ported from
//! src/features/agents/ (background.store, helperSummary) and
//! chats/helperDeletes.ts, less the moves 0.20 cut.

use crate::state::Status;
use serde::Deserialize;
use std::collections::HashMap;

/// What the core's refusal to delete a chat's session says when the id is a
/// helper it still holds for an opening (pty/control.rs `refuse_a_helper`).
pub const HELD_AS_HELPER: &str = "is still a helper being opened as a chat";

/// A helper that runs with no row of its own.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Helper {
    pub id: String,
    pub parent: Option<String>,
    pub name: String,
    pub provider: String,
    /// working, waiting, question, idle...
    pub state: String,
    pub ask: Option<Ask>,
    pub account: String,
    pub model: Option<String>,
    pub effort: String,
    pub started_ms: i64,
    pub turn_started_ms: Option<i64>,
    /// Between turns, what its turns left running: what Stop ends then.
    pub left_running: Vec<String>,
    /// Being opened as a chat: the core holds it until a window says how
    /// the row came out (workspace.rs `settle_openings`).
    pub promoting: bool,
    pub last_activity_ms: Option<i64>,
    /// The first line of what it was spawned on.
    pub task: Option<String>,
    /// The chat at the top of its line, `parent` managing it; None with no
    /// chat above it.
    pub top: Option<String>,
    /// The person's chats waiting on it that are not above it.
    pub watched_by: Vec<String>,
}

/// What a session waits on a person for.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Ask {
    pub kind: String,
    pub questions: Vec<Question>,
    pub tool: Option<String>,
    pub detail: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Question {
    pub text: String,
}

impl Helper {
    pub fn label(&self) -> &str {
        if self.name.is_empty() { &self.id } else { &self.name }
    }

    /// It waits on an answer to go on.
    pub fn asks(&self) -> bool {
        self.state == "question" || self.state == "waiting"
    }

    /// Whether a turn runs, or it waits on an answer: Open as chat and Delete
    /// wait for it to end.
    pub fn busy(&self) -> bool {
        self.state == "working" || self.state == "starting" || self.asks()
    }

    /// The groups used to count helpers in the pane's single chip.
    pub fn tab(&self) -> Option<Tab> {
        match self.state.as_str() {
            "starting" | "working" | "background" | "question" | "waiting" => Some(Tab::Working),
            "idle" => Some(Tab::Idle),
            _ => None,
        }
    }

    /// "sonnet · medium · team".
    pub fn setup_line(&self) -> String {
        [self.model.clone().unwrap_or_else(|| "default model".into()), self.effort.clone(), self.account.clone()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// Its state as a chat's status shows it, and the word its capsule
    /// says: at work, asking (its turn waits on the answer), between turns
    /// with a job left running, or resting.
    pub fn status(&self) -> (Status, &'static str) {
        match self.state.as_str() {
            _ if self.asks() || self.ask.is_some() => (Status::Waiting, "WAITING"),
            "working" => (Status::Working, "WORKING"),
            "starting" => (Status::Working, "STARTING"),
            "background" => (Status::Background, "JOB RUNS"),
            "exited" => (Status::Resting, "GONE"),
            _ => (Status::Resting, "IDLE"),
        }
    }

    /// How long its turn has run: "4m"; None between turns.
    pub fn turn_line(&self, now: i64) -> Option<String> {
        self.turn_started_ms.filter(|t| *t != 0 && self.busy()).map(|t| since(t, now))
    }

    /// What it is doing now, as far as Luna sees: "active 5s ago" at work,
    /// "asks a question", "idle for 20m" off the last thing it did.
    pub fn now_line(&self, now: i64) -> String {
        let last = self.last_activity_ms.filter(|t| *t != 0);
        match self.state.as_str() {
            _ if self.asks() => state_label(&self.state).to_owned(),
            "working" | "starting" => match last {
                Some(t) => format!("{}, active {} ago", state_label(&self.state), since(t, now)),
                None => state_label(&self.state).to_owned(),
            },
            "background" => "between turns, a job it started still runs".to_owned(),
            "idle" => match last {
                Some(t) => format!("idle for {}", since(t, now)),
                None => format!("idle, up {}", since(self.started_ms, now)),
            },
            other => state_label(other).to_owned(),
        }
    }

    /// "managed by <parent> · chat <top>"; for a chat's own helper, the
    /// parent and the top one chat, "managed by chat <top>"; under a helper
    /// whose chat was deleted, "managed by <parent> · no chat above it".
    /// None with no parent.
    pub fn managed_line(&self, names: &Names) -> Option<String> {
        let parent = self.parent.as_deref()?;
        Some(match self.top.as_deref() {
            None => format!("managed by {} · no chat above it", names.of(parent)),
            Some(top) if top == parent => format!("managed by chat {}", names.of(top)),
            Some(top) => format!("managed by {} · chat {}", names.of(parent), names.of(top)),
        })
    }

    /// Whose it is, on one line, as 0.19's list said it: who watches it,
    /// then who manages it; a helper's helper says who manages it first,
    /// a chat's own helper last, as the chat it is listed under says it
    /// already. None with nothing to say.
    pub fn ownership_line(&self, names: &Names) -> Option<String> {
        let watched = (!self.watched_by.is_empty())
            .then(|| format!("watched by {}", self.watched_by.iter().map(|c| names.of(c)).collect::<Vec<_>>().join(", ")));
        let managed = self.managed_line(names);
        let first = self.parent.is_some() && self.parent != self.top;
        let parts = if first { [managed, watched] } else { [watched, managed] };
        let line = parts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        (!line.is_empty()).then_some(line)
    }

    /// What a helper asks, on one line.
    pub fn ask_line(&self) -> Option<String> {
        let a = self.ask.as_ref()?;
        let line = if a.kind == "permission" {
            [a.tool.clone(), a.detail.clone()].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(": ")
        } else {
            a.questions.iter().map(|q| q.text.clone()).collect::<Vec<_>>().join(" · ")
        };
        (!line.is_empty()).then_some(line)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Working,
    Waiting,
    Idle,
}

/// A state as a person reads it.
pub fn state_label(state: &str) -> &str {
    match state {
        "starting" => "starting",
        "working" => "working",
        "waiting" => "asks for permission",
        "question" => "asks a question",
        "idle" => "done",
        "background" => "a job still runs",
        "exited" => "gone",
        other => other,
    }
}

/// How long since `at`: "40s", "4m", "1h 12m".
pub fn since(at: i64, now: i64) -> String {
    let s = ((now - at).max(0) as f64 / 1000.0).round() as i64;
    if s < 60 {
        return format!("{s}s");
    }
    let m = s / 60;
    if m < 60 {
        return format!("{m}m");
    }
    let (h, rest) = (m / 60, m % 60);
    if rest > 0 { format!("{h}h {rest}m") } else { format!("{h}h") }
}

/// The helpers a tab lists. Idle includes jobs left running and gone helpers.
pub fn in_tab(helpers: &[Helper], tab: Tab) -> Vec<&Helper> {
    helpers.iter().filter(|h| helper_tab(h) == tab).collect()
}

fn helper_tab(helper: &Helper) -> Tab {
    if helper.asks() {
        Tab::Waiting
    } else if helper.busy() {
        Tab::Working
    } else {
        Tab::Idle
    }
}

/// Helper turns in progress and helper turns paused for operator input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HelperCounts {
    pub working: usize,
    pub waiting: usize,
}

impl HelperCounts {
    pub fn of(helpers: &[Helper]) -> Self {
        Self {
            working: helpers.iter().filter(|h| helper_tab(h) == Tab::Working).count(),
            waiting: helpers.iter().filter(|h| helper_tab(h) == Tab::Waiting).count(),
        }
    }

    pub fn labels(self, compact: bool) -> (String, Option<String>) {
        let Self { working, waiting } = self;
        if compact {
            (working.to_string(), (waiting > 0).then(|| format!("!{waiting}")))
        } else {
            (format!("{working} working"), (waiting > 0).then(|| format!("{waiting} waiting for you")))
        }
    }
}

/// Start with running turns, then questions and permissions, then Idle.
pub fn default_tab(helpers: &[Helper]) -> Tab {
    let counts = HelperCounts::of(helpers);
    if counts.working > 0 {
        Tab::Working
    } else if counts.waiting > 0 {
        Tab::Waiting
    } else {
        Tab::Idle
    }
}

/// What a helper hangs from: its parent, or up through helpers (which have
/// no rows) to the first that is not one. None when the line ends with no
/// parent at all.
fn root_in<'a>(h: &'a Helper, by_id: &HashMap<&'a str, &'a Helper>) -> Option<&'a str> {
    let mut parent = h.parent.as_deref();
    // The core caps a line at a few generations; this only guards a loop.
    for _ in 0..16 {
        let Some(p) = parent else { break };
        match by_id.get(p) {
            Some(up) => parent = up.parent.as_deref(),
            None => return Some(p),
        }
    }
    parent
}

/// What a chat's pane says of its helpers (`helpers`, every one under it),
/// as 0.19's pill did: "2 working · 1 idle · !1 asks", only the parts there
/// are, or in a pane with no room (`compact`) how many there are and how
/// many ask, "3 !1"; None with no helper. One that asks counts as working
/// too: its turn waits on the answer.
pub fn chip(helpers: &[Helper], compact: bool) -> Option<String> {
    let working = helpers.iter().filter(|h| h.tab() == Some(Tab::Working)).count();
    let idle = helpers.iter().filter(|h| h.tab() == Some(Tab::Idle)).count();
    let asks = helpers.iter().filter(|h| h.asks()).count();
    if compact {
        let ask = if asks > 0 { format!(" !{asks}") } else { String::new() };
        return (working + idle > 0).then(|| format!("{}{ask}", working + idle));
    }
    let mut parts = Vec::new();
    if working > 0 {
        parts.push(format!("{working} working"));
    }
    if idle > 0 {
        parts.push(format!("{idle} idle"));
    }
    if asks > 0 {
        parts.push(format!("!{asks} asks"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The sessions' names as the helpers' list shows them: a chat's row name,
/// a helper's name, else its id.
pub struct Names(HashMap<String, String>);

impl Names {
    pub fn new<'a>(chats: impl IntoIterator<Item = (&'a str, &'a str)>, helpers: &[Helper]) -> Names {
        let mut names: HashMap<String, String> = helpers.iter().map(|h| (h.id.clone(), h.label().to_owned())).collect();
        for (id, name) in chats.into_iter().filter(|(_, name)| !name.is_empty()) {
            names.insert(id.to_owned(), name.to_owned());
        }
        Names(names)
    }

    pub fn of(&self, id: &str) -> String {
        self.0.get(id).cloned().unwrap_or_else(|| id.to_owned())
    }
}

/// The helpers hanging from chat `parent`, its helpers' helpers with them.
pub fn helpers_under(all: &[Helper], parent: &str) -> Vec<Helper> {
    let by_id: HashMap<&str, &Helper> = all.iter().map(|h| (h.id.as_str(), h)).collect();
    all.iter().filter(|h| root_in(h, &by_id) == Some(parent)).cloned().collect()
}

/// What deleting a helper's chat does to it: what it is doing and what its
/// worktree holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: String,
    pub name: String,
    /// What a delete would cut off, in words; None when it is done.
    pub working: Option<String>,
}

/// What the core says a helper has at stake in a delete
/// (`background_at_stake`).
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct AtStake {
    pub id: String,
    pub working: Option<String>,
}

/// A state as a person reads it, for one that is at work.
fn working_word(state: &str) -> Option<&'static str> {
    match state {
        "working" => Some("working"),
        "waiting" => Some("asks for permission"),
        "question" => Some("asks a question"),
        "background" => Some("a job it started still runs"),
        _ => None,
    }
}

/// Each helper with what it has at stake, from its row and the core's look
/// (`stake`, empty until it is in).
pub fn lines(helpers: &[Helper], stake: &HashMap<String, AtStake>) -> Vec<Line> {
    helpers
        .iter()
        .map(|h| {
            let s = stake.get(&h.id);
            Line {
                id: h.id.clone(),
                name: h.label().to_owned(),
                working: s.and_then(|s| s.working.clone()).or_else(|| working_word(&h.state).map(str::to_owned)),
            }
        })
        .collect()
}

/// What the person ticked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Choices {
    /// Delete the chat's helpers at all.
    pub with_helpers: bool,
    /// Stop and delete the ones still working too.
    pub stop_working: bool,
}

/// One helper's delete, and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Deletion {
    pub id: String,
    pub stop_working: bool,
}

/// The helpers to delete and how; the rest are left to go by themselves once
/// idle. A helper at work is stopped only with a yes of its own (the core
/// holds the same line, agents/teardown.rs `delete_by_user`). Only what the
/// dialog listed (`shown`): a helper spawned under the chat since was never
/// shown.
pub fn deletions(lines: &[Line], c: Choices, shown: &[String]) -> Vec<Deletion> {
    if !c.with_helpers {
        return Vec::new();
    }
    lines
        .iter()
        .filter(|l| shown.contains(&l.id))
        .filter(|l| l.working.is_none() || c.stop_working)
        .map(|l| Deletion { id: l.id.clone(), stop_working: l.working.is_some() && c.stop_working })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper(id: &str, parent: Option<&str>, state: &str) -> Helper {
        Helper { id: id.into(), parent: parent.map(str::to_owned), state: state.into(), name: id.into(), ..Helper::default() }
    }

    #[test]
    fn a_chats_chip_counts_its_helpers_by_what_they_do() {
        assert_eq!(chip(&[], false), None);
        let all = [
            helper("h1", Some("chat-a"), "working"),
            helper("h2", Some("chat-a"), "question"),
            helper("h3", Some("chat-a"), "idle"),
            helper("h4", Some("chat-a"), "background"),
            helper("h5", Some("chat-a"), "exited"),
        ];
        assert_eq!(chip(&all, false).as_deref(), Some("3 working · 1 idle · !1 asks"));
        assert_eq!(chip(&all, true).as_deref(), Some("4 !1"));
        assert_eq!(chip(&all[2..3], false).as_deref(), Some("1 idle"));
        assert_eq!(chip(&all[2..3], true).as_deref(), Some("1"));
        assert_eq!(chip(&all[4..], false), None, "one that is gone is not counted");
        assert_eq!(chip(&all[4..], true), None);
    }

    #[test]
    fn a_helpers_helper_hangs_from_the_chat_at_the_top() {
        let all = [
            helper("h1", Some("chat-a"), "idle"),
            helper("h2", Some("h1"), "working"),
            helper("h3", Some("chat-b"), "idle"),
            helper("h4", None, "idle"),
        ];
        let ids = |chat| helpers_under(&all, chat).into_iter().map(|h| h.id).collect::<Vec<_>>();
        assert_eq!(ids("chat-a"), ["h1", "h2"]);
        assert_eq!(ids("chat-b"), ["h3"]);
        assert!(ids("chat-c").is_empty());
    }

    #[test]
    fn a_helpers_line_says_who_manages_and_who_watches_it() {
        let all = [helper("h1", Some("chat-a"), "idle"), helper("h2", Some("h1"), "working")];
        let names = Names::new([("chat-a", "Parser"), ("chat-b", "Notes"), ("chat-c", "")], &all);
        let mut own = all[0].clone();
        own.top = Some("chat-a".into());
        assert_eq!(own.ownership_line(&names).as_deref(), Some("managed by chat Parser"));
        own.watched_by = vec!["chat-b".into(), "chat-c".into()];
        assert_eq!(own.ownership_line(&names).as_deref(), Some("watched by Notes, chat-c · managed by chat Parser"));
        // A helper's helper: who manages it first.
        let mut sub = all[1].clone();
        sub.top = Some("chat-a".into());
        sub.watched_by = vec!["chat-b".into()];
        assert_eq!(sub.ownership_line(&names).as_deref(), Some("managed by h1 · chat Parser · watched by Notes"));
        // Its chat deleted, the helper above left alone.
        sub.top = None;
        sub.watched_by.clear();
        assert_eq!(sub.ownership_line(&names).as_deref(), Some("managed by h1 · no chat above it"));
        assert_eq!(helper("h0", None, "idle").ownership_line(&names), None);
    }

    #[test]
    fn the_tabs_partition_helpers_and_match_the_pill_counts() {
        let all = [
            helper("a", None, "working"),
            helper("b", None, "question"),
            helper("c", None, "idle"),
            helper("d", None, "exited"),
            helper("e", None, "background"),
        ];
        let names = |t| in_tab(&all, t).into_iter().map(|h| h.id.clone()).collect::<Vec<_>>();
        assert_eq!(names(Tab::Working), ["a"]);
        assert_eq!(names(Tab::Waiting), ["b"]);
        assert_eq!(names(Tab::Idle), ["c", "d", "e"]);
        assert_eq!(HelperCounts::of(&all), HelperCounts { working: 1, waiting: 1 });
        assert_eq!(default_tab(&all), Tab::Working);
        assert_eq!(default_tab(&all[1..]), Tab::Waiting);
        assert_eq!(default_tab(&all[2..]), Tab::Idle);
        assert!(all[0].busy() && all[1].busy() && !all[2].busy());
    }

    #[test]
    fn times_read_as_the_page_read_them() {
        assert_eq!(since(0, 40_000), "40s");
        assert_eq!(since(0, 4 * 60_000), "4m");
        assert_eq!(since(0, 72 * 60_000), "1h 12m");
        assert_eq!(since(0, 120 * 60_000), "2h");
    }

    #[test]
    fn a_helper_says_what_it_does_now_and_how_long_its_turn_has_run() {
        let mut h = helper("a", None, "working");
        h.turn_started_ms = Some(1_000);
        h.last_activity_ms = Some(236_000);
        assert_eq!(h.status(), (Status::Working, "WORKING"));
        assert_eq!(h.turn_line(241_000).as_deref(), Some("4m"));
        assert_eq!(h.now_line(241_000), "working, active 5s ago");
        // Asking: its turn waits on the answer.
        h.state = "question".into();
        assert_eq!(h.status(), (Status::Waiting, "WAITING"));
        assert_eq!(h.now_line(241_000), "asks a question");
        // Between turns, a job of its own left running.
        h.state = "background".into();
        h.turn_started_ms = None;
        assert_eq!(h.status(), (Status::Background, "JOB RUNS"));
        assert_eq!(h.turn_line(241_000), None);
        // Done: idle since the last thing it did, or up since it started.
        h.state = "idle".into();
        h.turn_started_ms = Some(1_000);
        assert_eq!(h.turn_line(241_000), None, "no turn runs");
        assert_eq!(h.status(), (Status::Resting, "IDLE"));
        assert_eq!(h.now_line(1_436_000), "idle for 20m");
        h.last_activity_ms = None;
        assert_eq!(h.now_line(720_000), "idle, up 12m");
    }

    #[test]
    fn a_delete_stops_the_working_only_when_told() {
        let busy = helper("busy", Some("c"), "working");
        let done = helper("done", Some("c"), "idle");
        let stake = HashMap::from([("done".to_owned(), AtStake { id: "done".into(), working: None })]);
        let l = lines(&[busy, done], &stake);
        assert_eq!(l[0].working.as_deref(), Some("working"));
        assert_eq!(l[1].working, None);
        let shown = vec!["busy".to_owned(), "done".to_owned()];
        // Nothing ticked: no helper goes.
        assert!(deletions(&l, Choices::default(), &shown).is_empty());
        // Helpers alone: the one at work is left to finish.
        let c = Choices { with_helpers: true, ..Choices::default() };
        let d = deletions(&l, c, &shown);
        assert_eq!(d, [Deletion { id: "done".into(), stop_working: false }]);
        // Stopping it is a yes of its own.
        let c = Choices { with_helpers: true, stop_working: true };
        let d = deletions(&l, c, &shown);
        assert_eq!(d.len(), 2);
        assert!(d[0].stop_working && !d[1].stop_working);
        // A helper spawned since was never shown.
        assert_eq!(deletions(&l, c, &["done".to_owned()]).len(), 1);
    }
}
