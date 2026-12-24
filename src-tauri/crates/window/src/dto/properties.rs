use serde::{Deserialize, Serialize};

/// A property identifier never includes URL syntax, free text, or control characters.
pub fn property_identifier(value: &str) -> &str {
    if !value.is_empty()
        && value.len() <= 128
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        value
    } else {
        "[redacted]"
    }
}

pub fn custom_property_value(kind: &str, value: &str) -> String {
    format!("custom {kind} ({} bytes)", value.len())
}

/// Human-entered property text can include punctuation. Hide credential-shaped
/// text before it is sent to the window or used as a saved-chat fallback.
pub fn property_text(value: &str, max_bytes: usize) -> &str {
    let contains_credentials = || {
        const HEADERS: [&str; 4] = ["authorization", "cookie", "api-key", "auth-token"];
        let lower = value.to_ascii_lowercase();
        (lower.contains("://") && (lower.contains(['@', '?']) || lower.contains("%40") || lower.contains("%3f")))
            || lower.rsplit_once(':').is_some_and(|(header, _)| {
                header.split(':').any(|prefix| {
                    let prefix = prefix.trim_end_matches([' ', '\t', '"', '\'']);
                    HEADERS.iter().any(|name| prefix.ends_with(name))
                })
            })
    };
    if value.len() > max_bytes || contains_credentials() { "[redacted]" } else { value }
}

/// One reading from the core, taken when Session Properties opens.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionProperties {
    pub title: Option<String>,
    pub provider: Option<crate::Provider>,
    pub account: Option<String>,
    pub conversation: Option<String>,
    pub role: Option<String>,
    pub parent: Option<RelatedSession>,
    pub children: Vec<RelatedSession>,
    #[serde(default)]
    pub child_count: usize,
    pub constraints: Vec<String>,
    pub launch_model: Option<String>,
    #[serde(default)]
    pub launch_model_comparable: bool,
    pub launch_effort: Option<String>,
    pub answered_model: Option<String>,
    pub answered_effort: Option<String>,
    pub rerouted_model: Option<String>,
    pub folder: Option<String>,
    pub checkout: Option<Checkout>,
    pub permission: Option<String>,
    pub status: Option<String>,
    pub started_ms: Option<u64>,
    pub turn_started_at: Option<String>,
    pub last_activity: Option<String>,
    pub turns: Option<u32>,
    pub pid: Option<u32>,
    pub context: Option<ContextUse>,
    pub transcript: Option<String>,
    pub tools: Option<bool>,
    pub tools_seen_ms: Option<u64>,
    pub servers: Option<Vec<Server>>,
    pub launch: Option<LaunchRecord>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RelatedSession {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Checkout {
    pub repository: String,
    pub linked: bool,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ContextUse {
    pub pct: u64,
    pub tokens: u64,
    pub window: u64,
    pub basis: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Server {
    pub name: String,
    pub status: String,
    pub tool_count: Option<usize>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LaunchRecord {
    pub command: String,
    pub version: Option<String>,
    pub applied: Vec<AppliedSetting>,
    #[serde(default)]
    pub conversation: Option<String>,
    #[serde(default)]
    pub library: Vec<LibraryReceipt>,
    pub model: Option<String>,
    pub resolved_model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct LibraryReceipt {
    pub kind: LibraryReceiptKind,
    pub name: String,
    pub reason: Option<String>,
    pub entry: Option<LibraryReceiptEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LibraryReceiptEntry {
    Instructions(String),
    System(String),
    Skill(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LibraryReceiptKind {
    Account,
    Role,
    Addition,
    Constraints,
    Skill,
    HiddenSkill,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AppliedSetting {
    pub key: String,
    pub group: AppliedGroup,
    pub value: String,
    pub why: String,
}

impl LaunchRecord {
    pub const COPY_ON_SELECT: &str = "copy-on-select";
    pub const COPY_ON_SELECT_ON: &str = "On";
    pub const COPY_ON_SELECT_OFF: &str = "Off";

    /// Copy on select as the CLI was started with it; None where Luna left it
    /// to the account, could not set it, or its core says nothing of it.
    pub fn copies_on_select(&self) -> Option<bool> {
        match self.applied.iter().find(|setting| setting.key == Self::COPY_ON_SELECT)?.value.as_str() {
            Self::COPY_ON_SELECT_ON => Some(true),
            Self::COPY_ON_SELECT_OFF => Some(false),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AppliedGroup {
    Runtime,
    Mcp,
    Library,
    Workaround,
}
