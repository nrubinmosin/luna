//! The Docker environments: a panel with the list of them and a page for
//! each. A page says in one sentence how its environment stands and has one
//! main button, the one that state calls for (state.rs works both out, so the
//! two never part). What the core says of them is kept by a `Store`
//! (store.rs), which Settings has one of too: it lists each environment
//! beside This PC where a setting is the same kind in both.
//!
//! The core does the work, on This PC, and it goes on with every window
//! closed: `work.rs` watches it, `start.rs` starts a stopped environment from
//! any other screen.

mod start;
mod state;
mod store;
#[cfg(test)]
mod tests;
mod view;
mod work;

pub(crate) use start::start_environment;
pub(crate) use state::{WayIn, way_in};
pub(crate) use store::Store;
pub use view::EnvironmentsPanel;
pub(crate) use work::EnvironmentOutcomes;
pub(crate) use work::watch_environment_work;

use crate::panels::cmd;
use serde::Deserialize;

/// What is being done to an environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Doing {
    Making,
    Starting,
    Stopping,
    Removing,
    Forgetting,
    Updating,
    /// An update that broke off, being finished.
    Finishing,
    Connecting,
    Folders,
    Networks,
}

impl Doing {
    fn of(command: &str) -> Option<Doing> {
        Some(match command {
            cmd::ENVIRONMENT_CREATE => Doing::Making,
            cmd::ENVIRONMENT_START => Doing::Starting,
            cmd::ENVIRONMENT_STOP => Doing::Stopping,
            cmd::ENVIRONMENT_REMOVE => Doing::Removing,
            cmd::ENVIRONMENT_FORGET => Doing::Forgetting,
            cmd::ENVIRONMENT_UPDATE => Doing::Updating,
            cmd::ENVIRONMENT_RECOVER => Doing::Finishing,
            cmd::ENVIRONMENT_ATTACH => Doing::Connecting,
            cmd::ENVIRONMENT_HOST_READ => Doing::Folders,
            cmd::ENVIRONMENT_REVOKE_NETWORK => Doing::Networks,
            _ => return None,
        })
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Doing::Making => "Being made…",
            Doing::Starting => "Starting…",
            Doing::Stopping => "Stopping…",
            Doing::Removing => "Being removed…",
            Doing::Forgetting => "Being taken off the list…",
            Doing::Updating => "Updating…",
            Doing::Finishing => "Finishing the update…",
            Doing::Connecting => "Connecting…",
            Doing::Folders => "Changing its folders…",
            Doing::Networks => "Changing its networks…",
        }
    }
}

/// What this window asked for last, by environment (`CREATE` for one that is
/// being made).
#[derive(Debug)]
pub(crate) enum EnvironmentWork {
    Pending(Doing),
    Creating(String),
    Failed {
        name: String,
        reason: String,
        command: &'static str,
    },
    /// With what the page is to say of it, where it does not show by itself.
    Done(Option<String>),
    Canceled,
}

impl EnvironmentWork {
    fn pending(&self) -> Option<Doing> {
        match self {
            Self::Pending(doing) => Some(*doing),
            Self::Creating(_) => Some(Doing::Making),
            _ => None,
        }
    }
}

const CREATE: &str = "";

/// The core's refusal of a request made from a row that no longer says how the
/// environment stands. A Start reads the list again on it (`store.rs`
/// `operate`); what deletes or closes something asks the person again.
pub const ENVIRONMENT_CHANGED: &str = "The environment or confirmation changed. Look at it again in Environments.";

/// Whether `why` is the core's refusal to stop, update or remove an
/// environment as something still runs in it: `BUSY` and `OUTSIDE_WORK` of
/// its `environments/update.rs`, which has a test that they are these.
pub fn held_by_work(why: &str) -> bool {
    // The second is what earlier builds said, kept in their registry.
    ["This environment is in use.", "This environment still has work running."].iter().any(|held| why.contains(held))
        || held_from_outside(why)
}

/// `OUTSIDE_WORK` alone: no chat, sign-in or helper of Luna's holds it.
fn held_from_outside(why: &str) -> bool {
    why.contains("A process outside Luna's sessions is still running: ")
}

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

    /// The core records the making, updates and finished updates.
    fn doing(&self) -> Doing {
        if self.id.is_none() { Doing::Making } else { Doing::Updating }
    }

    fn finished_label(&self) -> &'static str {
        if self.id.is_none() { "Environment created" } else { "Environment updated" }
    }
}

pub(crate) struct EnvironmentSettled {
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
    /// Why Docker cannot be asked, where it cannot.
    pub(crate) status_error: Option<String>,
    #[serde(default)]
    pub(crate) update_busy: bool,
    #[serde(default)]
    pub(crate) canceled_download: bool,
    pub(crate) work: Option<CoordinatorWork>,
    pub(crate) environments: Vec<Environment>,
}

impl Environments {
    /// Takes each offer made for the entry its row shows. Returns the rows
    /// whose entry has changed since they were read.
    fn merge_offers(&mut self, offers: Self) -> Vec<String> {
        let mut changed = Vec::new();
        if self.revision != offers.revision {
            return changed;
        }
        self.update_error = offers.update_error.or(offers.registry_error);
        self.update_busy = offers.update_busy;
        for row in &mut self.environments {
            let Some(offer) = offers.environments.iter().find(|o| o.id == row.id) else { continue };
            if offer.fingerprint == row.fingerprint {
                row.refresh_error = offer.refresh_error.clone();
                row.offered_digest = offer.offered_digest.clone();
                row.provisioning = offer.provisioning;
            } else {
                changed.push(row.id.clone());
            }
        }
        changed
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Environment {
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
pub(crate) enum Provisioning {
    LegacyLayout,
    RetryCreation,
    MissingReceipt,
    WrongVolume,
    ReplacedVolume,
    NameConflict,
    UnknownRecovery,
    ImageUnavailable,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecoveryOffer {
    pub nonce: String,
    pub candidate_digest: String,
}

/// An update, or the finishing of one, as an environment's row offers it:
/// the core's command and what it is told.
type Intent = (&'static str, serde_json::Value);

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

    pub(crate) fn check_label(&self) -> Option<&'static str> {
        match self.status.as_str() {
            "Checking" | "Inspection in progress" => Some("Checking…"),
            "Guest starting" => Some("Starting…"),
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

    fn intent(&self, revision: u64) -> Option<Intent> {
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
    assert_eq!(local.merge_offers(rows("Checking", "stale")), ["env"]);
    assert!(local.environments[0].offered_digest.is_none());
    assert!(local.merge_offers(rows("Checking", "local")).is_empty());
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
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum UpdateProgress {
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
    /// Which of the three steps of the making this is: the image, the
    /// environment, its start.
    fn step(self) -> usize {
        match self {
            Self::CheckingImage | Self::PullingImage | Self::CancelingPull => 0,
            Self::Starting => 2,
            _ => 1,
        }
    }

    /// What an update is at, in words.
    fn at(self) -> Option<&'static str> {
        Some(match self {
            Self::Downloading | Self::CheckingImage | Self::PullingImage => "Now: getting its new image.",
            Self::CheckingActivity => "Now: looking whether a chat is open or a helper is at work in it.",
            Self::Replacing => "Now: replacing its container.",
            Self::CheckingReplacement => "Now: checking the new container.",
            Self::Restoring => "Now: putting it right again.",
            Self::Starting => "Now: starting it.",
            _ => return None,
        })
    }
}
