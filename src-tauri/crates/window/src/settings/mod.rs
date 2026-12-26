//! Settings is a list of pages, each with a line on how its settings stand,
//! and the page chosen: a sentence, then each setting with what it does and
//! what its value means now. In a narrow window one of the two is up at a
//! time. A setting is read from the host as the panel opens, or as its page
//! is first shown, and written as it changes, answered with the setting as
//! it then stands. One that was not read says so and takes no click.
//!
//! Long work (a CLI's check, an update's download) says where it is in
//! words; nothing spins.

mod parts;
mod updates;
mod view;

pub use view::SettingsPanel;
#[cfg(test)]
pub(crate) use view::cli_line;

use crate::panels::Provider;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The pages, in the list's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Window,
    Chats,
    Helpers,
    Trust,
    Pc,
    Updates,
}

impl Page {
    pub const ALL: [Page; 6] = [Page::Window, Page::Chats, Page::Helpers, Page::Trust, Page::Pc, Page::Updates];

    pub fn title(self) -> &'static str {
        match self {
            Page::Window => "Window",
            Page::Chats => "New chats",
            Page::Helpers => "Helpers",
            Page::Trust => "Trusted folders",
            Page::Pc => "This PC",
            Page::Updates => "Updates",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Page::Window => "window",
            Page::Chats => "chats",
            Page::Helpers => "helpers",
            Page::Trust => "trust",
            Page::Pc => "pc",
            Page::Updates => "updates",
        }
    }

    /// Whether Luna's core keeps anything on it: said there while it cannot
    /// be read. Updates says itself how the core is.
    fn of_core(self) -> bool {
        !matches!(self, Page::Window | Page::Updates)
    }
}

/// What Luna starts with, of the settings its core keeps. The core's own
/// defaults (its settings.rs) are these, so what the pages say Luna starts
/// with is what it does; the window's are `Prefs::default`.
pub mod starts {
    pub const KEEP_AWAKE: bool = true;
    pub const MAX_HELPERS: u32 = 32;
    /// 0: the CLI decides.
    pub const DELEGATE_COMPACT_TOKENS: u32 = 0;
    pub const AGENT_SETTINGS: bool = true;
    pub const TRUST_CODEX_HOOKS: bool = true;
    pub const COPY_ON_SELECT: &str = "off";
}

/// How helpers are held (`HelperSettingsDto`, less the leads' handoff).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HelperSettings {
    pub max_helpers: u32,
    pub min: u32,
    pub max: u32,
    pub delegate_auto_compact_tokens: u32,
    /// Chats may read and change Luna's settings. None from a core that has no
    /// such tools.
    pub agent_settings: Option<bool>,
}

impl Default for HelperSettings {
    fn default() -> Self {
        HelperSettings {
            max_helpers: starts::MAX_HELPERS,
            min: 1,
            max: 64,
            delegate_auto_compact_tokens: starts::DELEGATE_COMPACT_TOKENS,
            agent_settings: None,
        }
    }
}

pub(super) const DELEGATE_COMPACT_DEFAULT: u32 = 400_000;
pub const DELEGATE_COMPACT_MIN: u32 = 100_000;
pub const DELEGATE_COMPACT_MAX: u32 = 1_000_000;
pub const DELEGATE_COMPACT_STEP: u32 = 50_000;

/// Copy on select, both CLIs' (`CopyOnSelect` in the host's settings.rs):
/// the value the host keeps, and its words on the New chats page.
pub const COPY_ON_SELECT: [(&str, &str); 3] = [("off", "Off"), ("on", "On"), ("account", "As set")];

/// A CLI's update pass as it stands (`CliStatusDto`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CliStatus {
    pub provider: Option<Provider>,
    /// `idle`, `checking`, `downloading` or `error`.
    pub phase: String,
    /// The version Luna's own copy is at.
    pub version: Option<String>,
    pub path: String,
    /// The newest the CLI's release offers, once a check came back.
    pub latest: Option<String>,
    pub got: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
    /// Why the last pass left the version where it was on purpose.
    pub note: Option<String>,
    pub checked_at_ms: Option<f64>,
}

impl CliStatus {
    /// A check or a download under way.
    pub fn passing(&self) -> bool {
        self.phase == "checking" || self.phase == "downloading"
    }

    /// The line under the version, in words.
    pub fn line(&self) -> String {
        match self.phase.as_str() {
            "checking" => "Looking for a new version…".into(),
            "downloading" => {
                let pct = self.total.filter(|t| *t > 0).map(|t| format!(": {}%", (self.got * 100 / t).min(100))).unwrap_or_default();
                format!("Downloading {}{pct}", self.latest.as_deref().unwrap_or("the new version"))
            }
            "error" if self.version.is_none() => {
                let why = self.error.as_deref().unwrap_or("the download failed");
                format!("No working copy yet. Sessions can start once Luna has one: {why}")
            }
            "error" => format!("The update failed: {}", self.error.as_deref().unwrap_or("Luna does not know why")),
            _ if self.version.is_none() => "No working copy yet. Sessions can start once Luna has one.".into(),
            _ => match (&self.note, self.checked_at_ms) {
                (Some(n), _) => n.clone(),
                (None, Some(at)) => match crate::panels::millis(at).and_then(crate::panels::local_time) {
                    Some(at) => format!("Checked at {at}"),
                    None => "Checked since Luna started.".into(),
                },
                (None, None) => "Not checked since Luna started.".into(),
            },
        }
    }
}

/// One installed version (`CliVersionRowDto`): what of it the window shows.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VersionRow {
    pub dir: String,
    pub version: String,
    pub current: bool,
    pub previous: bool,
    pub in_use: bool,
    /// Older than the oldest this Luna runs: never gone back to.
    pub below_floor: bool,
    /// Turned away, and why: by the automatic rollback, as a rule.
    pub bad: Option<String>,
}

/// The watch over a new version's first sessions (`CliCanaryDto`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Canary {
    pub version: String,
    pub watched: u32,
    pub settled: u32,
    pub failures: Vec<String>,
    pub warned: bool,
}

/// A CLI's installed versions (`CliVersionsDto`): what of them the window
/// shows.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CliVersions {
    /// Newest first.
    pub versions: Vec<VersionRow>,
    /// The versions newer than the current one that Luna turned away, and
    /// why. One it went back from is here alone: its files are gone.
    pub bad: BTreeMap<String, String>,
    pub canary: Option<Canary>,
    /// The version there is a way back to, when the record keeps one.
    pub way_back: Option<WayBack>,
}

/// The version `cli_roll_back` goes back to (`CliWayBackDto`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WayBack {
    pub version: String,
    /// Why going back would be refused now, in the core's words; None where
    /// it is open.
    pub refusal: Option<String>,
}

/// What a manual rollback did (`RolledBack`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct RolledBack {
    pub from: String,
    pub to: String,
}

impl CliVersions {
    pub fn current(&self) -> Option<&VersionRow> {
        self.versions.iter().find(|r| r.current)
    }

    /// The version there is a way back to, and why Luna would refuse it now;
    /// None where the record keeps none, or no current one is known to go
    /// back from.
    pub fn back_to(&self) -> Option<(&str, Option<&str>)> {
        let back = self.way_back.as_ref().filter(|_| self.current().is_some())?;
        Some((&back.version, back.refusal.as_deref()))
    }
}

/// One CLI of a place on the Updates page.
#[derive(Clone, Debug, Default)]
pub struct CliState {
    pub status: Option<CliStatus>,
    pub versions: Option<CliVersions>,
    /// Why the last Check failed.
    pub error: Option<String>,
    /// How going back last went: what it did, or the core's words for why
    /// it did nothing.
    pub rolled: Option<Result<RolledBack, String>>,
    /// Going back is with the core.
    pub rolling: bool,
    /// The reads of `status` and of `versions` asked and taken, in order.
    pub status_read: Fresh,
    pub versions_read: Fresh,
}

/// Reads of one thing, numbered as they are asked: the host answers each on
/// a thread of its own, so one asked before a rollback can come back after
/// the one asked for it, and must not write over it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Fresh {
    asked: u64,
    taken: u64,
}

impl Fresh {
    /// A read asked: its number.
    pub fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    /// Read `n` came back: true where nothing asked after it was taken.
    pub fn take(&mut self, n: u64) -> bool {
        let newer = n > self.taken;
        if newer {
            self.taken = n;
        }
        newer
    }

    /// What came by another way (an event) is newer than every read asked
    /// so far.
    pub fn overtake(&mut self) {
        self.taken = self.asked;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_clis_status_says_where_its_pass_is() {
        let s = |v: serde_json::Value| serde_json::from_value::<CliStatus>(v).unwrap().line();
        assert_eq!(s(json!({ "phase": "checking", "version": "1.0.0" })), "Looking for a new version…");
        assert_eq!(s(json!({ "phase": "downloading", "latest": "1.1.0", "got": 50, "total": 200 })), "Downloading 1.1.0: 25%");
        assert_eq!(
            s(json!({ "phase": "error", "error": "offline" })),
            "No working copy yet. Sessions can start once Luna has one: offline"
        );
        assert_eq!(s(json!({ "phase": "error", "version": "1.0.0", "error": "offline" })), "The update failed: offline");
        assert!(s(json!({ "phase": "idle" })).starts_with("No working copy"));
        assert_eq!(s(json!({ "phase": "idle", "version": "1.0.0", "note": "held back" })), "held back");
        assert!(s(json!({ "phase": "idle", "version": "1.0.0", "checkedAtMs": 1_763_500_000_000u64 })).starts_with("Checked at "));
    }
}
