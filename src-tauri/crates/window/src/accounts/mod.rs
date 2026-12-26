//! The accounts: a list of all of them, in every place, and the page of the
//! one chosen. Its page says in a sentence how it stands (state.rs), then has
//! its limits, who may use it, its settings, hooks and trusted folders
//! (page.rs). What is read and asked of a place is that place's own
//! (place.rs), and so are the windows an action opens over the panel: the
//! checked editor of a CLI's settings file (editor.rs), and the CLI's login in
//! a terminal pane (login.rs).
//!
//! The limits are asked as the window opens and on Refresh, never on a
//! timer: their reset times are said as the clock time they fall on, which
//! stays true while the window is up, and a limit past its time is said to
//! have started over.

pub(crate) mod editor;

mod login;
mod page;
mod place;
mod state;
mod view;

pub(crate) use editor::Written;
#[cfg(test)]
pub(crate) use place::{LimitsState, Place};
pub use view::AccountsPanel;

use crate::kit::{self as ui, Gel, Tipped};
use crate::panels::Provider;
use crate::theme::Palette;
use gpui::{Div, InteractiveElement, ParentElement, SharedString, Stateful, Styled, div};
use serde::Deserialize;

/// Over a settings file that the next copy of the shared settings replaces.
pub(crate) const COPIED: &str = "This account copies its settings from another, and a copy replaces this file. Change it in that account.";

/// An account (`AccountInfo`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Account {
    pub provider: Provider,
    pub name: String,
    pub path: String,
    pub blocked: Option<Block>,
}

impl Account {
    /// The name it goes by everywhere: `claude/work`.
    pub fn full(&self) -> String {
        format!("{}/{}", self.provider.key(), self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub reason: String,
    pub last_seen_at_ms: i64,
}

/// An account's folder as the Delete... question names it
/// (`account_identity`): its path, and its identity on the drive.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct Identity {
    pub path: String,
    pub id: String,
}

/// Both links are captured before consent. Only This PC receives the
/// selector revision, never an environment.
#[derive(Clone)]
pub(crate) struct AccountRename {
    pub scope: crate::host::Attachment,
    pub native: crate::host::Attachment,
    pub provider: crate::term::paste::Provider,
    pub from: String,
    pub to: String,
    pub identity: Identity,
}

#[derive(Deserialize)]
pub(crate) struct SelectorReview {
    pub revision: String,
    pub from: Vec<String>,
    pub to: Vec<String>,
}

impl AccountRename {
    pub fn review(&self) -> crate::host::Answer<Option<SelectorReview>> {
        crate::panels::ask(&self.native, crate::panels::cmd::ACCOUNT_SELECTORS, self.names())
    }

    pub fn names(&self) -> serde_json::Value {
        serde_json::json!({"provider": self.provider, "name": self.from, "to": self.to})
    }
}

/// Where the accounts live (`AccountsRootInfo`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct AccountsRoot {
    pub path: String,
    pub is_default: bool,
}

/// The question before another accounts folder, here and in Settings: its
/// title, what it says and its yes. `own`: back to Luna's.
pub(crate) fn root_question(own: bool, now: Option<&AccountsRoot>) -> (&'static str, String, &'static str) {
    let to = if own { "its own folder" } else { "the new folder" };
    let now = now.map(|root| format!("\n\nNow: {}", root.path)).unwrap_or_default();
    let body = format!(
        "Luna then lists the accounts it finds in {to}: Claude Code's in anthropic, Codex's in openai. It moves nothing. To keep the \
         accounts you have, move their folders there first. Running sessions stay where they are.{now}"
    );
    if own { ("Use Luna's own accounts folder?", body, "Use it") } else { ("Choose another accounts folder?", body, "Choose…") }
}

fn badge(p: &Palette, provider: Provider) -> Div {
    let gel = match provider {
        Provider::Claude => Gel::claude(p),
        Provider::Codex => Gel::codex(p),
    };
    ui::capsule_gel(gel, false, provider.label())
}

fn label(id: impl Into<SharedString>, p: &Palette, text: impl Into<SharedString>, path: bool, tips: bool) -> Stateful<Div> {
    let text = text.into();
    let line = if path { ui::path_text(p, text.clone()) } else { div().truncate().child(text.clone()) };
    line.id(id.into()).min_w_0().tip(tips, p, vec![text])
}

fn path_label(id: &'static str, p: &Palette, paths: crate::SessionPaths, path: &str, tips: bool) -> Stateful<Div> {
    ui::target_path(p, paths, path).id(id).tip(tips, p, vec![paths.full_display(path).into_owned().into()])
}

/// One usage window: what it is, how full (0 to 1), when it resets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageWindow {
    pub label: String,
    /// The one model it is for; None: all of the account's use counts.
    pub only: Option<String>,
    pub used: f32,
    pub resets_at: Option<String>,
}

impl UsageWindow {
    /// Whether it started over since it was read, so that `used` is of before.
    fn started_over(&self, now_ms: u64) -> bool {
        let at = self.resets_at.as_deref().and_then(|at| at.parse::<jiff::Timestamp>().ok());
        at.is_some_and(|at| at.as_millisecond() <= now_ms as i64)
    }
}

/// An account's limits, either CLI's, as the window shows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Limits {
    pub signed_in: bool,
    pub email: Option<String>,
    pub plan: Option<String>,
    pub have_usage: bool,
    pub windows: Vec<UsageWindow>,
    /// When the numbers were taken, in milliseconds since the epoch.
    pub fetched_at_ms: Option<f64>,
    pub stale: bool,
    pub refresh_error: Option<String>,
    pub rate_limited: bool,
    /// The service refused to report usage and has not answered since: the
    /// numbers, if any, are old.
    pub usage_refused: bool,
}

/// Claude Code's (`AccountLimitsDto`).
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct ClaudeLimits {
    signed_in: bool,
    email: Option<String>,
    plan: Option<String>,
    have_usage: bool,
    h5: Option<f32>,
    week: Option<f32>,
    reset_h5: Option<String>,
    reset_week: Option<String>,
    scoped: Vec<Row>,
    other: Vec<Row>,
    fetched_at_ms: Option<f64>,
    stale: bool,
    refresh_error: Option<String>,
    rate_limited: Option<u64>,
    usage_refused: bool,
}

/// Codex's (`CodexLimitsDto`).
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct CodexLimits {
    signed_in: bool,
    email: Option<String>,
    plan: Option<String>,
    have_usage: bool,
    windows: Vec<Row>,
    fetched_at_ms: Option<f64>,
    stale: bool,
    rate_limited: Option<u64>,
    usage_refused: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Row {
    label: String,
    used: f32,
    resets_at: Option<String>,
}

impl Row {
    fn window(self) -> UsageWindow {
        UsageWindow { label: self.label, only: None, used: self.used, resets_at: self.resets_at }
    }
}

impl Limits {
    /// The answer to `account_limits` or `codex_limits`, by the account's CLI.
    pub fn read(provider: Provider, value: serde_json::Value) -> Result<Limits, String> {
        let bad = |e: serde_json::Error| format!("limits the window cannot read: {e}");
        Ok(match provider {
            Provider::Claude => {
                let l: ClaudeLimits = serde_json::from_value(value).map_err(bad)?;
                let mut windows = Vec::new();
                if let Some(used) = l.h5 {
                    windows.push(UsageWindow { label: "5 hours".into(), only: None, used, resets_at: l.reset_h5 });
                }
                if let Some(used) = l.week {
                    windows.push(UsageWindow { label: "Weekly".into(), only: None, used, resets_at: l.reset_week });
                }
                windows.extend(l.scoped.into_iter().map(|r| UsageWindow {
                    label: format!("Weekly ({})", r.label),
                    only: Some(r.label),
                    used: r.used,
                    resets_at: r.resets_at,
                }));
                windows.extend(l.other.into_iter().map(Row::window));
                Limits {
                    signed_in: l.signed_in,
                    email: l.email,
                    plan: l.plan,
                    have_usage: l.have_usage,
                    windows,
                    fetched_at_ms: l.fetched_at_ms,
                    stale: l.stale,
                    refresh_error: l.refresh_error,
                    rate_limited: l.rate_limited.is_some(),
                    usage_refused: l.usage_refused,
                }
            }
            Provider::Codex => {
                let l: CodexLimits = serde_json::from_value(value).map_err(bad)?;
                Limits {
                    signed_in: l.signed_in,
                    email: l.email,
                    plan: l.plan,
                    have_usage: l.have_usage,
                    windows: l.windows.into_iter().map(Row::window).collect(),
                    fetched_at_ms: l.fetched_at_ms,
                    stale: l.stale,
                    refresh_error: None,
                    rate_limited: l.rate_limited.is_some(),
                    usage_refused: l.usage_refused,
                }
            }
        })
    }

    /// Why there are no numbers to show, or why those shown are old.
    pub fn usage_note(&self, who: &str) -> Option<String> {
        if self.usage_refused {
            let old = if self.have_usage { " The figures here are old." } else { "" };
            let site = if who == "OpenAI" { "chatgpt.com" } else { "claude.ai" };
            return Some(format!(
                "{who} refused to report its usage (403).{old} Refresh asks again. If it stays refused, sign in to it again, or check the \
                 account on {site}."
            ));
        }
        if self.have_usage {
            return None;
        }
        Some(match (self.stale, self.rate_limited) {
            (true, _) if self.refresh_error.is_some() => "Its sign-in could not be renewed.".into(),
            (true, _) => "Its sign-in is renewed at its next use.".into(),
            (false, true) => format!("{who} answers no more questions about it for now. Try again in some minutes."),
            (false, false) => format!("{who} has said nothing about it yet."),
        })
    }

    /// The fullest window, 0 to 1.
    #[cfg(test)]
    pub fn worst(&self) -> f32 {
        self.windows.iter().map(|w| w.used).fold(0., f32::max)
    }
}

/// Which account's settings file the others of its CLI copy
/// (`SyncStateDto`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncState {
    pub claude: Option<String>,
    pub codex: Option<String>,
    pub on_start: bool,
}

impl SyncState {
    pub fn parent(&self, p: Provider) -> Option<&str> {
        match p {
            Provider::Claude => self.claude.as_deref(),
            Provider::Codex => self.codex.as_deref(),
        }
    }
}

/// What a sync did (`SyncReportDto`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SyncReport {
    pub synced: Vec<String>,
    pub failed: Vec<String>,
}

impl SyncReport {
    pub fn said(&self) -> String {
        let n = self.synced.len();
        if self.failed.is_empty() {
            format!("Copied to {n} account{}.", if n == 1 { "" } else { "s" })
        } else {
            format!("Copied to {n}. Not copied: {}", self.failed.join("; "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn either_clis_limits_read_as_one_list_of_windows() {
        let claude = Limits::read(
            Provider::Claude,
            json!({ "signedIn": true, "plan": "Max", "haveUsage": true, "h5": 0.25, "week": 0.5, "resetH5": "2026-11-19T15:00:00Z",
                    "scoped": [{ "label": "Fable", "used": 0.9, "resetsAt": null }], "other": [] }),
        )
        .unwrap();
        let labels: Vec<&str> = claude.windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, ["5 hours", "Weekly", "Weekly (Fable)"]);
        assert_eq!(claude.worst(), 0.9);
        assert_eq!(claude.usage_note("Anthropic"), None);
        let codex =
            Limits::read(Provider::Codex, json!({ "signedIn": false, "haveUsage": false, "windows": [], "rateLimited": 30 })).unwrap();
        assert_eq!(
            codex.usage_note("OpenAI").as_deref(),
            Some("OpenAI answers no more questions about it for now. Try again in some minutes.")
        );
        assert!(Limits::read(Provider::Codex, json!({ "windows": "no" })).is_err());
        // Refused, said over old figures as over none.
        let old =
            Limits::read(Provider::Claude, json!({ "signedIn": true, "haveUsage": true, "week": 0.5, "usageRefused": true })).unwrap();
        assert!(old.usage_note("Anthropic").unwrap().starts_with("Anthropic refused to report its usage (403). The figures here are old."));
        let none = Limits::read(Provider::Codex, json!({ "signedIn": true, "usageRefused": true })).unwrap();
        assert!(none.usage_note("OpenAI").unwrap().starts_with("OpenAI refused to report its usage (403). Refresh asks again."));
    }

    #[test]
    fn a_sync_says_what_it_copied() {
        assert_eq!(SyncReport { synced: vec!["a".into()], failed: vec![] }.said(), "Copied to 1 account.");
        assert_eq!(SyncReport { synced: vec![], failed: vec!["b: busy".into()] }.said(), "Copied to 0. Not copied: b: busy");
    }
}
