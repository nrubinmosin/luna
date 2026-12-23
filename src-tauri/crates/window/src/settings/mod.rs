//! Settings is a single scrolling page, with a list of sections that
//! follows the scroll position. Each row reads its setting from the host
//! as the panel opens and writes it as it changes, answered with the
//! setting as it then stands.
//!
//! Long work (a CLI's check, an update's download) says where it is in
//! words; nothing spins.

mod start;
mod view;
mod work;

pub(crate) use start::start_environment;
pub(crate) use work::EnvironmentOutcomes;
pub(crate) use work::watch_environment_work;

pub use view::SettingsPanel;
#[cfg(test)]
pub(crate) use view::{cli_line, roll_back_asked};

use crate::panels::Provider;
use serde::Deserialize;

#[derive(Debug)]
pub(crate) enum EnvironmentWork {
    Pending(&'static str),
    Creating(String),
    Failed { reason: String, lifecycle: Option<bool> },
    Done(String),
    Canceled,
}

impl EnvironmentWork {
    fn pending(&self) -> Option<&'static str> {
        match self {
            Self::Pending(label) => Some(label),
            Self::Creating(_) => Some("Preparing creation…"),
            _ => None,
        }
    }
}

pub(super) const CREATE: &str = "";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CoordinatorWork {
    serial: u64,
    id: Option<String>,
    name: String,
    phase: UpdateProgress,
    result: Option<Result<(), String>>,
    #[serde(default)]
    canceled_download: bool,
    #[serde(default)]
    reported: bool,
}

impl CoordinatorWork {
    fn key(&self) -> &str {
        self.id.as_deref().unwrap_or(CREATE)
    }

    fn finished_label(&self) -> &'static str {
        if self.id.is_none() { "Environment created" } else { "Environment maintenance finished" }
    }
}

pub(super) struct EnvironmentSettled {
    id: String,
    rows: Option<Environments>,
}

impl gpui::EventEmitter<EnvironmentSettled> for crate::models::CoreLink {}

pub(crate) struct EnvironmentGrantsChanged;
impl gpui::EventEmitter<EnvironmentGrantsChanged> for crate::models::CoreLink {}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Environments {
    pub revision: u64,
    pub(crate) available: bool,
    pub(crate) can_create: bool,
    pub(crate) registry_error: Option<String>,
    pub(crate) cleanup_notice: Option<String>,
    pub(crate) update_error: Option<String>,
    pub(crate) status_error: Option<String>,
    #[serde(default)]
    pub(crate) update_busy: bool,
    #[serde(default)]
    pub(crate) canceled_download: bool,
    pub(crate) work: Option<CoordinatorWork>,
    pub(crate) environments: Vec<Environment>,
}

impl Environments {
    fn merge_offers(&mut self, offers: Self) {
        if self.revision != offers.revision {
            return;
        }
        self.update_error = offers.update_error.or(offers.registry_error);
        self.update_busy = offers.update_busy;
        for row in &mut self.environments {
            if let Some(offer) = offers.environments.iter().find(|o| o.id == row.id && o.fingerprint == row.fingerprint) {
                row.refresh_error = offer.refresh_error.clone();
                row.offered_digest = offer.offered_digest.clone();
                row.provisioning = offer.provisioning;
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Environment {
    pub id: String,
    pub name: String,
    pub container_id: Option<String>,
    pub digest: Option<String>,
    pub refresh_error: Option<String>,
    pub lifecycle_failure: Option<String>,
    pub offered_digest: Option<String>,
    pub recovery: Option<RecoveryOffer>,
    pub provisioning: Option<Provisioning>,
    #[serde(default)]
    pub recreate: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub status_retry: bool,
    pub status_detail: Option<String>,
    #[serde(skip)]
    pub status_read_error: Option<String>,
    #[serde(default)]
    pub control_error: Option<String>,
    #[serde(default)]
    pub settings_delivery: Option<String>,
    pub host_read: Option<Vec<String>>,
    pub network_joins: Option<Vec<crate::dialogs::held::NetworkJoin>>,
    #[serde(default)]
    pub volume: String,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub removable: bool,
    pub forget_resources: Option<Vec<String>>,
    #[serde(default)]
    pub removing: bool,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Provisioning {
    LegacyLayout,
    RetryCreation,
    MissingReceipt,
    WrongVolume,
    ReplacedVolume,
    NameConflict,
    UnknownRecovery,
    ImageUnavailable,
}

impl Provisioning {
    fn label(self) -> &'static str {
        match self {
            Self::LegacyLayout => "This environment was made by an older Luna version. Remove it and create it again.",
            Self::RetryCreation => "Creation incomplete. Retry with the same name.",
            Self::WrongVolume => "The Docker volume does not match Luna's configuration.",
            Self::ReplacedVolume => "The Docker volume was replaced.",
            Self::NameConflict => "A Docker container already uses this name.",
            Self::UnknownRecovery => "Luna cannot verify why creation stopped.",
            Self::MissingReceipt => "Ownership receipt missing. Luna cannot safely continue.",
            Self::ImageUnavailable => "The original signed image can no longer be used. Create a new environment with a different name.",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecoveryOffer {
    pub nonce: String,
    pub candidate_digest: String,
}

impl Environment {
    fn keep_check_from(&mut self, checked: &Self) {
        let fresh = self.clone();
        *self = checked.clone();
        self.lifecycle_failure = fresh.lifecycle_failure;
        self.host_read = fresh.host_read;
        self.network_joins = fresh.network_joins;
    }

    fn checking(&self) -> bool {
        self.check_label().is_some()
    }

    fn check_label(&self) -> Option<&'static str> {
        match self.status.as_str() {
            "Checking" | "Inspection in progress" => Some("Checking…"),
            "Guest starting" => Some("Starting the guest…"),
            "Waiting for Docker Desktop" => Some("Waiting for Docker Desktop…"),
            _ => None,
        }
    }

    fn retry_status(&self) -> bool {
        self.status_retry || self.checking()
    }

    fn other_engine(&self) -> bool {
        self.status == "Different Docker engine"
    }

    fn can_forget(&self) -> bool {
        !self.volume.is_empty() && self.forget_resources.is_some()
    }

    fn can_attach(&self) -> bool {
        !self.removing
            && !self.other_engine()
            && self.recovery.is_none()
            && self.provisioning.is_none()
            && !matches!(self.status.as_str(), "Needs recovery" | "Engine unavailable" | "Restarting")
    }

    pub(crate) fn lifecycle(&self, revision: u64, command: &str) -> Option<serde_json::Value> {
        use crate::panels::cmd;
        if self.fingerprint.is_empty()
            || (self.recovery.is_some() && !self.other_engine() && !(command == cmd::ENVIRONMENT_FORGET && self.can_forget()))
        {
            return None;
        }
        let mut args = serde_json::json!({"id":self.id,"expectedRevision":revision,"fingerprint":self.fingerprint});
        match command {
            cmd::ENVIRONMENT_START if self.can_attach() && !self.recreate && self.status == "Stopped" => {}
            cmd::ENVIRONMENT_STOP
                if self.status == "Running"
                    && (self.can_attach() && !self.recreate || matches!(self.provisioning, Some(Provisioning::LegacyLayout))) => {}
            cmd::ENVIRONMENT_REMOVE if self.removable && !self.other_engine() && !self.volume.is_empty() => {
                args["confirmedVolume"] = self.volume.clone().into()
            }
            cmd::ENVIRONMENT_FORGET if self.can_forget() => args["confirmedVolume"] = self.volume.clone().into(),
            _ => return None,
        }
        Some(args)
    }

    /// What a core from another build needs, by the button this row offers.
    /// A new image brings the new core with it, so the button is Update then.
    fn mismatch_label(&self) -> &'static str {
        match (&self.recovery, &self.offered_digest) {
            (Some(_), _) | (_, None) => "Core mismatch",
            (None, offered) if *offered == self.digest => "Core mismatch · Refresh required",
            _ => "Core mismatch · Update required",
        }
    }

    fn intent(&self, revision: u64) -> Option<(&'static str, serde_json::Value)> {
        use crate::panels::cmd;
        use serde_json::json;
        if self.other_engine()
            || self.removing
            || self.recreate
            || (self.provisioning.is_some() && self.recovery.is_none())
            || (self.recovery.is_none() && !self.can_attach())
        {
            return None;
        }
        if let Some(recovery) = &self.recovery {
            return Some((
                cmd::ENVIRONMENT_RECOVER,
                json!({
                    "id":self.id,"nonce":recovery.nonce,"candidateDigest":recovery.candidate_digest,"expectedRevision":revision,
                }),
            ));
        }
        Some((
            cmd::ENVIRONMENT_UPDATE,
            json!({
                "id":self.id,"expectedContainerId":self.container_id.as_ref()?,"expectedDigest":self.digest.as_ref()?,
                "offeredDigest":self.offered_digest.as_ref()?,"expectedRevision":revision,
            }),
        ))
    }
}

#[cfg(test)]
#[test]
fn lifecycle_actions_keep_local_status_when_the_offer_arrives() {
    use crate::panels::cmd;
    let rows = |status: &str, fingerprint: &str| {
        serde_json::from_value::<Environments>(serde_json::json!({
            "revision":1,"available":true,"canCreate":true,"environments":[
                {"id":"env","name":"work","containerId":"recorded","volume":"work-luna","fingerprint":fingerprint,
                "status":status,"removable":true,"digest":"old","offeredDigest":"new"}
            ]
        }))
        .unwrap()
    };
    let mut local = rows("Stopped", "local");
    local.environments[0].offered_digest = None;
    assert!(local.environments[0].can_attach());
    local.merge_offers(rows("Checking", "stale"));
    assert!(local.environments[0].offered_digest.is_none());
    local.merge_offers(rows("Checking", "local"));
    let row = &mut local.environments[0];
    assert!(row.intent(1).is_some());
    assert!(row.lifecycle(1, cmd::ENVIRONMENT_START).is_some());
    row.recreate = true;
    assert!(row.lifecycle(1, cmd::ENVIRONMENT_START).is_none());
    row.status = "Older environment layout".into();
    row.provisioning = Some(Provisioning::LegacyLayout);
    assert!(!row.can_attach());
    assert!(row.lifecycle(1, cmd::ENVIRONMENT_START).is_none());
    assert!(row.lifecycle(1, cmd::ENVIRONMENT_REMOVE).is_some());
    row.status = "Running".into();
    assert!(row.lifecycle(1, cmd::ENVIRONMENT_STOP).is_some());
    assert!(row.lifecycle(1, cmd::ENVIRONMENT_FORGET).is_none());
    row.status = "Cleanup blocked by a receipt or resource mismatch".into();
    row.removable = false;
    assert!(row.lifecycle(1, cmd::ENVIRONMENT_REMOVE).is_none());
    assert!(row.lifecycle(1, cmd::ENVIRONMENT_FORGET).is_none());
    row.forget_resources = Some(vec!["volume work-luna".into()]);
    assert!(row.lifecycle(1, cmd::ENVIRONMENT_FORGET).is_some());
}

#[cfg(test)]
#[test]
fn the_environment_row_keeps_control_guidance() {
    let row: Environment = serde_json::from_value(serde_json::json!({
        "id":"a","name":"work","controlError":"Attach to recover.", "settingsDelivery":"Settings pending"
    }))
    .unwrap();
    assert_eq!(row.settings_delivery.as_deref(), Some("Settings pending"));
    assert_eq!(row.control_error.as_deref(), Some("Attach to recover."));
}

#[test]
fn a_catalog_refresh_keeps_the_check_and_supplies_fresh_grants_for_the_same_receipt() {
    use serde_json::json;
    let checked: Environment = serde_json::from_value(json!({
        "id":"a","name":"work","fingerprint":"same","status":"Running","hostRead":["old"],
        "networkJoins":[{"id":"old","name":"old"}]
    }))
    .unwrap();
    let mut catalog: Environment = serde_json::from_value(json!({
        "id":"a","name":"work","fingerprint":"same","status":"Checking","hostRead":["new"],
        "networkJoins":[{"id":"new","name":"new"}]
    }))
    .unwrap();
    catalog.keep_check_from(&checked);
    assert_eq!(catalog.status, "Running");
    assert_eq!(catalog.host_read.as_deref().unwrap(), ["new"]);
    assert_eq!(catalog.network_joins.as_ref().unwrap()[0].id, "new");
}

#[cfg(test)]
#[test]
fn the_displayed_update_intent_does_not_become_a_recovery_intent() {
    use crate::panels::cmd;
    let mut row = Environment {
        id: "env".into(),
        name: "work".into(),
        container_id: Some("original".into()),
        digest: Some("A".into()),
        refresh_error: None,
        lifecycle_failure: None,
        offered_digest: Some("B".into()),
        recovery: None,
        provisioning: None,
        recreate: false,
        status: "Stopped".into(),
        status_retry: false,
        status_detail: None,
        status_read_error: None,
        control_error: None,
        settings_delivery: None,
        host_read: None,
        network_joins: None,
        volume: "work-luna".into(),
        fingerprint: "old".into(),
        removable: true,
        forget_resources: None,
        removing: false,
    };
    let removal = row.lifecycle(3, cmd::ENVIRONMENT_REMOVE).unwrap();
    row.removing = true;
    row.fingerprint = "pending".into();
    assert_eq!(removal["fingerprint"], "old");
    assert_eq!(removal["confirmedVolume"], "work-luna");
    assert!(row.lifecycle(3, cmd::ENVIRONMENT_START).is_none());
    assert!(row.intent(3).is_none());
    row.removing = false;
    let (shown_update, captured) = row.intent(3).unwrap();
    assert_eq!(row.mismatch_label(), "Core mismatch · Update required");
    row.offered_digest = row.digest.clone();
    assert_eq!(row.mismatch_label(), "Core mismatch · Refresh required");
    row.offered_digest = None;
    assert_eq!(row.mismatch_label(), "Core mismatch");
    row.recovery = Some(RecoveryOffer { nonce: "different attempt".into(), candidate_digest: "C".into() });
    let (shown_recover, current) = row.intent(4).unwrap();
    assert_eq!(shown_update, cmd::ENVIRONMENT_UPDATE);
    assert_eq!(captured["offeredDigest"], "B");
    assert_eq!(captured["expectedRevision"], 3);
    assert_eq!(shown_recover, cmd::ENVIRONMENT_RECOVER);
    assert_eq!(current["candidateDigest"], "C");
    assert_eq!(current["nonce"], "different attempt");
    row.recreate = true;
    assert!(row.intent(4).is_none());
}

#[cfg(test)]
#[test]
fn a_channel_error_does_not_disable_attachment_but_provisioning_does() {
    let rows: Environments = serde_json::from_value(serde_json::json!({
        "revision":1, "available":true, "canCreate":true, "updateError":"image signature invalid",
        "environments":[
            {"id":"ready","name":"ready"},
            {"id":"retry","name":"retry","provisioning":"retryCreation"},
            {"id":"receipt","name":"receipt","provisioning":"missingReceipt"},
            {"id":"old","name":"old","provisioning":"imageUnavailable"},
        ],
    }))
    .unwrap();
    assert_eq!(rows.update_error.as_deref(), Some("image signature invalid"));
    assert!(rows.environments[0].can_attach());
    assert!(rows.environments[1..].iter().all(|row| !row.can_attach()));
    assert_eq!(rows.environments[1].provisioning.unwrap().label(), "Creation incomplete. Retry with the same name.");
    assert_eq!(rows.environments[2].provisioning.unwrap().label(), "Ownership receipt missing. Luna cannot safely continue.");
    assert!(rows.environments[3].provisioning.unwrap().label().contains("with a different name"));
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum UpdateProgress {
    CheckingImage,
    PullingImage,
    CancelingPull,
    Creating,
    Starting,
    Removing,
    Downloading,
    CheckingActivity,
    Replacing,
    CheckingReplacement,
    Restoring,
    Updating,
    Refreshing,
}

impl UpdateProgress {
    pub fn label(self) -> &'static str {
        match self {
            Self::CheckingImage => "Preparing creation…",
            Self::PullingImage => "Downloading the environment image…",
            Self::CancelingPull => "Canceling the image download…",
            Self::Creating => "Creating the environment…",
            Self::Starting => "Starting the guest…",
            Self::Removing => "Removing the environment…",
            Self::Downloading => "Preparing the verified image…",
            Self::CheckingActivity => "Checking for active work…",
            Self::Replacing => "Replacing the container…",
            Self::CheckingReplacement => "Checking the replacement…",
            Self::Restoring => "Recovering the environment…",
            Self::Updating => "Updating the environment…",
            Self::Refreshing => "Refreshing the environment…",
        }
    }
}

/// The sections in scroll order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Chats,
    Agents,
    Updates,
}

impl Page {
    pub const ALL: [Page; 4] = [Page::General, Page::Chats, Page::Agents, Page::Updates];

    pub fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Chats => "Chats",
            Page::Agents => "Agents",
            Page::Updates => "Updates",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Chats => "chats",
            Page::Agents => "agents",
            Page::Updates => "updates",
        }
    }
}

/// How helpers are held (`HelperSettingsDto`, less the leads' handoff).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HelperSettings {
    pub max_helpers: u32,
    pub min: u32,
    pub max: u32,
    pub delegate_auto_compact_tokens: u32,
}

impl Default for HelperSettings {
    fn default() -> Self {
        HelperSettings { max_helpers: 32, min: 1, max: 64, delegate_auto_compact_tokens: 0 }
    }
}

pub(super) const DELEGATE_COMPACT_DEFAULT: u32 = 400_000;
pub const DELEGATE_COMPACT_MIN: u32 = 100_000;
pub const DELEGATE_COMPACT_MAX: u32 = 1_000_000;
pub const DELEGATE_COMPACT_STEP: u32 = 50_000;

/// Copy on select, both CLIs' (`CopyOnSelect` in the host's settings.rs):
/// the value the host keeps, and its words on the Chats page.
pub const COPY_ON_SELECT: [(&str, &str); 3] = [("off", "Off"), ("on", "On"), ("account", "As the account has it")];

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
            "checking" => "Checking for a new version...".into(),
            "downloading" => {
                let pct = self.total.filter(|t| *t > 0).map(|t| format!(": {}%", (self.got * 100 / t).min(100))).unwrap_or_default();
                format!("Downloading {}{pct}", self.latest.as_deref().unwrap_or("the new version"))
            }
            "error" => format!("The update failed: {}", self.error.as_deref().unwrap_or("unknown error")),
            _ if self.version.is_none() => "No working copy yet: sessions start once Luna has installed one.".into(),
            _ => match (&self.note, self.checked_at_ms) {
                (Some(n), _) => n.clone(),
                (None, Some(at)) => format!("Checked {}", crate::panels::local_time(at as i64)),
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
    pub canary: Option<Canary>,
    /// The version Roll back goes to, when the record keeps one.
    pub way_back: Option<WayBack>,
}

/// The version `cli_roll_back` goes back to (`CliWayBackDto`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WayBack {
    pub version: String,
    /// Why Roll back would be refused now, in the core's words; None where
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

    /// What the Roll back row says: the button's label, the line beside it,
    /// and whether the button works: only where the record keeps a way back,
    /// nothing refuses it and a current version is shown to go back from.
    pub fn roll_back_offer(&self) -> (String, String, bool) {
        match &self.way_back {
            None => ("Roll back".into(), "No earlier version is kept to go back to.".into(), false),
            Some(b) => {
                let label = format!("Roll back to {}", b.version);
                match &b.refusal {
                    Some(why) => (label, format!("Roll back is refused: {why}."), false),
                    None => (label, format!("Goes back to {}, the version kept before this one.", b.version), self.current().is_some()),
                }
            }
        }
    }
}

/// One CLI on the CLIs page.
#[derive(Clone, Debug, Default)]
pub struct CliState {
    pub status: Option<CliStatus>,
    pub versions: Option<CliVersions>,
    /// Why the last Check failed.
    pub error: Option<String>,
    /// How the last Roll back went: what it did, or the core's words for why
    /// it did nothing.
    pub rolled: Option<Result<RolledBack, String>>,
    /// A Roll back is with the core.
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
        assert_eq!(s(json!({ "phase": "checking", "version": "1.0.0" })), "Checking for a new version...");
        assert_eq!(s(json!({ "phase": "downloading", "latest": "1.1.0", "got": 50, "total": 200 })), "Downloading 1.1.0: 25%");
        assert_eq!(s(json!({ "phase": "error", "error": "offline" })), "The update failed: offline");
        assert!(s(json!({ "phase": "idle" })).starts_with("No working copy"));
        assert_eq!(s(json!({ "phase": "idle", "version": "1.0.0", "note": "held back" })), "held back");
        assert!(s(json!({ "phase": "idle", "version": "1.0.0", "checkedAtMs": 1_763_500_000_000u64 })).starts_with("Checked "));
    }
}
