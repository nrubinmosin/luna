//! The library window: the instructions and skills Luna lays into the
//! accounts, whose sessions each is for, the folders that give their
//! sessions other ones, and Luna's own system texts, with an editor for any
//! of their files. What the page's library dialog does, less what ADR-0030
//! cut: no "Needs a look", no diffs, nothing kept or left out by hand. The
//! library is the source of truth; the core lays it out after changes
//! and as sessions start, which writes the library's over Luna's own copies, puts back
//! those deleted and takes out those no longer wanted, leaves a file not
//! Luna's alone, and says so.
//!
//! `Library` holds the core's overview (library/overview.rs `Overview`), as
//! every command answers it; `LibraryPanel` (view.rs) shows it, and
//! `EditorDoc` (editor.rs) is one file open in the editor.

mod editor;
mod placement;
pub(crate) mod signal;
mod view;

pub use editor::EditorDoc;
#[cfg(test)]
pub use editor::StatusKind;
#[cfg(any(test, luna_test, feature = "shots"))]
pub use view::Next;
pub use view::{LibraryPanel, Sel};

use crate::host::Attachment;
use crate::panels::{Provider, ask, cmd};
use gpui::{App, Context, Task};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) struct FolderRuleTarget {
    name: String,
    attachment: Option<Attachment>,
}

fn folder_rule_targets(cx: &App) -> Vec<FolderRuleTarget> {
    cx.try_global::<crate::Targets>()
        .into_iter()
        .flat_map(|t| t.0.iter())
        .filter_map(|(name, models)| {
            let binding = models.host.binding();
            if !matches!(&binding.target, crate::identity::Target::Docker(_)) {
                return None;
            }
            let attachment = (models.core.read(cx).link().state == crate::dto::LinkState::Up).then(|| Attachment::capture(&models.host));
            Some(FolderRuleTarget { name: name.clone(), attachment })
        })
        .collect()
}

async fn move_guest_folder_rules(targets: Vec<FolderRuleTarget>, from: &str, to: &str) -> Option<String> {
    let args = json!({"provider": null, "from": from, "to": to});
    let results = futures::future::join_all(targets.into_iter().map(|target| {
        let args = args.clone();
        async move {
            let result = match target.attachment {
                Some(attachment) => ask::<()>(&attachment, cmd::LIBRARY_MOVE_FOLDER_RULES, args).await,
                None => Err("environment is not attached".into()),
            };
            result.err().map(|why| format!("{} ({})", crate::kit::text::visible(&target.name), crate::kit::text::visible(&why)))
        }
    }))
    .await;
    let stale: Vec<_> = results.into_iter().flatten().collect();
    (!stale.is_empty())
        .then(|| format!("Renamed here. Folder rules were not confirmed in {}. They may still use the old name.", stale.join(", ")))
}

pub(crate) fn guest_account_rule_notice(cx: &App) -> Option<String> {
    let names: Vec<_> = folder_rule_targets(cx).into_iter().map(|target| crate::kit::text::visible(&target.name)).collect();
    (!names.is_empty())
        .then(|| format!("Account renamed on This PC. Review folder rules that use the old account name in {}.", names.join(", ")))
}

/// Every account, in a reach.
pub const ALL: &str = "all";

/// Where everything in the library stands (`LibraryOverviewDto`), what the
/// window shows of it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Overview {
    pub root: String,
    pub is_default: bool,
    /// False while the library's folder is not there.
    pub found: bool,
    /// Why the library cannot be used for layout.
    pub source_problem: Option<String>,
    /// That is a write to the library cut short, which another pass may finish.
    pub unfinished_write: bool,
    pub settings_problems: Vec<String>,
    pub removal_confirmation: Option<RemovalConfirmation>,
    pub instructions: Vec<Instructions>,
    pub role_problems: Vec<RoleProblem>,
    pub audience_changes: BTreeMap<String, AudienceChange>,
    /// Accounts that get no instructions however others reach them.
    pub no_instructions: Vec<String>,
    /// The instructions each account gets, by `provider/name`.
    pub instructions_for: BTreeMap<String, String>,
    /// Files for one place that the library no longer has and the settings
    /// still name: they keep their scopes there, and nothing is laid out.
    pub missing_instructions: Vec<Instructions>,
    /// The instructions.md of before there could be several.
    pub old_instructions: Option<String>,
    pub skills: Vec<Skill>,
    /// Every account, to pick a reach from.
    pub accounts: Vec<AccountRef>,
    pub folders: Vec<Folder>,
    pub selected_folder: Option<String>,
    /// Codex accounts whose AGENTS.override.md hides the AGENTS.md Luna writes.
    pub overridden: Vec<String>,
    pub system: Vec<SystemText>,
    /// Folders set aside in `system/`, read by nothing.
    pub system_aside: Vec<String>,
    /// Every copy the library wants, and where it stands.
    pub places: Vec<Place>,
    pub pending_removals: bool,
    /// What the pass behind this answer did (library/pass.rs `Pass`):
    /// the copies it wrote the library's into, those it took out, and those
    /// it could not take out (`dest: why`). Empty on a look.
    pub written: Vec<String>,
    pub removed: Vec<String>,
    pub not_removed: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RemovalConfirmation {
    pub token: String,
    pub message: String,
    #[serde(default)]
    pub replacement: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RoleProblem {
    pub account: String,
    pub role: Role,
    pub entry: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct AudienceChange {
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub competing: BTreeMap<String, Option<String>>,
    pub refusal: Option<String>,
}

/// One copy the library wants (`LibraryPlaceDto`): where, and how it stands
/// (`current`, `behind`, `missing`, `taken`: a file Luna did not write,
/// `skipped`, `failed`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Place {
    pub dest: String,
    pub status: String,
    pub problem: Option<String>,
    pub target: Option<PlaceTarget>,
    pub instructions: Option<String>,
    pub skill: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum PlaceTarget {
    Account(AccountRef),
    Folder { path: String, provider: Provider, name: String },
}

impl Overview {
    fn places(&self, status: &str) -> impl Iterator<Item = &Place> {
        self.places.iter().filter(move |p| p.status == status)
    }

    /// An environment's overview with every file's place as This PC keeps it.
    /// The environment is sent none that runs only on This PC, so those come
    /// from here, and a copy it still lists from before says nothing.
    fn placed_by(mut self, pc: &Overview) -> Overview {
        for from in &pc.instructions {
            match self.instructions.iter_mut().find(|i| i.name == from.name) {
                Some(i) => i.runs_on = from.runs_on,
                None if from.runs_on == RunsOn::ThisPc => self.instructions.push(from.clone()),
                None => {}
            }
        }
        for from in &pc.skills {
            match self.skills.iter_mut().find(|s| s.name == from.name) {
                Some(s) => s.runs_on = from.runs_on,
                None if from.runs_on == RunsOn::ThisPc => self.skills.push(from.clone()),
                None => {}
            }
        }
        let order = |name: &str| (name.to_lowercase(), name.to_owned());
        self.instructions.sort_by_cached_key(|i| order(&i.name));
        self.skills.sort_by_cached_key(|s| order(&s.name));
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Instructions {
    pub name: String,
    /// Its first heading.
    pub description: String,
    pub problem: Option<String>,
    pub accounts: Vec<String>,
    pub audience: Audience,
    pub runs_on: RunsOn,
    /// For some roles only: given to each of their sessions as Luna starts
    /// it, never put into an account.
    pub per_session: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// Why it is laid out nowhere.
    pub problem: Option<String>,
    pub accounts: Vec<String>,
    pub audience: Audience,
    pub runs_on: RunsOn,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct AccountRef {
    pub provider: Provider,
    pub name: String,
}

impl AccountRef {
    /// `provider/name`, as a reach names it.
    pub fn key(&self) -> String {
        format!("{}/{}", self.provider.key(), self.name)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Folder {
    pub path: String,
    /// The accounts whose sessions here get a skill, by the skills it says
    /// anything of.
    pub skills: BTreeMap<String, Vec<String>>,
    pub found: bool,
    /// Missing on older cores, which supplied only `found`.
    pub checked: Option<bool>,
    pub ignored: bool,
    pub parents_checked: Option<bool>,
    /// Outer folders, nearest first, with the backend comparing their paths.
    pub parents: Vec<String>,
    pub repositories: Vec<String>,
    pub more_repositories: usize,
    pub scope_parent: Option<String>,
    pub scope_conflicts: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Widened {
    pub(crate) selected_path: String,
    pub(crate) overview: Option<Overview>,
    pub(crate) layout_error: Option<String>,
}

/// One of Luna's system texts as it is served now (`SystemSkillState`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SystemText {
    pub name: String,
    /// `skill`, `role` or `note`.
    pub kind: String,
    /// `luna`, `library` (yours) or `broken` (yours, not used).
    pub state: String,
    pub version: String,
    pub sha256: String,
    pub path: String,
    pub problem: Option<String>,
}

impl SystemText {
    /// An override of yours is there, used or not.
    pub fn yours(&self) -> bool {
        self.state != "luna"
    }

    /// The one text of these that only some sessions' place decides.
    pub fn runs_on(&self) -> RunsOn {
        if self.name == "environment" { RunsOn::Environments } else { RunsOn::Both }
    }

    /// Whose text is served, in words.
    pub fn state_words(&self) -> String {
        let sha = &self.sha256[..self.sha256.len().min(12)];
        match self.state.as_str() {
            "library" => format!("Yours: {}, sha {sha}", self.path),
            "broken" => format!(
                "Yours is broken: {}. Luna's own is used ({}, sha {sha})",
                self.problem.as_deref().unwrap_or("it will not do"),
                self.version
            ),
            _ => format!("Luna's own: {}, sha {sha}", self.version),
        }
    }

    /// What it is, as the page says it.
    pub fn what(&self) -> &'static str {
        match self.name.as_str() {
            "environment" => "Read by every session in a Docker environment, above the facts Luna adds about it.",
            "role-lead" => {
                "What a lead (a helper started with Luna's tools, able to start helpers of its own) is told of its role, read as an instructions file of its own at every turn."
            }
            "role-helper" => {
                "What a helper started without Luna's tools is told of its role, read as an instructions file of its own at every turn."
            }
            "note" => {
                "The note after a task another agent gives a lead or a helper: one line of plain text, no brackets. Every note Luna has served stays known, so it never shows in what a session was asked."
            }
            _ => "Served by Luna at its own trigger; never laid out into an account or a folder.",
        }
    }
}

/// The system texts ADR-0030 took the feature of away (the handoff's skill),
/// which the window does not show even where an older core lists them.
pub fn shown_system(o: &Overview) -> impl Iterator<Item = &SystemText> {
    o.system.iter().filter(|s| s.name != "session-handoff")
}

/// The kinds of session: the person's own chat, a lead, a helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Chat,
    Lead,
    Helper,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Chat, Role::Lead, Role::Helper];

    pub fn key(self) -> &'static str {
        match self {
            Role::Chat => "chat",
            Role::Lead => "lead",
            Role::Helper => "helper",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::Chat => "Chats",
            Role::Lead => "Leads",
            Role::Helper => "Helpers",
        }
    }
}

/// The two places a session runs in: this PC, or any Docker environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPlace {
    ThisPc,
    Environments,
}

impl RunPlace {
    pub const ALL: [RunPlace; 2] = [RunPlace::ThisPc, RunPlace::Environments];

    pub fn key(self) -> &'static str {
        match self {
            RunPlace::ThisPc => "pc",
            RunPlace::Environments => "env",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RunPlace::ThisPc => "This PC",
            RunPlace::Environments => "Environments",
        }
    }
}

/// Where an entry runs, which comes before its accounts, folders and roles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunsOn {
    #[default]
    Both,
    ThisPc,
    Environments,
}

impl RunsOn {
    pub fn takes(self, place: RunPlace) -> bool {
        match self {
            RunsOn::Both => true,
            RunsOn::ThisPc => place == RunPlace::ThisPc,
            RunsOn::Environments => place == RunPlace::Environments,
        }
    }

    /// With `place` flipped; None where that leaves it nowhere to run.
    pub fn flipped(self, place: RunPlace) -> Option<RunsOn> {
        match (self, place) {
            (RunsOn::Both, RunPlace::ThisPc) => Some(RunsOn::Environments),
            (RunsOn::Both, RunPlace::Environments) => Some(RunsOn::ThisPc),
            (on, place) => (!on.takes(place)).then_some(RunsOn::Both),
        }
    }

    /// What its row says of it; nothing where it runs in both.
    pub fn only(self) -> Option<&'static str> {
        match self {
            RunsOn::Both => None,
            RunsOn::ThisPc => Some("This PC only"),
            RunsOn::Environments => Some("Environments only"),
        }
    }

    /// `text`, with its place where that is one alone.
    pub fn qualify(self, text: impl Into<String>) -> String {
        let text = text.into();
        self.only().map_or_else(|| text.clone(), |only| format!("{text} · {only}"))
    }
}

/// Whose sessions an entry is for: `"every"` or the roles listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Audience {
    pub chat: bool,
    pub lead: bool,
    pub helper: bool,
}

impl Default for Audience {
    fn default() -> Self {
        Audience { chat: true, lead: true, helper: true }
    }
}

impl Audience {
    pub fn has(self, role: Role) -> bool {
        match role {
            Role::Chat => self.chat,
            Role::Lead => self.lead,
            Role::Helper => self.helper,
        }
    }

    /// With `role` flipped; None where that leaves nobody's, an entry no
    /// session would get.
    pub fn flipped(self, role: Role) -> Option<Audience> {
        let mut a = self;
        match role {
            Role::Chat => a.chat = !a.chat,
            Role::Lead => a.lead = !a.lead,
            Role::Helper => a.helper = !a.helper,
        }
        (a.chat || a.lead || a.helper).then_some(a)
    }

    pub fn every(self) -> bool {
        self.chat && self.lead && self.helper
    }
}

impl<'de> Deserialize<'de> for Audience {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Said {
            /// `"every"`.
            Word(#[allow(dead_code)] String),
            Roles(Vec<String>),
        }
        Ok(match Said::deserialize(d)? {
            Said::Word(_) => Audience::default(),
            Said::Roles(r) => {
                let has = |k: &str| r.iter().any(|x| x == k);
                Audience { chat: has("chat"), lead: has("lead"), helper: has("helper") }
            }
        })
    }
}

impl Serialize for Audience {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.every() {
            return s.serialize_str("every");
        }
        Role::ALL.iter().filter(|r| self.has(**r)).map(|r| r.key()).collect::<Vec<_>>().serialize(s)
    }
}

/// A file of the library's the editor opens: a skill's SKILL.md, an
/// instructions file, or a system text's override.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Entry {
    Skill(String),
    Instructions(String),
    System(String),
}

impl Entry {
    pub fn name(&self) -> &str {
        match self {
            Entry::Skill(n) | Entry::Instructions(n) | Entry::System(n) => n,
        }
    }
}

/// A file as the library has it (`LibraryFileDto`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LibraryFile {
    pub path: String,
    pub text: String,
    /// False: not there yet, and `text` what to start from.
    pub exists: bool,
    /// The library's folder it was read from, by its path and its identity
    /// on its drive (empty: no folder there yet), and the sha256 of what was
    /// read (None: no file there): a save is bound to all three.
    pub root: String,
    pub root_id: String,
    pub revision: Option<String>,
}

/// What a save bound to its source came to (`library_write_checked`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Written {
    /// Why nothing was saved: the file changed on disk, or the library moved.
    pub conflict: Option<String>,
    /// The file's revision on disk now.
    pub revision: Option<String>,
    pub overview: Option<Overview>,
    /// Saved, but laying the library out after failed: why.
    pub layout_error: Option<String>,
}

/// The editor's text not saved when the window last went
/// (`library_draft`), with what it was read from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    /// The editor's that keeps it: a forget names it, so one editor's never
    /// takes another's (`set_library_draft`).
    #[serde(default)]
    pub id: String,
    pub entry: Entry,
    pub root: String,
    #[serde(default)]
    pub root_id: String,
    pub revision: Option<String>,
    pub text: String,
}

/// How a skill's rename went (`library_rename_skill`'s `Renamed`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    #[default]
    Committed,
    RolledBack,
    RollbackFailed,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Renamed {
    pub outcome: Outcome,
    pub why: Option<String>,
    pub overview: Option<Overview>,
}

/// Luna's own text of a system text beside your override of it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SystemCompare {
    pub luna: String,
    pub yours: Option<String>,
}

/// How a reach takes in an account, the closest first (library/reach.rs
/// `closeness`): the closest reach wins it.
pub fn how(reach: &[String], a: &AccountRef) -> Option<String> {
    let key = a.key();
    for (selector, label) in [
        (key.as_str(), "named for it".to_owned()),
        (a.provider.key(), format!("as every {} account", a.provider.label())),
        (ALL, "as every account".to_owned()),
    ] {
        if selector != ALL && excluded(reach, selector) {
            return None;
        }
        if reach.iter().any(|r| r == selector) {
            return Some(label);
        }
    }
    None
}

fn excluded(reach: &[String], selector: &str) -> bool {
    reach.iter().any(|r| r.strip_prefix('!') == Some(selector))
}

/// A reach as the core keeps it (reach.rs `tidy_reach`): `all` alone, a CLI
/// without its own accounts, nothing twice. Keep narrower selectors
/// alongside exclusions since they can restore reach.
pub fn tidy(mut reach: Vec<String>) -> Vec<String> {
    if reach.iter().any(|r| r.starts_with('!')) {
        let mut seen = std::collections::BTreeSet::new();
        reach.retain(|r| seen.insert(r.clone()));
        return reach;
    }
    if reach.iter().any(|r| r == ALL) {
        return vec![ALL.into()];
    }
    let mut out: Vec<String> = Vec::new();
    for r in &reach {
        let under_cli = r.split_once('/').is_some_and(|(p, _)| reach.iter().any(|x| x == p));
        if !under_cli && !out.contains(r) {
            out.push(r.clone());
        }
    }
    out
}

/// What a reach picker's face says.
pub fn describe(reach: &[String]) -> String {
    let excludes: Vec<_> = reach.iter().filter_map(|r| r.strip_prefix('!')).collect();
    let (reincluded, includes): (Vec<_>, Vec<_>) = reach
        .iter()
        .map(String::as_str)
        .filter(|r| !r.starts_with('!') && !excludes.contains(r))
        .partition(|r| r.split_once('/').is_some_and(|(provider, _)| excludes.contains(&provider)));
    if includes.is_empty() && reincluded.is_empty() {
        return "Nowhere".into();
    }
    if includes.contains(&ALL) && excludes.is_empty() {
        return "All accounts".into();
    }
    fn label(selector: &str) -> &str {
        match selector {
            ALL => "All accounts",
            "claude" => "All Claude Code",
            "codex" => "All Codex",
            other => other,
        }
    }
    if includes.is_empty() {
        return reincluded.join(", ");
    }
    let mut text = includes.into_iter().map(label).collect::<Vec<_>>().join(", ");
    if !excludes.is_empty() {
        text.push_str(" except ");
        text.push_str(&excludes.into_iter().map(label).collect::<Vec<_>>().join(", "));
    }
    if !reincluded.is_empty() {
        text.push_str(", but ");
        text.push_str(&reincluded.join(", "));
    }
    text
}

/// Where a layout pass of the library stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum SyncState {
    #[default]
    Idle,
    Syncing,
    Synced(SyncReport),
    Failed(String),
}

/// What a Sync's pass did and left, from the overview it answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncReport {
    /// Copies the library's was written into: put there, or over Luna's
    /// own copy that was behind or changed there (backed up first).
    pub written: usize,
    /// Luna's copies no longer wanted, taken out.
    pub removed: usize,
    /// Places holding a file Luna did not write, left alone.
    pub foreign: usize,
    /// What it could not write or take out, a line each with why.
    pub failed: Vec<String>,
}

impl SyncReport {
    pub fn of(o: &Overview) -> SyncReport {
        let mut failed: Vec<String> =
            o.places("failed").map(|p| format!("{}: {}", p.dest, p.problem.as_deref().unwrap_or("no reason given"))).collect();
        // Not written: the copy changed there while the pass was at it.
        for p in o.places("behind").chain(o.places("missing")) {
            failed.push(format!("{}: changed there while Sync was at it; left for the next", p.dest));
        }
        failed.extend(o.not_removed.iter().cloned());
        SyncReport { written: o.written.len(), removed: o.removed.len(), foreign: o.places("taken").count(), failed }
    }

    /// Everything Luna manages holds what the library says.
    pub fn clean(&self) -> bool {
        self.failed.is_empty()
    }

    /// In words.
    pub fn said(&self) -> String {
        let count = |n: usize, one: &str, many: &str| if n == 1 { one.to_owned() } else { format!("{n} {many}") };
        let mut out = if self.clean() {
            "Synced: every copy Luna manages holds what the library says.".to_owned()
        } else {
            "Synced, but not everything Luna manages holds what the library says.".to_owned()
        };
        let mut done = Vec::new();
        if self.written > 0 {
            done.push(format!("{} written", count(self.written, "a copy", "copies")));
        }
        if self.removed > 0 {
            done.push(format!("{} no longer wanted taken out", count(self.removed, "a copy", "copies")));
        }
        if !done.is_empty() {
            let line = done.join(", ");
            out.push_str(&format!(" {}{} (a changed one backed up first).", line[..1].to_uppercase(), &line[1..]));
        }
        if self.foreign > 0 {
            out.push_str(&format!(" {} left alone.", count(self.foreign, "A file Luna did not write is", "files Luna did not write are")));
        }
        for line in &self.failed {
            out.push_str(&format!(" Not done: {line}."));
        }
        out
    }
}

/// The library as the core last answered it, and the commands that change
/// it: each answers the overview after the change, which is kept unless an
/// answer to a later command came first.
pub struct Library {
    host: Attachment,
    pub overview: Option<Overview>,
    /// Why the last command failed.
    pub error: Option<String>,
    folder_load_error: Option<String>,
    /// Commands still out.
    pub pending: usize,
    pub sync: SyncState,
    asked: u64,
    shown: u64,
}

impl Library {
    pub(crate) fn new(host: Attachment) -> Library {
        Library { host, overview: None, error: None, folder_load_error: None, pending: 0, sync: SyncState::Idle, asked: 0, shown: 0 }
    }

    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        let read = self.run(cmd::LIBRARY_OVERVIEW, json!({}), cx);
        cx.spawn(async move |this, cx| {
            if read.await {
                let _ = this.update(cx, |l, cx| {
                    if !l.busy()
                        && l.overview.as_ref().is_some_and(|o| {
                            o.source_problem.is_none()
                                && o.removal_confirmation.is_none()
                                && (o.pending_removals
                                    || o.places.iter().any(|place| matches!(place.status.as_str(), "missing" | "behind")))
                        })
                    {
                        l.sync_now(cx);
                    }
                });
            }
        })
        .detach();
    }

    fn load_folders(&mut self, cx: &mut Context<Self>) -> Task<bool> {
        self.folder_load_error = None;
        let task = self.run_answer::<Overview>(cmd::LIBRARY_FOLDER_OVERVIEW, json!({}), |o| Some(o.clone()), cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |l, cx| {
                l.folder_load_error = result.as_ref().err().cloned();
                cx.notify();
            });
            result.is_ok()
        })
    }

    pub fn busy(&self) -> bool {
        self.pending > 0
    }

    /// Runs a command that answers with the overview and keeps it; the task
    /// says whether it went through.
    pub fn run(&mut self, command: &str, args: Value, cx: &mut Context<Self>) -> Task<bool> {
        let task = self.run_answer::<Option<Overview>>(command, args, Option::clone, cx);
        cx.spawn(async move |_, _| task.await.is_ok())
    }

    /// Runs a command whose answer `overview_of` takes the overview from
    /// (where it has one), keeps that, and hands the whole answer back.
    pub fn run_answer<T: DeserializeOwned + 'static>(
        &mut self,
        command: &str,
        args: Value,
        overview_of: fn(&T) -> Option<Overview>,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, String>> {
        self.asked += 1;
        let mine = self.asked;
        self.pending += 1;
        cx.notify();
        let answer = ask::<T>(&self.host, command, args);
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            this.update(cx, |l, cx| {
                l.pending -= 1;
                match &got {
                    // An answer older than the one shown is dropped: a look
                    // asked before a click must not undo what it changed.
                    Ok(t) if mine > l.shown => {
                        l.shown = mine;
                        if let Some(o) = overview_of(t) {
                            l.overview = Some(o);
                        }
                        if matches!(l.sync, SyncState::Failed(_)) {
                            l.sync = SyncState::Idle;
                        }
                        l.error = None;
                    }
                    Ok(_) => {}
                    Err(e) if mine > l.shown => l.error = Some(e.clone()),
                    Err(_) => {}
                }
                cx.notify();
                got
            })
            .unwrap_or_else(|_| Err("the library window went".into()))
        })
    }

    /// Lays the library out now (ADR-0030): Luna's own copies written over
    /// with the library's or put back, those no longer wanted taken out, a
    /// changed one backed up first; a file Luna did not write left alone.
    /// Says what it wrote, took out and left alone, and what it could not do.
    pub fn sync_now(&mut self, cx: &mut Context<Self>) {
        self.lay_out(None, cx);
    }

    pub fn confirm_layout(&mut self, token: &str, cx: &mut Context<Self>) {
        if self.overview.as_ref().and_then(|o| o.removal_confirmation.as_ref()).is_some_and(|p| p.token == token) {
            self.lay_out(Some(token), cx);
        }
    }

    fn lay_out(&mut self, confirmation: Option<&str>, cx: &mut Context<Self>) {
        self.sync = SyncState::Syncing;
        let args = confirmation.map_or_else(|| json!({}), |token| json!({ "confirmation": token }));
        let pass = self.run_answer::<Option<Overview>>(cmd::LIBRARY_SYNC, args, Option::clone, cx);
        cx.spawn(async move |this, cx| {
            let state = match pass.await {
                Ok(Some(o)) => {
                    if let Some(problem) = &o.source_problem {
                        SyncState::Failed(problem.clone())
                    } else if o.removal_confirmation.is_some() {
                        // The header shows the new confirmation, if any.
                        SyncState::Idle
                    } else {
                        SyncState::Synced(SyncReport::of(&o))
                    }
                }
                Ok(None) => SyncState::Failed("the core answered no overview".into()),
                Err(e) => SyncState::Failed(e),
            };
            let _ = this.update(cx, |l, cx| {
                l.sync = state;
                cx.notify();
            });
        })
        .detach();
    }

    /// A skill renamed; the task has how it went, or why it was refused with
    /// nothing changed (also kept as `error`). Rolled back or not, a rename
    /// that failed partway is said in `error` too.
    pub fn rename_skill(&mut self, from: &str, to: &str, cx: &mut Context<Self>) -> Task<Option<Outcome>> {
        let task = self.run_answer::<Renamed>(cmd::LIBRARY_RENAME_SKILL, json!({ "from": from, "to": to }), |r| r.overview.clone(), cx);
        let guests = folder_rule_targets(cx);
        let (from, to) = (from.to_owned(), to.to_owned());
        cx.spawn(async move |this, cx| {
            let r = task.await.ok()?;
            let why = r.why.clone().unwrap_or_default();
            let said = match r.outcome {
                Outcome::Committed => move_guest_folder_rules(guests, &from, &to).await,
                Outcome::RolledBack => Some(format!("{from} was not renamed: {why}. Everything is as it was.")),
                Outcome::RollbackFailed => Some(format!("{from} was renamed {to} only partly, and could not be put back: {why}")),
            };
            if said.is_some() {
                let _ = this.update(cx, |l, cx| {
                    l.error = said;
                    cx.notify();
                });
            }
            Some(r.outcome)
        })
    }

    /// Another folder for the library; empty, back to Luna's own.
    pub fn set_source(&mut self, path: &str, cx: &mut Context<Self>) -> Task<bool> {
        self.run(cmd::LIBRARY_SET_SOURCE, json!({ "path": path }), cx)
    }

    pub fn create(&mut self, entry: &Entry, cx: &mut Context<Self>) -> Task<bool> {
        match entry {
            Entry::Skill(n) => self.run(cmd::LIBRARY_NEW_SKILL, json!({ "name": n }), cx),
            Entry::Instructions(n) => self.run(cmd::LIBRARY_NEW_INSTRUCTIONS, json!({ "name": n }), cx),
            Entry::System(_) => Task::ready(false),
        }
    }

    pub fn rename(&mut self, entry: &Entry, to: &str, cx: &mut Context<Self>) -> Task<bool> {
        let to = to.trim();
        match entry {
            _ if to.is_empty() || to == entry.name() => Task::ready(false),
            Entry::Skill(n) => {
                let task = self.rename_skill(&n.clone(), to, cx);
                cx.spawn(async move |_, _| task.await == Some(Outcome::Committed))
            }
            Entry::Instructions(n) => self.run(cmd::LIBRARY_RENAME_INSTRUCTIONS, json!({ "from": n, "to": to }), cx),
            Entry::System(_) => Task::ready(false),
        }
    }

    /// Takes it out of the library, into Luna's backups.
    pub fn delete(&mut self, entry: &Entry, cx: &mut Context<Self>) -> Task<bool> {
        match entry {
            Entry::Skill(n) => self.run(cmd::LIBRARY_DELETE_SKILL, json!({ "name": n }), cx),
            Entry::Instructions(n) => self.run(cmd::LIBRARY_DELETE_INSTRUCTIONS, json!({ "name": n }), cx),
            Entry::System(_) => Task::ready(false),
        }
    }

    /// The accounts a skill or instructions for some roles are meant for. An
    /// account's own file is chosen scope by scope (`choose_account_file`).
    pub fn set_reach(&mut self, entry: &Entry, reach: Vec<String>, cx: &mut Context<Self>) -> Task<bool> {
        let reach = tidy(reach);
        match entry {
            Entry::Skill(n) => self.run(cmd::LIBRARY_SET_ACCOUNTS, json!({ "skill": n, "accounts": reach }), cx),
            Entry::Instructions(n) => self.run(cmd::LIBRARY_SET_INSTRUCTIONS, json!({ "name": n, "accounts": reach }), cx),
            Entry::System(_) => Task::ready(false),
        }
    }

    /// Makes a file, or none, the choice of `scope` for its accounts' own
    /// file, or gives it up there. The core is told the scope alone, so that
    /// no other scope changes with it.
    fn choose_account_file(
        &mut self,
        file: &placement::AccountFile,
        scope: &placement::Scope,
        chosen: bool,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        if self.busy() {
            return Task::ready(false);
        }
        let choice = json!({ "name": file.name(), "scope": scope.key(), "chosen": chosen });
        self.run(cmd::LIBRARY_CHOOSE_INSTRUCTIONS, choice, cx)
    }

    /// Back to what `scope` inherits: its choices taken out, one for each
    /// place where it has two.
    fn inherit_account_files(&mut self, files: Vec<placement::AccountFile>, scope: placement::Scope, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            for file in files {
                let Ok(task) = this.update(cx, |l, cx| l.choose_account_file(&file, &scope, false, cx)) else { return };
                if !task.await {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn set_audience(&mut self, entry: &Entry, audience: Audience, cx: &mut Context<Self>) -> Task<bool> {
        self.run(cmd::LIBRARY_SET_AUDIENCE, json!({ "entry": entry, "audience": audience }), cx)
    }

    /// Where an entry runs.
    pub fn set_runs_on(&mut self, entry: &Entry, runs_on: RunsOn, cx: &mut Context<Self>) -> Task<bool> {
        self.run(cmd::LIBRARY_SET_RUNS_ON, json!({ "entry": entry, "runsOn": runs_on }), cx)
    }

    /// A folder listed, saying nothing yet; or taken off with all it says.
    pub fn set_folder(&mut self, path: &str, listed: bool, cx: &mut Context<Self>) -> Task<bool> {
        self.run(cmd::LIBRARY_SET_FOLDER, json!({ "path": path, "listed": listed }), cx)
    }

    pub fn add_folder(&mut self, path: String, cx: &mut Context<Self>) -> Task<Option<String>> {
        let task = self.run_answer::<Overview>(cmd::LIBRARY_SET_FOLDER, json!({"path":path,"listed":true}), |o| Some(o.clone()), cx);
        cx.spawn(async move |_, _| task.await.ok().map(|o| o.selected_folder.unwrap_or(path)))
    }

    fn widen_folder(&mut self, path: &str, cx: &mut Context<Self>) -> Task<Result<Widened, String>> {
        self.run_answer::<Widened>(cmd::LIBRARY_WIDEN_FOLDER, json!({ "path": path }), |w| w.overview.clone(), cx)
    }

    /// The accounts whose sessions in a folder get a skill; None: the folder
    /// says nothing of it.
    pub fn set_folder_skill(&mut self, path: &str, skill: &str, reach: Option<Vec<String>>, cx: &mut Context<Self>) -> Task<bool> {
        let reach = reach.map(tidy);
        self.run(cmd::LIBRARY_SET_FOLDER_SKILL, json!({ "path": path, "skill": skill, "accounts": reach }), cx)
    }

    /// Back to Luna's own text: the override goes to the backups.
    pub fn system_reset(&mut self, name: &str, cx: &mut Context<Self>) -> Task<bool> {
        self.run(cmd::LIBRARY_SYSTEM_RESET, json!({ "name": name }), cx)
    }

    /// The library's folder, or a skill's, in the file manager.
    pub fn open_folder(&self, skill: Option<&str>, cx: &mut Context<Self>) {
        let answer = self.host.call(cmd::LIBRARY_OPEN, json!({ "skill": skill }));
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = answer.await {
                    log::warn!("library_open: {e}");
                }
            })
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acc(p: Provider, n: &str) -> AccountRef {
        AccountRef { provider: p, name: n.into() }
    }

    #[test]
    fn a_reach_takes_an_account_in_by_its_closest_entry_and_is_kept_tidy() {
        let work = acc(Provider::Claude, "work");
        let r = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(how(&r(&["claude/work", "all"]), &work).as_deref(), Some("named for it"));
        assert_eq!(how(&r(&["claude"]), &work).as_deref(), Some("as every Claude Code account"));
        assert_eq!(how(&r(&["all"]), &work).as_deref(), Some("as every account"));
        assert_eq!(how(&r(&["codex"]), &work), None);
        assert_eq!(tidy(r(&["claude/work", "all", "codex"])), r(&["all"]));
        assert_eq!(tidy(r(&["claude/work", "claude", "codex/x", "codex/x"])), r(&["claude", "codex/x"]));
        assert_eq!(describe(&[]), "Nowhere");
        assert_eq!(describe(&r(&["claude", "codex/home"])), "All Claude Code, codex/home");
    }

    #[test]
    fn reach_exclusions_survive_tidy_and_control_the_accounts_shown() {
        let work = acc(Provider::Claude, "work");
        let r = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let except_work = r(&["all", "!claude/work"]);
        assert_eq!(tidy(r(&["all", "!claude/work", "!claude/work"])), except_work);
        assert_eq!(describe(&except_work), "All accounts except claude/work");
        assert_eq!(
            describe(&r(&["!claude", "all", "!codex/home", "claude/work"])),
            "All accounts except All Claude Code, codex/home, but claude/work"
        );
        assert_eq!(describe(&r(&["all", "!claude", "claude/work"])), "All accounts except All Claude Code, but claude/work");
        assert_eq!(describe(&r(&["!claude", "!codex/home"])), "Nowhere");
        assert_eq!(how(&except_work, &work), None);
        assert_eq!(how(&r(&["all", "claude/work", "!claude/work"]), &work), None);
        assert_eq!(how(&r(&["all", "!claude", "claude/work"]), &work).as_deref(), Some("named for it"));
    }

    #[test]
    fn each_system_text_says_what_it_is() {
        let text = |name: &str| SystemText {
            name: name.into(),
            kind: "note".into(),
            state: "luna".into(),
            version: "0.22.0".into(),
            sha256: "0123456789abcdef".into(),
            path: String::new(),
            problem: None,
        };
        assert!(text("note").what().starts_with("The note after a task another agent gives a lead or a helper"));
        assert!(text("role-lead").what().starts_with("What a lead"));
        assert!(text("note-lead").what().starts_with("Served by Luna"), "0.21's names are no system text's");
    }

    #[test]
    fn an_audience_reads_and_writes_as_the_page_says_it() {
        let every: Audience = serde_json::from_value(json!("every")).unwrap();
        assert!(every.every());
        let some: Audience = serde_json::from_value(json!(["chat", "helper"])).unwrap();
        assert_eq!(some, Audience { chat: true, lead: false, helper: true });
        assert_eq!(serde_json::to_value(some).unwrap(), json!(["chat", "helper"]));
        assert_eq!(serde_json::to_value(every).unwrap(), json!("every"));
        // Nobody's is no audience at all.
        let chats = Audience { chat: true, lead: false, helper: false };
        assert_eq!(chats.flipped(Role::Chat), None);
        assert_eq!(chats.flipped(Role::Lead), Some(Audience { chat: true, lead: true, helper: false }));
        assert_eq!(serde_json::to_value(Entry::Instructions("main".into())).unwrap(), json!({ "instructions": "main" }));
    }

    #[test]
    fn a_place_reads_as_the_core_says_it_and_never_leaves_an_entry_nowhere() {
        let read: Vec<Skill> = serde_json::from_value(
            json!([{ "name": "a" }, { "name": "b", "runsOn": "thisPc" }, { "name": "c", "runsOn": "environments" }]),
        )
        .unwrap();
        assert_eq!(read.iter().map(|s| s.runs_on).collect::<Vec<_>>(), [RunsOn::Both, RunsOn::ThisPc, RunsOn::Environments]);
        assert_eq!(serde_json::to_value(RunsOn::ThisPc).unwrap(), json!("thisPc"));
        assert_eq!(RunsOn::Both.flipped(RunPlace::ThisPc), Some(RunsOn::Environments));
        assert_eq!(RunsOn::ThisPc.flipped(RunPlace::ThisPc), None);
        assert_eq!(RunsOn::ThisPc.flipped(RunPlace::Environments), Some(RunsOn::Both));
        assert_eq!(RunsOn::Environments.qualify("Set here"), "Set here · Environments only");
        assert_eq!(RunsOn::Both.qualify("Set here"), "Set here");
    }

    /// An environment is sent nothing that runs only on This PC, and one
    /// that has not taken a change yet still lists its old copy: This PC's
    /// word on the place is the one shown.
    #[test]
    fn an_environments_overview_takes_the_places_from_this_pc() {
        let skill = |name: &str, runs_on| Skill { name: name.into(), runs_on, ..Default::default() };
        let pc = Overview {
            skills: vec![skill("audit", RunsOn::ThisPc), skill("deploy", RunsOn::Environments), skill("old", RunsOn::ThisPc)],
            instructions: vec![Instructions { name: "pc-rules".into(), runs_on: RunsOn::ThisPc, ..Default::default() }],
            ..Default::default()
        };
        let guest = Overview {
            skills: vec![skill("deploy", RunsOn::Both), skill("mine", RunsOn::Both), skill("old", RunsOn::Both)],
            ..Default::default()
        };
        let shown = guest.placed_by(&pc);
        assert_eq!(
            shown.skills.iter().map(|s| (s.name.as_str(), s.runs_on)).collect::<Vec<_>>(),
            [("audit", RunsOn::ThisPc), ("deploy", RunsOn::Environments), ("mine", RunsOn::Both), ("old", RunsOn::ThisPc)]
        );
        assert_eq!(shown.instructions[0].name, "pc-rules");
    }

    #[test]
    fn a_sync_says_what_it_wrote_took_out_left_and_could_not_do() {
        let clean = SyncReport::default();
        assert_eq!(clean.said(), "Synced: every copy Luna manages holds what the library says.");
        let r = SyncReport { written: 2, removed: 1, foreign: 1, ..SyncReport::default() };
        assert_eq!(
            r.said(),
            "Synced: every copy Luna manages holds what the library says. 2 copies written, a copy no longer wanted taken out (a changed one backed up first). A file Luna did not write is left alone."
        );
        let r = SyncReport { removed: 3, ..SyncReport::default() };
        assert!(r.said().contains(" 3 copies no longer wanted taken out (a changed"), "{}", r.said());
        let r = SyncReport { failed: vec!["/a/skills/x: its backup would not write".into()], ..SyncReport::default() };
        assert!(!r.clean());
        assert!(r.said().starts_with("Synced, but not everything"), "{}", r.said());
        assert!(r.said().contains("Not done: /a/skills/x: its backup would not write."));
    }
}
