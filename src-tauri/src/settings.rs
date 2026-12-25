//! The settings the Rust side has to know on its own, such as where the
//! account folders live. They sit in `<data>/settings.json` rather than
//! the webview's localStorage because background threads (models.rs) need
//! them before, and without, any window asking.

use luna_window::dto::WaitingTexts;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

mod unread;
#[cfg(test)]
pub(crate) use unread::OwnSettings;
pub(crate) use unread::{first_read, watch};
pub use unread::{known, settings_unread, start_with_defaults, unread, UNREAD};

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Absolute path; None means the default (`Documents/luna-accounts`).
    pub accounts_root: Option<String>,
    /// Hold the machine awake while any session is busy (power/).
    pub keep_awake: bool,
    /// How long everything has to be quiet before an armed power-off counts down.
    pub quiet_window_s: u64,
    /// The last action armed, so the menu opens on it: shutdown | restart | hibernate | sleep.
    pub power_action: String,
    /// `provider/name` of accounts agents may not spawn on (agents/). Every
    /// account is available unless listed here.
    pub agent_blocked_accounts: Vec<String>,
    #[serde(skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub provider_account_health: crate::account_blocks::Health,

    /// The most sessions one chat may have under it, every generation counted
    /// (agents/spawn `max_descendants`, held to its range there).
    pub max_helpers: u32,
    /// The auto-compaction window or limit passed to delegates. 0 leaves it
    /// to the CLI.
    pub delegate_auto_compact_tokens: u32,
    /// Whether a person's chat may read and change these settings with Luna's tools
    /// (mcp/settings.rs).
    pub agent_settings: bool,

    /// Per provider, the account whose settings file the others copy
    /// (account_settings/sync.rs), by name.
    pub settings_parents: SettingsParents,
    /// Copy them once at every launch.
    pub settings_sync_on_start: bool,
    /// Folders whose projects Codex sessions start trusted on this machine,
    /// without an entry in any account's config.toml (codex/trust.rs).
    pub codex_trusted_roots: Vec<String>,
    /// Refresh project hook grants at each start, including resumes.
    pub trust_codex_hooks: bool,
    /// Whether a selection in a chat is copied as it is made: passed to each
    /// Codex chat (codex/launch.rs `copy_on_select_override`), written into a
    /// Claude Code account's `.claude.json` before each of its chats starts
    /// (claude/config.rs).
    pub copy_on_select: CopyOnSelect,
    /// What a chat's report ends on when it asks something of its person
    /// (agents/question.rs).
    pub waiting_texts: WaitingTexts,
    /// The user's skills and instructions, and where they are laid out
    /// (library/).
    pub library: LibrarySettings,
}

/// Whether the CLIs copy a selection in a chat as it is made: Luna turns
/// it off or on, or leaves it as the account has it. Off by default, as
/// Luna's terminal has it: selecting alone copies nothing.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CopyOnSelect {
    #[default]
    Off,
    On,
    /// As the account has it: nothing written.
    Account,
}

/// Which accounts something goes into: `all`, a provider's every account
/// (`claude`, `codex`) or one account (`provider/name`) per entry. A
/// skill or role-specific reach excludes a provider or account prefixed
/// with `!` at that closeness.
pub type Reach = Vec<String>;

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", try_from = "LibrarySettingsFile")]
pub struct LibrarySettings {
    /// Absolute path of the library's folder; None means `<data>/library`.
    pub source: Option<String>,
    /// The accounts each instructions file goes into, by its name. An
    /// account gets one: the one whose reach names it most closely.
    pub instructions: std::collections::BTreeMap<String, Reach>,
    /// Accounts that get no instructions, even where another reach takes
    /// them in less closely.
    pub no_instructions: Reach,
    /// The accounts each skill goes into, by the skill's name: wherever no
    /// folder says otherwise. One no account gets is not here.
    pub skills: std::collections::BTreeMap<String, Reach>,
    /// Folders the user named, each saying for its sessions which accounts
    /// get a skill there.
    pub folders: Vec<LibraryFolder>,
    /// Whose sessions an instructions file or a skill is for, where that is
    /// not every session's (library/audience.rs).
    #[serde(skip_serializing_if = "Audiences::is_empty")]
    pub audience: Audiences,
    /// Where an instructions file or a skill runs, where that is not both on
    /// This PC and in environments (library/runs_on.rs).
    #[serde(skip_serializing_if = "RunPlaces::is_empty")]
    pub runs_on: RunPlaces,
    /// Old folder choices to report when a settings save removes them.
    #[serde(skip_serializing)]
    pub(crate) removed_folder_instructions: Vec<String>,
}

impl LibrarySettings {
    /// The settings a core at `place` lays out and starts sessions by: what
    /// runs only elsewhere is in no reach and in no folder's rules, so that
    /// nothing read after this, the winner of an account's instructions
    /// included, can bring it back.
    ///
    /// Of the files laid into accounts, one that runs only at `place` takes
    /// each selector of its reach from those that run in both, and from no
    /// instructions: they keep it for the other place. An environment is sent
    /// the settings so (environments/seed.rs), which settles it for a core
    /// that does not know `runs_on` too.
    pub fn at(&self, place: RunPlace) -> LibrarySettings {
        let mut here = self.clone();
        here.instructions.retain(|name, _| self.runs_on.instructions_on(name).takes(place));
        here.audience.instructions.retain(|name, _| self.runs_on.instructions_on(name).takes(place));
        here.skills.retain(|name, _| self.runs_on.skill_on(name).takes(place));
        here.audience.skills.retain(|name, _| self.runs_on.skill_on(name).takes(place));
        for folder in &mut here.folders {
            folder.skills.retain(|name, _| self.runs_on.skill_on(name).takes(place));
        }
        // A reach with an exclusion needs repair and gives or takes nothing.
        let competes = |name: &str, reach: &Reach| {
            self.audience.instructions.get(name).is_none_or(|a| a.is_every()) && !reach.iter().any(|r| r.starts_with('!'))
        };
        let both = |name: &str| self.runs_on.instructions_on(name) == RunsOn::Both;
        let own = here.instructions.iter().filter(|(name, reach)| !both(name) && competes(name, reach));
        let taken: std::collections::BTreeSet<String> = own.flat_map(|(_, reach)| reach.iter().cloned()).collect();
        if !here.no_instructions.iter().any(|r| r.starts_with('!')) {
            here.no_instructions.retain(|r| !taken.contains(r));
        }
        here.instructions.retain(|name, reach| {
            if both(name) && competes(name, reach) {
                reach.retain(|r| !taken.contains(r));
            }
            !reach.is_empty()
        });
        here
    }
}

/// A place Luna runs sessions in: This PC, or any Docker environment, there
/// now or added later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPlace {
    ThisPc,
    Environments,
}

impl RunPlace {
    pub const ALL: [RunPlace; 2] = [RunPlace::ThisPc, RunPlace::Environments];
}

/// Where a library entry runs. Both is never written: an entry the settings
/// do not name runs in both, as every one did before there was a choice. A
/// word this Luna does not know makes the settings unreadable, as an unknown
/// audience does: a guess could give a session what it is not to have.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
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

    /// Whether some place runs both this entry and the other.
    pub fn meets(self, other: RunsOn) -> bool {
        RunPlace::ALL.into_iter().any(|p| self.takes(p) && other.takes(p))
    }
}

/// The library's entries that run in one place only, by kind and name.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct RunPlaces {
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub instructions: std::collections::BTreeMap<String, RunsOn>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub skills: std::collections::BTreeMap<String, RunsOn>,
}

impl RunPlaces {
    pub fn is_empty(&self) -> bool {
        self.instructions.is_empty() && self.skills.is_empty()
    }

    pub fn instructions_on(&self, name: &str) -> RunsOn {
        self.instructions.get(name).copied().unwrap_or_default()
    }

    pub fn skill_on(&self, name: &str) -> RunsOn {
        self.skills.get(name).copied().unwrap_or_default()
    }
}

/// The three kinds of session Luna starts, by who gave it its task: the
/// person's own chat in a pane; a helper another session started with Luna's
/// tools, able to start helpers of its own (a lead); and one started without
/// them (a helper).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Chat,
    Lead,
    Helper,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Chat, Role::Lead, Role::Helper];
}

/// Whose sessions a library entry is for: every session (the default, so
/// nothing changes until the person chooses), or the roles named. Written as
/// `"every"` or a list of roles; read from what earlier Lunas wrote too:
/// `"both"` is every session, `"chats"` the person's chats, `"helpers"` every
/// session another started, a lead as much as a helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Audience {
    pub chat: bool,
    pub lead: bool,
    pub helper: bool,
}

impl Default for Audience {
    fn default() -> Self {
        Audience::EVERY
    }
}

impl Audience {
    pub const EVERY: Audience = Audience { chat: true, lead: true, helper: true };
    pub const CHATS: Audience = Audience { chat: true, lead: false, helper: false };

    pub fn of(roles: &[Role]) -> Audience {
        let has = |r| roles.contains(&r);
        let a = Audience { chat: has(Role::Chat), lead: has(Role::Lead), helper: has(Role::Helper) };
        // None at all would be an entry nobody gets: every session's, as an
        // audience never chosen is.
        if a.roles().is_empty() {
            Audience::EVERY
        } else {
            a
        }
    }

    pub fn is_every(self) -> bool {
        self == Audience::EVERY
    }

    /// Whether a session of this role is meant to see the entry.
    pub fn takes(self, role: Role) -> bool {
        match role {
            Role::Chat => self.chat,
            Role::Lead => self.lead,
            Role::Helper => self.helper,
        }
    }

    pub fn roles(self) -> Vec<Role> {
        Role::ALL.into_iter().filter(|r| self.takes(*r)).collect()
    }

    /// The word a Luna before roles (0.17) wrote for this audience, where it
    /// had one: its helpers were leads and helpers alike.
    fn word_before_roles(self) -> Option<&'static str> {
        if self.is_every() {
            Some("both")
        } else if self == Audience::CHATS {
            Some("chats")
        } else if self == Audience::of(&[Role::Lead, Role::Helper]) {
            Some("helpers")
        } else {
            None
        }
    }
}

/// An audience as the file may hold it: a word, or a list of roles.
#[derive(Deserialize)]
#[serde(untagged)]
enum AudienceField {
    Word(String),
    Roles(Vec<Role>),
}

impl TryFrom<AudienceField> for Audience {
    type Error = String;

    fn try_from(f: AudienceField) -> Result<Self, String> {
        match f {
            AudienceField::Roles(roles) => Ok(Audience::of(&roles)),
            AudienceField::Word(w) => match w.as_str() {
                "every" | "both" => Ok(Audience::EVERY),
                "chats" => Ok(Audience::CHATS),
                "helpers" => Ok(Audience::of(&[Role::Lead, Role::Helper])),
                other => Err(format!("unknown audience {other:?}")),
            },
        }
    }
}

impl<'de> Deserialize<'de> for Audience {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Audience::try_from(AudienceField::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

impl Serialize for Audience {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.is_every() {
            s.serialize_str("every")
        } else {
            self.roles().serialize(s)
        }
    }
}

/// The library's entries whose audience is not every session's, by kind and
/// name: an instructions file and a skill may share a name.
#[derive(Clone, Default)]
pub struct Audiences {
    pub instructions: std::collections::BTreeMap<String, Audience>,
    pub skills: std::collections::BTreeMap<String, Audience>,
}

impl Audiences {
    pub fn is_empty(&self) -> bool {
        self.instructions.is_empty() && self.skills.is_empty()
    }
}

/// Written so that Luna 0.17, rolled back to, still reads the whole file:
/// `instructions` and `skills` hold its words ("chats", "helpers") for the
/// audiences it has one for, and `roles`, which it ignores as it ignores
/// every key it does not know, holds them all as lists of roles; an entry for
/// a set it has no word for (leads alone, chats and helpers) is every
/// session's to it. This Luna reads `roles` where it is there
/// (`LibrarySettings`' TryFrom).
impl Serialize for Audiences {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        type ByName<'a, T> = std::collections::BTreeMap<&'a str, T>;
        fn words(m: &std::collections::BTreeMap<String, Audience>) -> ByName<'_, &'static str> {
            m.iter().filter_map(|(n, a)| Some((n.as_str(), a.word_before_roles()?))).collect()
        }
        let (instructions, skills) = (words(&self.instructions), words(&self.skills));
        let mut st = s.serialize_struct("Audiences", 3)?;
        for (key, words) in [("instructions", &instructions), ("skills", &skills)] {
            match words.is_empty() {
                true => st.skip_field(key)?,
                false => st.serialize_field(key, words)?,
            }
        }
        let roles: ByName<'_, &std::collections::BTreeMap<String, Audience>> =
            [("instructions", &self.instructions), ("skills", &self.skills)].into_iter().filter(|(_, m)| !m.is_empty()).collect();
        st.serialize_field("roles", &roles)?;
        st.end()
    }
}

/// `Audiences` as the file holds them, each value as written: this Luna's
/// under `roles`, a Luna before roles' words beside them or alone.
#[derive(Deserialize, Default)]
#[serde(default)]
struct AudiencesFile {
    instructions: std::collections::BTreeMap<String, AudienceField>,
    skills: std::collections::BTreeMap<String, AudienceField>,
    roles: Option<AudienceRolesFile>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AudienceRolesFile {
    instructions: std::collections::BTreeMap<String, AudienceField>,
    skills: std::collections::BTreeMap<String, AudienceField>,
}

/// The library's settings as the file may hold them: before a reach, the
/// instructions were on or off for every account and `everywhere` named the
/// skills that went into every account; before there could be several
/// instructions, the one file had a reach of its own — now `main`'s. Before
/// a folder gave each skill a reach of its own, it ticked skills (`skills`)
/// or turned them off (`off`), and `folders_only` named the skills a tick
/// gave only to their own accounts — into none of them as a whole.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct LibrarySettingsFile {
    source: Option<String>,
    instructions: Option<InstructionsField>,
    no_instructions: Reach,
    skills: std::collections::BTreeMap<String, Reach>,
    everywhere: Vec<String>,
    folders: Vec<LibraryFolderFile>,
    folders_only: Vec<String>,
    audience: AudiencesFile,
    runs_on: RunPlaces,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct LibraryFolderFile {
    path: String,
    skills: Option<FolderSkillsField>,
    off: Vec<String>,
    instructions: std::collections::BTreeMap<String, Option<String>>,
    slug: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FolderSkillsField {
    Ticked(Vec<String>),
    ByName(std::collections::BTreeMap<String, Reach>),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum InstructionsField {
    On(bool),
    Reach(Reach),
    ByName(std::collections::BTreeMap<String, Reach>),
}

/// The name the one instructions file of old goes by in the library
/// (library/skills.rs moves the file to match).
pub const FIRST_INSTRUCTIONS: &str = "main";

impl TryFrom<LibrarySettingsFile> for LibrarySettings {
    type Error = String;

    fn try_from(f: LibrarySettingsFile) -> Result<Self, String> {
        let mut skills = f.skills;
        for name in f.everywhere {
            skills.entry(name).or_insert_with(|| vec!["all".into()]);
        }
        let first = |reach: Reach| std::collections::BTreeMap::from([(FIRST_INSTRUCTIONS.to_string(), reach)]);
        // A tick gave a skill to every account's sessions there, or — folders
        // only — to its own accounts' alone, which then had it nowhere else;
        // off kept it from all of them.
        let mut removed_folder_instructions = Vec::new();
        let folders: Vec<LibraryFolder> = f
            .folders
            .into_iter()
            .map(|folder| {
                // A folder of before that ticked nothing could leave its
                // `skills` out and still turn some off.
                let skills = match folder.skills.unwrap_or(FolderSkillsField::Ticked(Vec::new())) {
                    FolderSkillsField::ByName(m) => m,
                    FolderSkillsField::Ticked(ticked) => {
                        let mut m: std::collections::BTreeMap<String, Reach> = folder.off.into_iter().map(|n| (n, Vec::new())).collect();
                        for name in ticked {
                            let reach = match f.folders_only.contains(&name) {
                                true => skills.get(&name).cloned().unwrap_or_default(),
                                false => vec!["all".into()],
                            };
                            m.insert(name, reach);
                        }
                        m
                    }
                };
                for (account, choice) in folder.instructions {
                    let choice = choice.as_deref().map_or_else(|| "no instructions".to_string(), |name| format!("instructions {name:?}"));
                    removed_folder_instructions.push(format!("folder {:?}, {account}: {choice}", folder.path));
                }
                LibraryFolder { path: folder.path, skills, slug: folder.slug }
            })
            .collect();
        for name in &f.folders_only {
            skills.remove(name);
        }
        // This Luna's file has every audience under `roles`, beside the
        // words a Luna before roles reads (`Audiences`' Serialize). Without
        // them the words are that Luna's. (Its `laidOut`, the person's chats'
        // instructions it laid into accounts, is not read: they go per
        // session now, library/audience.rs.)
        let (by_role, skills_by_role) = match f.audience.roles {
            Some(roles) => (roles.instructions, roles.skills),
            None => (f.audience.instructions, f.audience.skills),
        };
        type ByName<T> = std::collections::BTreeMap<String, T>;
        let read = |m: ByName<AudienceField>| -> Result<ByName<Audience>, String> {
            m.into_iter().map(|(n, a)| Audience::try_from(a).map(|a| (n, a))).filter(|r| !matches!(r, Ok((_, a)) if a.is_every())).collect()
        };
        let audience = Audiences { instructions: read(by_role)?, skills: read(skills_by_role)? };
        let mut runs_on = f.runs_on;
        for places in [&mut runs_on.instructions, &mut runs_on.skills] {
            places.retain(|_, on| *on != RunsOn::Both);
        }
        Ok(LibrarySettings {
            source: f.source,
            instructions: match f.instructions {
                Some(InstructionsField::On(true)) => first(vec!["all".into()]),
                Some(InstructionsField::On(false)) | None => Default::default(),
                Some(InstructionsField::Reach(r)) if r.is_empty() => Default::default(),
                Some(InstructionsField::Reach(r)) => first(r),
                Some(InstructionsField::ByName(m)) => m,
            },
            no_instructions: f.no_instructions,
            skills,
            folders,
            audience,
            runs_on,
            removed_folder_instructions,
        })
    }
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFolder {
    pub path: String,
    /// The accounts whose sessions here get a skill, by its name, in place
    /// of what it is meant for and of what a folder this one lies in says
    /// (library/folders.rs `gets_in`); empty, no account's. A skill not named here
    /// goes by those.
    pub skills: std::collections::BTreeMap<String, Reach>,
    /// The name its skills wait under (library/folders.rs `folder_slugs`), given once
    /// and kept: one read off its place in the list would pass to another
    /// folder as an earlier one goes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub slug: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct SettingsParents {
    pub claude: Option<String>,
    pub codex: Option<String>,
}

impl SettingsParents {
    /// The account `name` was renamed to `to`, or deleted: none is copied
    /// then. A new account of the name would otherwise be copied over the
    /// others with nobody having chosen it.
    pub(crate) fn follow(&mut self, provider: crate::provider::Provider, name: &str, to: Option<&str>) {
        let parent = match provider {
            crate::provider::Provider::Claude => &mut self.claude,
            crate::provider::Provider::Codex => &mut self.codex,
        };
        if parent.as_deref() == Some(name) {
            *parent = to.map(str::to_owned);
        }
    }
}

/// The window says of each setting what Luna starts with, from the same
/// `starts`.
impl Default for Settings {
    fn default() -> Self {
        use luna_window::starts;
        Settings {
            accounts_root: None,
            keep_awake: starts::KEEP_AWAKE,
            quiet_window_s: 120,
            power_action: "shutdown".into(),
            agent_blocked_accounts: Vec::new(),
            provider_account_health: Default::default(),
            max_helpers: crate::agents::spawn::HELPERS_DEFAULT,
            delegate_auto_compact_tokens: starts::DELEGATE_COMPACT_TOKENS,
            agent_settings: starts::AGENT_SETTINGS,
            settings_parents: SettingsParents::default(),
            settings_sync_on_start: false,
            codex_trusted_roots: Vec::new(),
            trust_codex_hooks: starts::TRUST_CODEX_HOOKS,
            copy_on_select: CopyOnSelect::default(),
            waiting_texts: WaitingTexts::default(),
            library: LibrarySettings::default(),
        }
    }
}

pub fn trust_codex_hooks() -> Result<bool, String> {
    Ok(get_checked()?.trust_codex_hooks)
}

pub fn set_trust_codex_hooks(on: bool) -> Result<bool, String> {
    update(|s| s.trust_codex_hooks = on)?;
    Ok(on)
}

/// Settings → New chats: copy on select.
pub fn copy_on_select() -> CopyOnSelect {
    get().copy_on_select
}

pub fn set_copy_on_select(value: CopyOnSelect) -> Result<CopyOnSelect, String> {
    update(|s| s.copy_on_select = value)?;
    Ok(value)
}

/// Settings → New chats: the texts a report ends on when it waits for the person.
pub fn waiting_texts() -> Result<WaitingTexts, String> {
    Ok(get_checked()?.waiting_texts)
}

pub fn set_waiting_texts(value: WaitingTexts) -> Result<WaitingTexts, String> {
    let value = value.checked()?;
    update(|s| s.waiting_texts = value.clone())?;
    Ok(value)
}

fn file() -> PathBuf {
    #[cfg(test)]
    if let Some(data) = crate::library::test_data_dir() {
        return data.join("settings.json");
    }
    crate::paths::data_dir().join("settings.json")
}

/// What the file was when it was last read: a write from elsewhere moves one
/// or the other.
type Stamp = Option<(std::time::SystemTime, u64)>;

fn stamp(path: &std::path::Path) -> Stamp {
    std::fs::metadata(path).ok().and_then(|m| Some((m.modified().ok()?, m.len())))
}

/// The file's settings; None only when there is no file. One that will not
/// read or parse is an error: taken for the defaults, it would have the
/// library take every copy out and the next write throw it all away.
fn read(path: &std::path::Path) -> Result<Option<Settings>, String> {
    read_noticing(path, legacy_notices(), write_legacy_notice)
}

/// Whether nothing is there under its name. A link to a file that is not
/// there is something: its drive may be back in a moment.
fn absent(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// The settings in `raw`. The mark some programs put before UTF-8 text is no
/// part of it.
fn parse(raw: &[u8]) -> serde_json::Result<Settings> {
    serde_json::from_slice(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw))
}

type LegacyNotices = Mutex<std::collections::BTreeSet<String>>;

fn legacy_notices() -> &'static LegacyNotices {
    static NOTICES: OnceLock<LegacyNotices> = OnceLock::new();
    NOTICES.get_or_init(LegacyNotices::default)
}

fn write_legacy_notice(note: &str) -> std::io::Result<()> {
    crate::log::write_checked("INFO", "settings", note)
}

fn notice_legacy_choices(
    settings: &Settings,
    seen: &LegacyNotices,
    mut log: impl FnMut(&str) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
    for choice in &settings.library.removed_folder_instructions {
        if !seen.contains(choice) {
            log(&format!("Ignoring legacy library folder instructions for {choice}"))?;
            seen.insert(choice.clone());
        }
    }
    Ok(())
}

fn read_noticing(
    path: &std::path::Path,
    seen: &LegacyNotices,
    log: impl FnMut(&str) -> std::io::Result<()>,
) -> Result<Option<Settings>, String> {
    let settings = match std::fs::read(path) {
        Ok(raw) => parse(&raw).map_err(|e| format!("{}: {e}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return if absent(path) { Ok(None) } else { Err(format!("{} is a link to a file that is not there", path.display())) };
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    // A read still works with a full disk. A save retries the notice before
    // replacing the settings file and losing the old choices.
    let _ = notice_legacy_choices(&settings, seen, log);
    Ok(Some(settings))
}

/// What came of this process's looks at its file.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Seen {
    /// None yet.
    #[default]
    Nothing,
    /// It was there and did not read, and never has; or an earlier process
    /// found it so, and it is gone (`unread::marked`).
    Broken,
    /// It read, or it was not there at the first look: a first run. For the
    /// rest of the process's life.
    Read,
}

/// The settings read last, the file's stamp then, and what is known of it.
type Cache = (Settings, Stamp, Seen);

fn cache() -> &'static Mutex<Cache> {
    // Tests have a settings file each, and none may meet another's.
    #[cfg(test)]
    {
        thread_local!(static S: &'static Mutex<Cache> = Box::leak(Box::default()));
        S.with(|s| *s)
    }
    #[cfg(not(test))]
    static S: OnceLock<Mutex<Cache>> = OnceLock::new();
    #[cfg(not(test))]
    S.get_or_init(Mutex::default)
}

fn cached() -> std::sync::MutexGuard<'static, Cache> {
    cache().lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads this process's file into what it knows. With no file: what was read
/// before stays in force, a first look finds a first run, and one seen broken,
/// by this process or one before it, is an error still, as what it said was
/// never known.
fn look(c: &mut Cache, path: &std::path::Path) -> Result<Settings, String> {
    let now = stamp(path);
    match read(path) {
        Ok(Some(s)) => {
            unread::unmark();
            *c = (s, now, Seen::Read);
        }
        Ok(None) if c.2 == Seen::Broken || c.2 == Seen::Nothing && unread::marked() => {
            c.2 = Seen::Broken;
            return Err(unread::gone(path));
        }
        Ok(None) => c.2 = Seen::Read,
        Err(e) => {
            unread::mark();
            if c.2 == Seen::Nothing {
                c.2 = Seen::Broken;
            }
            return Err(e);
        }
    }
    Ok(c.0.clone())
}

/// As in a process that has read nothing yet.
#[cfg(test)]
pub(crate) fn forget_for_test() {
    *cached() = Cache::default();
}

pub(crate) fn delegate_auto_compact_tokens(tokens: u32) -> Option<u32> {
    use luna_window::{DELEGATE_COMPACT_MAX, DELEGATE_COMPACT_MIN, DELEGATE_COMPACT_STEP};
    (tokens != 0).then(|| tokens.clamp(DELEGATE_COMPACT_MIN, DELEGATE_COMPACT_MAX) / DELEGATE_COMPACT_STEP * DELEGATE_COMPACT_STEP)
}

/// The settings as the file has them. Another process may write the file
/// too, so the copy in memory is only trusted while the file is unchanged —
/// one `stat` per read.
pub fn get() -> Settings {
    let path = file();
    let now = stamp(&path);
    let mut c = cached();
    if c.1 != now || now.is_none() {
        // A file that will not read, or is gone, keeps what was read last,
        // its stamp unchanged so the next call reads again.
        let _ = look(&mut c, &path);
    }
    c.0.clone()
}

/// `get` for what must not act on a guess: an error while the file does not
/// read, rather than what was read last or — in a process that has read
/// nothing yet — the defaults. A library pass on those would take out every
/// copy the real settings want. One gone since it was read is none: what it
/// said last stands (`look`).
pub fn get_checked() -> Result<Settings, String> {
    look(&mut cached(), &file())
}

/// The settings for a look at what they say: as the file has them, or as they
/// were read last, with why the file does not read now. An error where none
/// were read before: the defaults are nobody's choice, and shown as one they
/// would say that nobody gets anything.
pub fn get_to_show() -> Result<(Settings, Option<String>), String> {
    let mut c = cached();
    match look(&mut c, &file()) {
        Ok(s) => Ok((s, None)),
        Err(e) if c.2 == Seen::Read => Ok((c.0.clone(), Some(e))),
        Err(e) => Err(e),
    }
}

/// This process's settings, for its environments. The read cannot follow a
/// link or silently substitute defaults for an unreadable file: with none
/// there, they are what was read last or a first run's (`look`). Do not copy
/// parser errors into the control protocol, since they can quote the
/// offending input.
pub(crate) fn snapshot() -> std::io::Result<Settings> {
    let path = file();
    match crate::secret::read_private(&path, 2 << 20)? {
        None => look(&mut cached(), &path).map_err(|_| std::io::Error::other("unread settings")),
        Some(raw) => parse(&raw).map_err(|_| std::io::Error::other("invalid settings")),
    }
}

/// Why This PC's settings were not written here, and at which step.
#[cfg(any(test, target_os = "linux"))]
#[derive(Debug)]
pub(crate) struct NotApplied {
    pub step: &'static str,
    pub error: std::io::Error,
}

#[cfg(any(test, target_os = "linux"))]
impl NotApplied {
    pub fn at<E: Into<std::io::Error>>(step: &'static str) -> impl FnOnce(E) -> Self {
        move |error| Self { step, error: error.into() }
    }
}

#[cfg(any(test, target_os = "linux"))]
pub(crate) fn apply_guest_snapshot(
    path: &std::path::Path,
    change: impl FnOnce(&mut Settings),
    write: impl FnOnce(&std::path::Path, &[u8]) -> std::io::Result<()>,
) -> Result<(), NotApplied> {
    apply_guest_snapshot_noticing(path, change, write, legacy_notices(), write_legacy_notice)
}

#[cfg(any(test, target_os = "linux"))]
fn apply_guest_snapshot_noticing(
    path: &std::path::Path,
    change: impl FnOnce(&mut Settings),
    write: impl FnOnce(&std::path::Path, &[u8]) -> std::io::Result<()>,
    notices: &LegacyNotices,
    log: impl FnMut(&str) -> std::io::Result<()>,
) -> Result<(), NotApplied> {
    use std::io::{Error, ErrorKind};
    let lock = crate::secret::open_private(&path.with_extension("json.lock")).map_err(NotApplied::at("opening the settings lock"))?;
    lock.try_lock()
        .map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => Error::from(ErrorKind::WouldBlock),
            std::fs::TryLockError::Error(e) => e,
        })
        .map_err(NotApplied::at("locking the settings"))?;
    let mut local = match crate::secret::read_private(path, 2 << 20).map_err(NotApplied::at("reading the settings"))? {
        Some(raw) => parse(&raw).map_err(|_| Error::from(ErrorKind::InvalidData)).map_err(NotApplied::at("parsing the settings"))?,
        // Gone since it was read: from what it said.
        None if path == file() && cached().1.is_some() => cached().0.clone(),
        // The first settings write initializes the target-local list. An
        // existing settings document, including an empty list, owns its value.
        None => Settings { codex_trusted_roots: vec![crate::environments::PROJECTS.into()], ..Settings::default() },
    };
    // The guest refresh also serializes settings without the old field.
    // Refuse to replace that file if its choices cannot be logged first.
    notice_legacy_choices(&local, notices, log).map_err(NotApplied::at("logging the replaced folder choices"))?;
    change(&mut local);
    let bytes = serde_json::to_vec_pretty(&local).map_err(NotApplied::at("encoding the settings"))?;
    if bytes.len() > 2 << 20 {
        return Err(NotApplied::at("encoding the settings")(Error::from(ErrorKind::FileTooLarge)));
    }
    write(path, &bytes).map_err(NotApplied::at("writing the settings"))?;
    const VERIFY: &str = "verifying the settings";
    let differs = || NotApplied::at(VERIFY)(Error::from(ErrorKind::InvalidData));
    let saved = crate::secret::read_private(path, 2 << 20).map_err(NotApplied::at(VERIFY))?.ok_or_else(differs)?;
    if saved != bytes {
        return Err(differs());
    }
    let verified: Settings = serde_json::from_slice(&saved).map_err(|_| differs())?;
    if path == file() {
        unread::unmark();
        *cached() = (verified, stamp(path), Seen::Read);
    }
    Ok(())
}

/// Changes one or more fields and writes the file. Under a lock file, and
/// from what is on disk at that moment rather than from memory: two
/// processes each writing back their own stale copy would undo each other.
/// Only a file gone since it was read is written anew from memory.
pub fn update(f: impl FnOnce(&mut Settings)) -> Result<(), String> {
    update_checked(|settings| {
        f(settings);
        Ok(())
    })
}

pub(crate) fn update_checked(f: impl FnOnce(&mut Settings) -> Result<(), String>) -> Result<(), String> {
    let path = file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let _lock = {
        let _time = crate::diagnostics::time("file-lock", "settings");
        let lock = crate::secret::open_private(&path.with_extension("json.lock")).map_err(|e| format!("settings lock: {e}"))?;
        lock.lock().map_err(|e| format!("settings lock: {e}"))?;
        lock
    };

    let mut s = look(&mut cached(), &path)?;
    f(&mut s)?;
    save(&path, &mut s, legacy_notices(), write_legacy_notice)?;
    unread::unmark();
    *cached() = (s, stamp(&path), Seen::Read);
    Ok(())
}

fn save(
    path: &std::path::Path,
    settings: &mut Settings,
    seen: &LegacyNotices,
    log: impl FnMut(&str) -> std::io::Result<()>,
) -> Result<(), String> {
    notice_legacy_choices(settings, seen, log).map_err(|e| format!("Could not log the old library folder instructions: {e}"))?;
    let raw = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    {
        let _time = crate::diagnostics::time("file-save", "settings");
        crate::secret::write_private_synced(path, raw.as_bytes()).map_err(|e| format!("write {}: {e}", path.display()))?;
    }
    settings.library.removed_folder_instructions.clear();
    Ok(())
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AccountsRootInfo {
    pub path: String,
    /// True when no override is set and `path` is the default.
    pub is_default: bool,
}

fn info() -> Result<AccountsRootInfo, String> {
    let s = get();
    Ok(AccountsRootInfo {
        path: crate::accounts::accounts_root()?.to_string_lossy().into_owned(),
        is_default: crate::core_volume::root().is_some() || s.accounts_root.is_none(),
    })
}

pub fn get_accounts_root() -> Result<AccountsRootInfo, String> {
    info()
}

/// Points the account list at another directory — created if missing. Nothing
/// is moved: the accounts that were under the old root stay there, and the
/// list shows whatever folders the new one holds. Empty string = back to the
/// default.
pub fn set_accounts_root(path: String) -> Result<AccountsRootInfo, String> {
    let volume = crate::core_volume::root();
    crate::core_volume::reject_override(volume, path.trim(), &crate::paths::data_dir(), "accounts")?;
    if volume.is_some() {
        return info();
    }
    set_accounts_root_with(path, crate::accounts::default_accounts_root, |root| update(|s| s.accounts_root = root))
}

pub(crate) fn set_accounts_root_with(
    path: String,
    default_root: impl FnOnce() -> Result<PathBuf, String>,
    save: impl FnOnce(Option<String>) -> Result<(), String>,
) -> Result<AccountsRootInfo, String> {
    let trimmed = path.trim();
    let root = if trimmed.is_empty() {
        None
    } else {
        let p = PathBuf::from(trimmed);
        if !p.is_absolute() {
            return Err("Accounts folder must be an absolute path".into());
        }
        std::fs::create_dir_all(&p).map_err(|e| format!("cannot create {}: {e}", p.display()))?;
        Some(p.to_string_lossy().into_owned())
    };
    let path = match &root {
        Some(path) => path.clone(),
        None => default_root()?.to_string_lossy().into_owned(),
    };
    let is_default = root.is_none();
    crate::log::info("settings", &format!("accounts root: {}", root.as_deref().unwrap_or("<default>")));
    save(root)?;
    Ok(AccountsRootInfo { path, is_default })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On either side of the link: in an environment as on This PC.
    #[test]
    fn the_account_the_others_copy_follows_a_rename_and_goes_with_a_deletion() {
        use crate::provider::Provider;
        let mut parents = SettingsParents { claude: Some("work".into()), codex: Some("work".into()) };
        parents.follow(Provider::Claude, "home", None);
        parents.follow(Provider::Claude, "work", Some("office"));
        assert_eq!((parents.claude.as_deref(), parents.codex.as_deref()), (Some("office"), Some("work")));
        parents.follow(Provider::Codex, "work", None);
        parents.follow(Provider::Claude, "work", None);
        assert_eq!((parents.claude.as_deref(), parents.codex.as_deref()), (Some("office"), None));
    }

    #[test]
    fn an_update_starts_from_the_file_not_from_memory() {
        let dir = std::env::temp_dir().join(format!("luna-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"quietWindowS": 300}"#).unwrap();
        let read = |path| read(path).unwrap().unwrap();
        assert_eq!(read(&path).quiet_window_s, 300);
        assert!(read(&path).keep_awake, "missing fields take their defaults");

        // Another process rewrites the file: the stamp moves, so a cached
        // copy is not trusted past it.
        let before = stamp(&path);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, r#"{"quietWindowS": 60, "keepAwake": false}"#).unwrap();
        assert_ne!(stamp(&path), before);
        assert_eq!(read(&path).quiet_window_s, 60);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_from_when_luna_chose_browsers_reads_and_drops_them_on_write() {
        let dir = std::env::temp_dir().join(format!("luna-settings-browsers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"quietWindowS": 300, "browsers": {
                "custom": [{"id": "work", "name": "Work", "command": "\"C:\\B\\brave.exe\" --profile-directory=\"Profile 1\" %1"}],
                "default": "found:chrome:Default",
                "accounts": {"claude/work": "work"},
                "folders": {"C:\\src": "found:firefox"}
            }}"#,
        )
        .unwrap();
        let old = read(&path).expect("an old file reads").unwrap();
        assert_eq!(old.quiet_window_s, 300, "the rest of it as written");
        let json = serde_json::to_value(&old).unwrap();
        assert!(json.get("browsers").is_none(), "nothing keeps them, so a write leaves them out");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0.19 wrote auto-handoff for leads; 0.20 has no handoff. Such a file
    /// reads, the rest of it as written, and a write leaves the setting out.
    #[test]
    fn a_file_from_when_leads_handed_off_reads_and_drops_it_on_write() {
        let old: Settings =
            serde_json::from_str(r#"{"maxHelpers": 7, "leadHandoff": {"on": true, "threshold": 60}, "helperContextPct": 40}"#)
                .expect("a 0.19 file reads");
        assert_eq!(old.max_helpers, 7, "the rest of it as written");
        assert_eq!(old.delegate_auto_compact_tokens, 0, "a file without the key uses the CLI default");
        let json = serde_json::to_value(&old).unwrap();
        assert!(json.get("helperContextPct").is_none());
        assert!(json.get("leadHandoff").is_none(), "nothing keeps it, so a write leaves it out");
    }

    #[test]
    fn delegate_auto_compaction_defaults_to_the_cli_and_keeps_saved_values() {
        assert_eq!(delegate_auto_compact_tokens(Settings::default().delegate_auto_compact_tokens), None);
        for tokens in [0, 400_000] {
            let saved: Settings = serde_json::from_value(serde_json::json!({ "delegateAutoCompactTokens": tokens })).unwrap();
            assert_eq!(saved.delegate_auto_compact_tokens, tokens);
            assert_eq!(serde_json::to_value(saved).unwrap()["delegateAutoCompactTokens"], tokens);
        }
        assert_eq!(delegate_auto_compact_tokens(1), Some(100_000));
        assert_eq!(delegate_auto_compact_tokens(449_999), Some(400_000));
        assert_eq!(delegate_auto_compact_tokens(u32::MAX), Some(1_000_000));
    }

    #[test]
    fn a_place_is_kept_by_kind_and_name_and_both_is_not_written() {
        let read = |json: &str| serde_json::from_str::<LibrarySettings>(json);
        assert!(read(r#"{"skills":{"a":["all"]}}"#).unwrap().runs_on.is_empty(), "a file of before runs everything in both");
        let lib = read(r#"{"runsOn":{"instructions":{"a":"thisPc","b":"both"},"skills":{"a":"environments"}}}"#).unwrap();
        assert_eq!((lib.runs_on.instructions_on("a"), lib.runs_on.skill_on("a")), (RunsOn::ThisPc, RunsOn::Environments));
        assert_eq!(
            serde_json::to_value(&lib).unwrap()["runsOn"],
            serde_json::json!({"instructions":{"a":"thisPc"},"skills":{"a":"environments"}})
        );
        assert!(serde_json::to_value(LibrarySettings::default()).unwrap().get("runsOn").is_none());
        assert!(read(r#"{"runsOn":{"skills":{"a":"moon"}}}"#).is_err(), "an unknown place is not guessed at");
    }

    #[test]
    fn an_audience_is_kept_by_kind_and_name_and_every_is_not_written() {
        let read: Settings = serde_json::from_str(
            r#"{"library": {"audience": {"skills": {"council": ["lead"]}, "instructions": {"main": ["chat", "helper"], "all": "every"}}}}"#,
        )
        .unwrap();
        assert_eq!(read.library.audience.skills["council"], Audience::of(&[Role::Lead]));
        assert_eq!(read.library.audience.instructions["main"], Audience::of(&[Role::Chat, Role::Helper]));
        assert!(!read.library.audience.instructions.contains_key("all"), "every session's is no audience to keep");
        let back: Settings = serde_json::from_str(&serde_json::to_string(&read).unwrap()).unwrap();
        assert_eq!(back.library.audience.skills, read.library.audience.skills);
        assert_eq!(back.library.audience.instructions, read.library.audience.instructions);
        let json = serde_json::to_value(&read).unwrap();
        assert_eq!(json["library"]["audience"]["roles"]["instructions"]["main"], serde_json::json!(["chat", "helper"]));
        assert!(json["library"]["audience"].get("instructions").is_none(), "0.17 has no word for chats and helpers");
        let json = serde_json::to_value(Settings::default()).unwrap();
        assert!(json["library"].get("audience").is_none(), "nothing set, nothing written");
        assert!(serde_json::from_str::<Settings>(r#"{"library": {"audience": {"skills": {"x": "people"}}}}"#).is_err(), "no guess");
        assert_eq!(Audience::of(&[]), Audience::EVERY, "nobody's is everybody's");
    }

    #[test]
    fn codex_hook_trust_defaults_on_and_round_trips() {
        assert!(serde_json::from_str::<Settings>("{}").unwrap().trust_codex_hooks);
        let off: Settings = serde_json::from_str(r#"{"trustCodexHooks":false}"#).unwrap();
        assert!(!off.trust_codex_hooks);
        assert_eq!(serde_json::to_value(off).unwrap()["trustCodexHooks"], false);
    }

    /// Copy on select: off where the file names none, each of the three by
    /// its word, and no guess at a word Luna does not know.
    #[test]
    fn copy_on_select_is_off_unless_named_and_read_by_its_word() {
        assert_eq!(Settings::default().copy_on_select, CopyOnSelect::Off);
        assert_eq!(serde_json::to_value(CopyOnSelect::default()).unwrap(), luna_window::starts::COPY_ON_SELECT, "as the window says");
        assert_eq!(serde_json::from_str::<Settings>("{}").unwrap().copy_on_select, CopyOnSelect::Off);
        for (word, value) in [("off", CopyOnSelect::Off), ("on", CopyOnSelect::On), ("account", CopyOnSelect::Account)] {
            let read: Settings = serde_json::from_value(serde_json::json!({ "copyOnSelect": word })).unwrap();
            assert_eq!(read.copy_on_select, value);
            assert_eq!(serde_json::to_value(&read).unwrap()["copyOnSelect"], word);
        }
        assert!(serde_json::from_str::<Settings>(r#"{"copyOnSelect": "maybe"}"#).is_err(), "no guess");
    }

    /// 0.19's file may hold the keys of what 0.20 cut (hooks without asking,
    /// the recommendations' dismissals, fetching origin before a worktree):
    /// passed over, and gone at the next write.
    #[test]
    fn a_0_19_file_with_the_cut_keys_still_reads_and_drops_them() {
        let old: Settings = serde_json::from_str(
            r#"{"keepAwake": false, "codexHooksUnasked": true, "codexHooksUnaskedIn": {"C:/p": true}, "recommendationsDismissed": ["keep-awake"], "fetchBeforeWorktree": false}"#,
        )
        .unwrap();
        assert!(!old.keep_awake);
        let back = serde_json::to_value(&old).unwrap();
        for key in ["codexHooksUnasked", "codexHooksUnaskedIn", "recommendationsDismissed", "fetchBeforeWorktree"] {
            assert!(back.get(key).is_none(), "{key} is written back");
        }
    }

    #[test]
    fn audiences_of_before_roles_read_as_roles_and_an_old_laid_out_is_passed_over() {
        let old: Settings = serde_json::from_str(
            r#"{"library": {"audience": {
                "skills": {"council": "chats", "cleanup": "helpers", "review": "both"},
                "instructions": {"main": "chats", "terse": "helpers"}
            }, "laidOut": ["terse"]}}"#,
        )
        .unwrap();
        let a = &old.library.audience;
        assert_eq!(a.skills["council"], Audience::CHATS);
        assert_eq!(a.skills["cleanup"], Audience::of(&[Role::Lead, Role::Helper]), "a lead was a helper too");
        assert!(!a.skills.contains_key("review"));
        assert_eq!(a.instructions["main"], Audience::CHATS);
        assert_eq!(a.instructions["terse"], Audience::of(&[Role::Lead, Role::Helper]));
        // Written back with the roles beside the old words, which reads the
        // same, and no `laidOut`.
        let json = serde_json::to_value(&old).unwrap();
        assert!(json["library"].get("laidOut").is_none());
        assert_eq!(json["library"]["audience"]["roles"]["instructions"]["main"], serde_json::json!(["chat"]));
        assert_eq!(json["library"]["audience"]["instructions"]["main"], "chats");
        let back: Settings = serde_json::from_value(json).unwrap();
        assert_eq!(back.library.audience.instructions, old.library.audience.instructions);
    }

    /// Settings as Luna 0.17 reads them (its `Audiences` and `Audience`, the
    /// rest of the file left to its defaults): no `deny_unknown_fields`
    /// anywhere, so a key it does not know is passed over.
    mod v017 {
        #[derive(serde::Deserialize, serde::Serialize, Debug, PartialEq)]
        #[serde(rename_all = "camelCase")]
        pub enum Audience {
            Both,
            Chats,
            Helpers,
        }
        #[derive(serde::Deserialize, serde::Serialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        pub struct Audiences {
            pub instructions: std::collections::BTreeMap<String, Audience>,
            pub skills: std::collections::BTreeMap<String, Audience>,
        }
        #[derive(serde::Deserialize, serde::Serialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        pub struct Library {
            pub audience: Audiences,
            pub instructions: std::collections::BTreeMap<String, Vec<String>>,
        }
        #[derive(serde::Deserialize, serde::Serialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        pub struct Settings {
            pub library: Library,
        }
    }

    #[test]
    fn audiences_are_written_so_0_17_still_reads_the_file() {
        let mut s = Settings::default();
        let a = &mut s.library.audience;
        a.instructions.insert("chats".into(), Audience::CHATS);
        a.instructions.insert("leads".into(), Audience::of(&[Role::Lead]));
        a.skills.insert("helpers".into(), Audience::of(&[Role::Lead, Role::Helper]));
        a.skills.insert("chat-and-helper".into(), Audience::of(&[Role::Chat, Role::Helper]));
        let text = serde_json::to_string(&s).unwrap();

        let old: v017::Settings = serde_json::from_str(&text).expect("0.17 parses it");
        assert_eq!(old.library.audience.instructions.into_iter().collect::<Vec<_>>(), [(String::from("chats"), v017::Audience::Chats)]);
        assert_eq!(
            old.library.audience.skills.into_iter().collect::<Vec<_>>(),
            [(String::from("helpers"), v017::Audience::Helpers)],
            "a set 0.17 has no word for is every session's to it"
        );

        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.library.audience.instructions, s.library.audience.instructions, "every set back, the new ones too");
        assert_eq!(back.library.audience.skills, s.library.audience.skills);
    }

    #[test]
    fn a_0_17_round_trip_preserves_settings_with_an_inactive_account_exclusion() {
        let mut s = Settings::default();
        s.library.instructions.insert("leads".into(), vec!["all".into(), "!claude".into()]);
        s.library.audience.instructions.insert("leads".into(), Audience::of(&[Role::Lead]));
        let old: v017::Settings = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert!(old.library.audience.instructions.is_empty());
        let back: Settings = serde_json::from_value(serde_json::to_value(old).unwrap()).unwrap();
        assert_eq!(back.library.instructions["leads"], ["all", "!claude"]);
        assert!(back.library.audience.instructions.is_empty());
        assert!(crate::library::account_instruction_reach(&back.library.instructions["leads"]).is_err());
    }

    #[test]
    fn one_invalid_reach_can_be_repaired_while_another_stays_in_settings() {
        let dir = std::env::temp_dir().join(format!("luna-settings-repair-reach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"library":{"instructions":{"work":["codex/home","!claude"],"backup":["codex/home","!codex"]}}}"#)
            .unwrap();
        let mut settings = read(&path).unwrap().unwrap();
        let choice = r#"{"name": "work", "scope": "codex/home", "chosen": true}"#;
        crate::library::choose_instructions(&mut settings.library, &serde_json::from_str(choice).unwrap()).unwrap();
        save(&path, &mut settings, &LegacyNotices::default(), |_| Ok(())).unwrap();
        let saved = read(&path).unwrap().unwrap();
        assert_eq!(saved.library.instructions["work"], ["codex/home"]);
        assert_eq!(saved.library.instructions["backup"], ["codex/home", "!codex"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_library_skip_settings_are_ignored() {
        let old: Settings = serde_json::from_str(r#"{"library": {"skipped": ["x"]}}"#).unwrap();
        let saved = serde_json::to_value(old).unwrap();
        assert!(saved["library"].is_object());
        assert!(saved["library"].get("skipped").is_none());
    }

    /// `claudeFolderCopies`, the 0.20 pilot's way back to folder copies, is
    /// gone: a file that still says it reads as one without it, and is
    /// written back without it.
    #[test]
    fn the_old_folder_copies_setting_is_ignored() {
        let old: Settings = serde_json::from_str(r#"{"library": {"claudeFolderCopies": true, "everywhere": ["review"]}}"#).unwrap();
        assert_eq!(old.library.skills["review"], vec!["all".to_string()], "the rest of the library reads as it says");
        let saved = serde_json::to_value(old).unwrap();
        assert!(saved["library"].get("claudeFolderCopies").is_none());
    }

    #[test]
    fn the_library_before_a_reach_reads_as_every_account() {
        let old: Settings = serde_json::from_str(r#"{"library": {"instructions": true, "everywhere": ["review"]}}"#).unwrap();
        assert_eq!(old.library.instructions[FIRST_INSTRUCTIONS], vec!["all".to_string()]);
        assert_eq!(old.library.skills["review"], vec!["all".to_string()]);
        let off: Settings = serde_json::from_str(r#"{"library": {"instructions": false}}"#).unwrap();
        assert!(off.library.instructions.is_empty());

        // Written back, it reads the same.
        let mut s = Settings::default();
        s.library.instructions.insert("main".into(), vec!["claude".into(), "codex/home".into()]);
        s.library.no_instructions = vec!["codex/work".into()];
        s.library.skills.insert("review".into(), vec!["claude/work".into()]);
        s.library.folders.push(LibraryFolder {
            path: "/w/app".into(),
            skills: [("review".to_string(), vec!["codex".to_string()]), ("deploy".to_string(), vec![])].into(),
            slug: "app".into(),
        });
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.library.instructions, s.library.instructions);
        assert_eq!(back.library.no_instructions, s.library.no_instructions);
        assert_eq!(back.library.skills, s.library.skills);
        assert_eq!(back.library.folders[0].skills, s.library.folders[0].skills);
        assert_eq!(back.library.folders[0].slug, "app");
    }

    #[test]
    fn guest_refresh_logs_legacy_folder_instructions_before_replacing_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let raw = br#"{"library":{"folders":[{"path":"/work","instructions":{"codex/main":"old","claude/work":null}}]}}"#;
        crate::secret::write_private(&path, raw).unwrap();
        let seen = LegacyNotices::default();
        assert!(apply_guest_snapshot_noticing(
            &path,
            |_| {},
            |_, _| panic!("would lose choices"),
            &seen,
            |_| Err(std::io::Error::other("log full"))
        )
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        let mut logged = Vec::new();
        apply_guest_snapshot_noticing(
            &path,
            |_| {},
            crate::secret::write_private,
            &seen,
            |line| {
                logged.push(line.to_owned());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(logged.len(), 2);
        assert!(logged.iter().any(|line| line.contains("codex/main")) && logged.iter().any(|line| line.contains("claude/work")));
        assert!(!std::fs::read_to_string(&path).unwrap().contains("codex/main"));
    }

    #[test]
    fn legacy_folder_instructions_are_logged_once_at_load_before_a_save_can_drop_them() {
        let dir = std::env::temp_dir().join(format!("luna-settings-folder-instructions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"library":{"instructions":{"main":["all"]},"folders":[
                {"path":"/work","slug":"work","skills":{"review":["all"]},"instructions":{"claude/work":"main"}},
                {"path":"/project","instructions":{"claude":null}}
            ]}}"#,
        )
        .unwrap();
        let seen = LegacyNotices::default();
        let failed = |_: &str| Err(std::io::ErrorKind::PermissionDenied.into());
        let mut s = read_noticing(&path, &seen, failed).unwrap().unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(save(&path, &mut s, &seen, failed).unwrap_err().contains("Could not log"));
        assert_eq!(std::fs::read(&path).unwrap(), before);

        let mut logged = Vec::new();
        for expected in [2, 2] {
            let s = read_noticing(&path, &seen, |note| {
                logged.push(note.to_string());
                Ok(())
            })
            .unwrap()
            .unwrap();
            assert_eq!(s.library.instructions["main"], ["all"]);
            assert_eq!(s.library.folders[0].skills["review"], ["all"]);
            assert_eq!(s.library.folders.len(), 2);
            assert_eq!(logged.len(), expected, "load logs both choices once before any save");
        }
        save(&path, &mut s, &seen, failed).unwrap();
        assert_eq!(
            logged,
            [
                "Ignoring legacy library folder instructions for folder \"/work\", claude/work: instructions \"main\"",
                "Ignoring legacy library folder instructions for folder \"/project\", claude: no instructions",
            ]
        );
        let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(raw["library"]["folders"][0].get("instructions").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folders_that_ticked_skills_read_as_each_skills_accounts_there() {
        let old: Settings = serde_json::from_str(
            r#"{"library": {
                "skills": {"review": ["claude"], "deploy": ["codex/work"], "lint": ["all"]},
                "foldersOnly": ["deploy"],
                "folders": [
                    {"path": "/w/app", "skills": ["review", "deploy"], "off": ["lint"], "slug": "app"},
                    {"path": "/w/app/web", "skills": ["lint"], "off": []},
                    {"path": "/w/lib", "off": ["review"]}
                ]
            }}"#,
        )
        .unwrap();
        let lib = &old.library;
        // Or: its accounts everywhere, and every account's sessions where ticked.
        assert_eq!(lib.skills["review"], vec!["claude".to_string()]);
        assert_eq!(lib.folders[0].skills["review"], vec!["all".to_string()]);
        // And: nowhere as a whole, and its own accounts' sessions where ticked.
        assert!(!lib.skills.contains_key("deploy"));
        assert_eq!(lib.folders[0].skills["deploy"], vec!["codex/work".to_string()]);
        // Off: no account's sessions; a tick inside takes it back for all.
        assert_eq!(lib.folders[0].skills["lint"], Vec::<String>::new());
        assert_eq!(lib.folders[1].skills["lint"], vec!["all".to_string()]);
        assert_eq!(lib.folders[0].slug, "app");
        assert_eq!(lib.folders[1].slug, "");
        assert_eq!(lib.folders[2].skills["review"], Vec::<String>::new(), "off with nothing ticked");
    }
}
